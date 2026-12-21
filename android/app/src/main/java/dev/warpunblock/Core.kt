package dev.warpunblock

import android.content.Context
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile

/** Byte offset is the exclusive end of the preceding page. */
internal data class LogChunk(val start: Long = 0, val lines: List<String> = emptyList())

private val sensitiveLogData = Regex(
    """(?i)vless://\S+|https?://\S+[?@]\S+|(?:private[-_]?key|access[-_]?token|authorization)["']?\s*[:=]\s*.*""",
)

/** Read whole lines from the end without loading an unbounded log into the UI. */
internal fun readLogChunk(file: File, before: Long? = null, limit: Int = 200): LogChunk {
    if (!file.isFile) return LogChunk()
    return try {
        RandomAccessFile(file, "r").use { input ->
            val end = (before ?: input.length()).coerceIn(0L, input.length())
            val offset = (end - 64 * 1024).coerceAtLeast(0L)
            input.seek(offset)
            val bytes = ByteArray((end - offset).toInt())
            input.readFully(bytes)
            var start = 0
            var count = 0
            for (i in bytes.lastIndex - 1 downTo 0) {
                if (bytes[i] == 10.toByte()) {
                    count++
                    // Skip a partial first line when the byte window cuts into the page.
                    if (offset > 0 || count == limit) start = i + 1
                    if (count >= limit) break
                }
            }
            val text = String(bytes, start, bytes.size - start, Charsets.UTF_8).removeSuffix("\n").removeSuffix("\r")
            val lines = if (text.isEmpty()) emptyList() else text.lineSequence().map {
                sensitiveLogData.replace(it, "[redacted]")
            }.toList()
            LogChunk(offset + start, lines)
        }
    } catch (_: IOException) {
        // The core can truncate or replace the log as it restarts.
        LogChunk()
    }
}

/** Ядро: рабочая папка mihomo, конфиги, запуск процесса и проверка WARP через API ядра. */
class Core(private val context: Context) {
    val home = File(context.filesDir, "mihomo")
    private val binary = File(context.applicationInfo.nativeLibraryDir, "libmihomo.so")

    fun prepare() {
        home.mkdirs()
        File(home, "lists").mkdirs()
        copyAsset("config.yaml", File(home, "config.yaml"))
        for (name in DomainLists.names) {
            val file = File(home, "lists/$name")
            if (!file.exists() || DomainLists.isLegacyDefault(name, file.readText())) {
                copyAsset("lists/$name", file)
            }
        }
        File(home, "test.yaml").writeText(
            """
            mixed-port: $TEST_PROXY_PORT
            external-controller: 127.0.0.1:$TEST_API_PORT
            log-level: warning
            ipv6: true
            mode: rule
            proxy-providers:
              warp:
                type: file
                path: ./test-warp.yaml
            proxy-groups:
              - name: WARP
                type: fallback
                use:
                  - warp
                url: https://www.gstatic.com/generate_204
                interval: 300
            rules:
              - MATCH,WARP
            """.trimIndent() + "\n",
        )
    }

    /** Провайдер с WireGuard-прокси WARP; формат тот же, что пишет warp.ps1 на Windows. */
    fun writeProfile(strategy: Strategy, account: WarpAccount, test: Boolean = false) {
        val reserved = if (account.reserved.size == 3) {
            "\n                reserved: " + account.reserved.joinToString(", ", "[", "]")
        } else {
            ""
        }
        File(home, if (test) "test-warp.yaml" else "warp.yaml").writeText(
            """
            proxies:
              - name: WARP-WG
                type: wireguard
                server: ${strategy.endpoint}
                port: ${strategy.port}
                ip: ${account.ipv4}
                ipv6: ${account.ipv6}
                private-key: ${account.privateKey}
                public-key: ${account.publicKey}
                mtu: 1280
                udp: true$reserved
                amnezia-wg-option:
                  jc: ${strategy.jc}
                  jmin: ${strategy.jmin}
                  jmax: ${strategy.jmax}
            """.trimIndent() + "\n",
        )
    }

    internal var regional = RegionalRoutes(emptyList(), 0)
        private set

