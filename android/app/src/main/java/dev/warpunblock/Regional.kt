package dev.warpunblock

import kotlinx.coroutines.flow.MutableStateFlow
import org.bouncycastle.util.encoders.Base64
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.Proxy
import java.net.URI
import java.net.URL
import java.net.URLDecoder
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit

internal data class RegionalSource(val name: String, val link: String)

internal object RegionalStatus {
    val warning = MutableStateFlow<String?>(null)
}

internal data class RegionalRoutes(val nodes: List<JSONObject>, val skipped: Int) {
    fun config(template: String): String {
        if (nodes.isEmpty()) return template
        val entries = nodes.mapIndexed { i, node -> node.put("name", "AI-VLESS-${i + 1}") }
        val proxies = entries.joinToString("") { "  - $it\n" }
        val names = entries.joinToString("") { "      - ${it.getString("name")}\n" }
        val group = "  - name: AI-VLESS\n    type: fallback\n    url: https://www.gstatic.com/generate_204\n" +
            "    interval: 60\n    proxies:\n$names"
        var config = template.replace("\r\n", "\n")
        for (rule in listOf("региональные-домены", "локальные-нейросети", "нейросети", "региональные-itdog")) {
            config = config.replace("  - RULE-SET,$rule,WARP\n", "  - RULE-SET,$rule,AI-VLESS\n")
        }
        config = config.replace("#WARP # regional", "#AI-VLESS # regional")
        // JSON objects are YAML flow mappings. No URI parameter is interpolated as YAML.
        return config.replaceFirst("\nproxies:\n", "\nproxies:\n$proxies")
            .replaceFirst("\nproxy-groups:\n", "\nproxy-groups:\n$group")
    }

    fun warning(delay: Int?): String? = when {
        nodes.isEmpty() && skipped > 0 -> "Источники VLESS недоступны. Используется WARP."
        nodes.isNotEmpty() && delay == null -> "VLESS не отвечает. WARP продолжает работать."
        skipped > 0 -> "Не удалось загрузить часть источников VLESS ($skipped)."
        else -> null
    }
}

internal object Regional {
    const val MAX_SOURCES = 32
    private const val MAX_BODY = 1024 * 1024

    private fun uri(link: String): URI {
        require(link.length in 1..16384 && link.none { it.isISOControl() })
        return URI(link.replace(" ", "%20")).also {
            require(!it.host.isNullOrBlank() && (it.port == -1 || it.port in 1..65535))
        }
    }

    fun suggestedName(link: String): String = runCatching {
        val url = uri(link)
        url.fragment?.filterNot { it.isISOControl() }?.trim()?.takeIf { it.isNotEmpty() }
            ?: "${url.host}:${if (url.port > 0) url.port else if (url.scheme == "http") 80 else 443}"
    }.getOrDefault("")

    fun valid(link: String) = runCatching {
        when (uri(link).scheme) {
            "vless" -> node(link)
            "http", "https" -> Unit
            else -> error("Unsupported scheme")
        }
    }.isSuccess

    internal fun node(link: String): JSONObject {
        val url = uri(link)
        require(url.scheme == "vless")
        val id = requireNotNull(url.userInfo)
        require(id.length in 1..128 && id.none { it == ':' || it.isWhitespace() || it.isISOControl() })
        fun decode(s: String) = URLDecoder.decode(s, "UTF-8")
        val query = url.rawQuery.orEmpty().split('&').associate {
            decode(it.substringBefore('=')).lowercase() to decode(it.substringAfter('=', ""))
        }
        fun param(key: String) = query[key]?.takeIf { it.isNotEmpty() }
        val network = when (val type = param("type")?.lowercase()) {
            null, "raw" -> "tcp"
            "tcp", "ws", "grpc", "h2" -> type
            else -> error("Unsupported transport")
        }
        val security = param("security")?.lowercase() ?: "none"
        require(security in listOf("none", "tls", "reality"))
        val sni = param("sni") ?: param("servername")
        val host = param("host")
        val path = param("path") ?: url.path?.takeIf { it.length > 1 }
        return JSONObject().apply {
            put("type", "vless")
            put("server", url.host.removeSurrounding("[", "]"))
            put("port", if (url.port == -1) 443 else url.port)
            put("uuid", id)
            put("network", network)
            put("udp", true)
            put("tls", security != "none")
            put("servername", sni)
            put("client-fingerprint", param("fp") ?: param("fingerprint"))
            put("flow", param("flow"))
            put("encryption", param("encryption"))
            if (listOf("allowinsecure", "skip-cert-verify").any { param(it)?.lowercase() in listOf("true", "1", "yes") }) {
                put("skip-cert-verify", true)
            }
            param("alpn")?.let { put("alpn", JSONArray(it.split(',').map(String::trim).filter(String::isNotEmpty))) }
            if (security == "reality") {
                val key = requireNotNull(param("pbk") ?: param("public-key"))
                require(Regex("[a-zA-Z0-9_-]{43}").matches(key) && decode64(key).size == 32)
                val shortId = param("sid") ?: param("short-id")
                require(shortId == null || Regex("(?:[a-fA-F0-9]{2}){1,8}").matches(shortId))
                put("reality-opts", JSONObject().put("public-key", key).put("short-id", shortId))
            }
            when (network) {
                "ws" -> put("ws-opts", JSONObject().put("path", path).apply {
                    (host ?: param("ws-host"))?.let { put("headers", JSONObject().put("Host", it)) }
                })
                "grpc" -> put("grpc-opts", JSONObject().put("grpc-service-name", param("servicename") ?: param("service-name")))
                "h2" -> put("h2-opts", JSONObject().put("path", path).apply {
                    (host ?: sni)?.let { put("host", JSONArray().put(it)) }
                })
            }
        }
    }

