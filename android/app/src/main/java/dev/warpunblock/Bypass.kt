package dev.warpunblock

import android.content.Context
import org.json.JSONArray
import java.io.File
import java.net.InetSocketAddress
import java.net.Proxy
import java.util.concurrent.CancellationException

/**
 * Обход DPI для регистрации WARP без root: локальный SOCKS-прокси ByeDPI (аналог zapret/tpws),
 * через который идёт только запрос регистрации. Сначала пробуем напрямую, потом по очереди
 * способы из общего с Windows registration.json (там же их варианты для winws).
 */
object Bypass {

    /** Ключи ByeDPI, которые можно задавать в общем файле: только десинхронизация. */
    private val ALLOWED = setOf("--split", "--disorder", "--fake", "--ttl", "--tlsrec", "--oob", "--mod-http")

    /** Способы обхода из общего с Windows registration.json; у Android — вариант `byedpi`. */
    internal fun parse(json: String): List<Pair<String, List<String>>> {
        val array = JSONArray(json)
        return (0 until array.length()).map { array.getJSONObject(it) }.mapNotNull { item ->
            val args = item.optJSONArray("byedpi") ?: return@mapNotNull null
            val list = (0 until args.length()).map { args.getString(it) }
            require(list.isNotEmpty() && list.size <= 16) { "Пустой способ: ${item.getString("name")}" }
            list.forEachIndexed { i, arg ->
                if (arg.startsWith("--")) require(arg in ALLOWED) { "Недопустимый ключ ByeDPI: $arg" }
                else require(i > 0 && Regex("[-+0-9a-z:]{1,16}").matches(arg)) { "Недопустимое значение: $arg" }
            }
            item.getString("name") to list
        }
    }

    fun register(context: Context, alive: () -> Boolean = { true }, report: (String) -> Unit): WarpAccount {
        fun checkActive() {
            if (!alive()) throw CancellationException("Registration cancelled")
        }
        checkActive()
        val dir = context.filesDir
        report("Регистрирую аккаунт WARP")
        AppState.log("registration", "Registering directly")
        var last: Throwable? = null
        try {
            return WarpAccount.register(dir, null, 8_000).also { AppState.log("registration", "Account ready") }
        } catch (error: Exception) {
            last = error
            AppState.log("registration", "Direct request failed (${error.javaClass.simpleName})")
        }
        checkActive()
        val binary = File(context.applicationInfo.nativeLibraryDir, "libbyedpi.so")
        if (!binary.isFile) throw IllegalStateException(last?.message ?: "Регистрация не удалась")
        val log = File(context.filesDir, "byedpi.log")
        val methods = parse(context.assets.open("registration.json").bufferedReader().use { it.readText() })
        for ((index, method) in methods.withIndex()) {
            checkActive()
            val (name, args) = method
            report("Обход DPI для регистрации: ${index + 1}/${methods.size} · $name")
            AppState.log("byedpi", "Registration attempt ${index + 1}/${methods.size}")
            val port = java.net.ServerSocket(0, 1, java.net.InetAddress.getByName("127.0.0.1")).use { it.localPort }
            val process = ProcessBuilder(
                listOf(binary.absolutePath, "--ip", "127.0.0.1", "--port", "$port") + args,
            ).logged(log)
            try {
                repeat(5) {
                    checkActive()
                    if (process.runningCompat()) Thread.sleep(100)
                }
                checkActive()
                if (!process.runningCompat()) {
                    AppState.log("byedpi", "Method rejected, trying next")
                    continue
                }
                val proxy = Proxy(Proxy.Type.SOCKS, InetSocketAddress("127.0.0.1", port))
                val account = WarpAccount.register(dir, proxy, 6_000)
                AppState.log("registration", "Account ready via ByeDPI")
                return account
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                last = error
            } finally {
                process.stopCompat()
            }
        }
        checkActive()
        AppState.log("registration", "All methods failed")
        throw IllegalStateException(
            "Не удалось зарегистрировать WARP даже с обходом DPI. " +
                "Импортируйте профиль с компьютера в разделе «Настройки → Данные».",
            last,
        )
    }
}