    internal fun prepareRegional() {
        val sources = Preferences(context).regionalSources
        if (sources.isEmpty()) return
        val routes = Regional.resolve(sources)
        // Validate the optional proxies before they can prevent WARP from starting.
        regional = if (routes.nodes.isNotEmpty() && runCatching { checkRegional(routes, false) }.getOrNull() != null) {
            val config = File(home, "config.yaml")
            config.writeText(routes.config(config.readText()))
            routes
        } else RegionalRoutes(emptyList(), sources.size)
    }

    internal fun checkRegional(routes: RegionalRoutes, probe: Boolean = true): Int? {
        if (routes.nodes.isEmpty()) return null
        val secret = java.util.UUID.randomUUID().toString()
        val scratch = File(context.cacheDir, "regional-$secret")
        check(scratch.mkdir())
        try {
            val port = java.net.ServerSocket(0, 1, java.net.InetAddress.getByName("127.0.0.1")).use { it.localPort }
            val config = File(scratch, "config.yaml")
            config.writeText(routes.config(
                "log-level: silent\nexternal-controller: 127.0.0.1:$port\nsecret: \"$secret\"\n" +
                    "proxies:\nproxy-groups:\nrules:\n  - MATCH,REJECT\n",
            ))
            val builder = ProcessBuilder(binary.absolutePath, "-d", scratch.absolutePath, "-f", config.absolutePath)
            if (!probe) builder.command().add("-t")
            val process = builder.directory(scratch).logged(File(scratch, "probe.log"))
            try {
                val deadline = System.nanoTime() + 3_000_000_000L
                while (process.runningCompat() && System.nanoTime() < deadline) {
                    if (probe) {
                        val delay = Regional.delay(port, secret)
                        if (delay != null) return delay
                    }
                    Thread.sleep(50)
                }
                return if (!probe && !process.runningCompat() && process.exitValue() == 0) 0 else null
            } finally {
                process.stopCompat()
            }
        } finally {
            scratch.deleteRecursively()
        }
    }

    fun start(test: Boolean): Process {
        check(binary.isFile) { "Нет ядра mihomo (${binary.name}) для этой архитектуры" }
        // Если порт держит другое приложение (FlClash и т.п.), mihomo пишет ошибку и работает
        // дальше: API отвечает, WARP проверяется, а трафик TUN уходит в чужой прокси.
        for (port in if (test) listOf(TEST_PROXY_PORT, TEST_API_PORT) else listOf(PROXY_PORT, API_PORT, WARP_INPUT_PORT)) {
            check(portFree(port)) { "Порт $port занят другим приложением. Закройте другой VPN или прокси (например, FlClash) и подключитесь снова." }
        }
        val log = File(home, if (test) "mihomo-test.log" else "mihomo.log")
        return ProcessBuilder(
            binary.absolutePath, "-d", home.absolutePath, "-f",
            File(home, if (test) "test.yaml" else "config.yaml").absolutePath,
        )
            .directory(home)
            .logged(log)
    }

    internal fun probe(
        apiPort: Int,
        budgetMillis: Long,
        readyMillis: Long = WarpProbe.READY_TIMEOUT_MS,
        alive: () -> Boolean,
    ): WarpProbe.Result {
        if (!WarpProbe.waitReady(apiPort, readyMillis, alive)) return WarpProbe.Result(false)
        return WarpProbe.Result(true, WarpProbe.waitDelay(apiPort, budgetMillis, alive))
    }

    internal fun logChunk(before: Long? = null) = readLogChunk(File(home, "mihomo.log"), before)

    fun logTail(lines: Int = 40): String = logChunk().lines.takeLast(lines).joinToString("\n")

    private fun portFree(port: Int): Boolean = runCatching {
        java.net.ServerSocket(port, 1, java.net.InetAddress.getByName("127.0.0.1")).close()
    }.isSuccess

    private fun copyAsset(name: String, target: File) {
        context.assets.open(name).use { input -> target.outputStream().use { input.copyTo(it) } }
    }

    companion object {
        const val PROXY_PORT = 5630
        const val API_PORT = 9090
        const val TEST_PROXY_PORT = 5631
        const val TEST_API_PORT = 9091
        /** Вход ядра, весь трафик которого идёт через WARP (`listeners` в config.yaml). */
        const val WARP_INPUT_PORT = 17892
    }
}