    private fun decode64(value: String): ByteArray {
        val plain = value.replace('-', '+').replace('_', '/').filterNot(Char::isWhitespace)
        return Base64.decode(plain + "=".repeat((4 - plain.length % 4) % 4))
    }

    private fun fetch(link: String, deadline: Long): String {
        val url = uri(link)
        require(url.scheme in listOf("http", "https"))
        // Socket timeouts alone do not bound DNS, redirects or slow streaming bodies.
        val budget = minOf(deadline - System.nanoTime(), TimeUnit.SECONDS.toNanos(3))
        check(budget > 0)
        val task = FutureTask { download(url, deadline) }
        Thread(task, "regional-subscription").apply { isDaemon = true }.start()
        return try {
            task.get(budget, TimeUnit.NANOSECONDS)
        } finally {
            task.cancel(true)
        }
    }

    private fun download(url: URI, deadline: Long): String {
        fun remaining(): Int {
            val ms = TimeUnit.NANOSECONDS.toMillis(deadline - System.nanoTime())
            check(ms > 0)
            return ms.coerceAtMost(3000).toInt()
        }
        val connection = url.toURL().openConnection(Proxy.NO_PROXY) as HttpURLConnection
        try {
            connection.connectTimeout = remaining()
            connection.readTimeout = remaining()
            connection.setRequestProperty("User-Agent", "warp-unblock")
            require(connection.responseCode in 200..299 && connection.contentLength <= MAX_BODY)
            return connection.inputStream.use { input ->
                val data = ByteArray(MAX_BODY + 1)
                var size = 0
                while (size <= MAX_BODY) {
                    check(!Thread.currentThread().isInterrupted)
                    connection.readTimeout = remaining()
                    val count = input.read(data, size, data.size - size)
                    if (count < 0) break
                    size += count
                }
                require(size <= MAX_BODY)
                String(data, 0, size, Charsets.UTF_8).removePrefix("\uFEFF")
            }
        } finally {
            connection.disconnect()
        }
    }

    fun resolve(sources: List<RegionalSource>, download: (String, Long) -> String = ::fetch): RegionalRoutes {
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5)
        val nodes = mutableListOf<JSONObject>()
        var skipped = 0
        val selected = sources.take(MAX_SOURCES)
        selected.forEachIndexed { index, source ->
            val before = nodes.size
            runCatching {
                val body = if (source.link.startsWith("vless://")) source.link else download(source.link, deadline)
                val text = if (body.lineSequence().any { it.trim().startsWith("vless://") }) body
                    else String(decode64(body), Charsets.UTF_8)
                val reserved = selected.lastIndex - index
                text.lineSequence().map(String::trim).filter { it.startsWith("vless://") }
                    .mapNotNull { runCatching { node(it) }.getOrNull() }
                    .take(64 - before - reserved).toCollection(nodes)
            }
            if (nodes.size == before) skipped++
        }
        return RegionalRoutes(nodes, skipped)
    }

    fun delay(port: Int, secret: String? = null): Int? = runCatching {
        val endpoint = if (secret == null) "proxies" else "group"
        val url = URL("http://127.0.0.1:$port/$endpoint/AI-VLESS/delay?timeout=3200&expected=204" +
            "&url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204")
        val connection = url.openConnection(Proxy.NO_PROXY) as HttpURLConnection
        try {
            connection.connectTimeout = 400
            connection.readTimeout = 4000
            connection.instanceFollowRedirects = false
            if (secret != null) connection.setRequestProperty("Authorization", "Bearer $secret")
            val result = JSONObject(connection.inputStream.bufferedReader().use { it.readText() })
            if (secret == null) result.optInt("delay").takeIf { it > 0 }
            else result.keys().asSequence().map { result.optInt(it) }.filter { it > 0 }.minOrNull()
        } finally {
            connection.disconnect()
        }
    }.getOrNull()
}
