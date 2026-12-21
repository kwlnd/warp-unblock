package dev.warpunblock

import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.Proxy
import java.net.URL
import java.util.concurrent.ExecutionException
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException

internal object WarpProbe {
    // Leave room for wireguard-go's second handshake on a cold connection.
    const val CONNECT_BUDGET_MS = 10_000L
    const val HEALTH_BUDGET_MS = 5_000L
    const val PICK_BUDGET_MIN_MS = 1_500L
    const val STARTUP_READY_MS = 8_000L
    const val READY_TIMEOUT_MS = 3_000L

    data class Result(val ready: Boolean, val delay: Int? = null)

    fun pickBudget(stats: Collection<ProfileStat>): Long {
        val fastest = stats.filter { it.successes > 0 }.minOfOrNull { it.totalMs / it.successes }
            ?: return PICK_BUDGET_MIN_MS
        return (fastest * 5 / 2).coerceIn(PICK_BUDGET_MIN_MS, HEALTH_BUDGET_MS)
    }

    /** At most one fresh core, before establishing TUN. Never retry a cancelled startup. */
    fun startup(alive: () -> Boolean, attempt: (Long) -> Result): Result? {
        if (!alive()) return null
        val first = attempt(CONNECT_BUDGET_MS)
        if (!alive()) return null
        if (!first.ready || first.delay != null) return first
        return attempt(HEALTH_BUDGET_MS).takeIf { alive() }
    }

    /** /version can already respond while the file provider is still empty. */
    fun waitReady(apiPort: Int, timeoutMillis: Long, alive: () -> Boolean): Boolean =
        poll(timeoutMillis, alive) { _, remaining ->
            val names = get(apiPort, "/proxies/WARP", remaining.coerceAtMost(300))?.optJSONArray("all")
            true.takeIf { names != null && (0 until names.length()).any { names.optString(it) == "WARP-WG" } }
        } == true

    private val targets = listOf(
        "https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&expected=204",
        "https%3A%2F%2F1.1.1.1%2Fcdn-cgi%2Ftrace&expected=200",
    )

    fun waitDelay(apiPort: Int, timeoutMillis: Long, alive: () -> Boolean): Int? =
        delay(apiPort, timeoutMillis, false, alive)

    /** A cold test must be able to start WireGuard without resolving a hostname first. */
    fun testDelay(apiPort: Int, timeoutMillis: Long, alive: () -> Boolean): Int? =
        delay(apiPort, timeoutMillis, true, alive)

    private fun delay(apiPort: Int, timeoutMillis: Long, test: Boolean, alive: () -> Boolean): Int? =
        poll(timeoutMillis, alive) { index, remaining ->
            val cap = if (test && index == 0) 5000 else 2000
            val budget = (if (index == 0) remaining / 2 else remaining).coerceIn(1, cap)
            val target = targets[(index + if (test) 1 else 0) % targets.size]
            val path = "/proxies/WARP/delay?timeout=${(budget - 50).coerceAtLeast(1)}&url=$target"
            get(apiPort, path, budget, test)?.optInt("delay")?.takeIf { it > 0 }
        }

    private fun get(port: Int, path: String, timeout: Int, test: Boolean = false): JSONObject? {
        val connection = URL("http://127.0.0.1:$port$path").openConnection(Proxy.NO_PROXY) as HttpURLConnection
        return try {
            connection.instanceFollowRedirects = false
            connection.connectTimeout = timeout.coerceAtMost(250)
            connection.readTimeout = timeout
            val status = connection.responseCode
            check(!test || status !in 400..499 || status == 408) { "Ядро отклонило проверку WARP (HTTP $status)" }
            if (status != 200) null
            else JSONObject(connection.inputStream.bufferedReader().use { it.readText() })
        } catch (_: java.io.IOException) {
            null
        } catch (_: org.json.JSONException) {
            check(!test) { "Некорректный ответ тестового ядра WARP" }
            null
        } finally {
            connection.disconnect()
        }
    }

    /** Poll cancellation on the caller thread even when the local API stalls mid-response. */
    private fun <T : Any> poll(timeout: Long, alive: () -> Boolean, request: (Int, Int) -> T?): T? {
        val deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(timeout)
        fun remaining() = TimeUnit.NANOSECONDS.toMillis(deadline - System.nanoTime()).coerceIn(0, Int.MAX_VALUE.toLong()).toInt()
        if (!alive() || remaining() <= 0) return null
        val task = FutureTask<T?> {
            var index = 0
            while (!Thread.currentThread().isInterrupted) {
                val budget = remaining()
                if (budget <= 0) break
                val value = request(index++, budget)
                if (value != null) return@FutureTask value
                Thread.sleep(remaining().coerceAtMost(50).toLong())
            }
            null
        }
        Thread(task, "warp-probe").apply { isDaemon = true }.start()
        try {
            while (alive() && remaining() > 0) {
                try {
                    val value = task.get(remaining().coerceIn(1, 50).toLong(), TimeUnit.MILLISECONDS)
                    return value.takeIf { alive() && remaining() > 0 }
                } catch (_: TimeoutException) {
                    // Recheck the process and cancellation flag before waiting again.
                } catch (error: ExecutionException) {
                    throw error.cause ?: error
                }
            }
            return null
        } finally {
            task.cancel(true)
        }
    }
}
