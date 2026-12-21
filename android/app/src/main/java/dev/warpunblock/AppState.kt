package dev.warpunblock

import android.content.Context
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import org.json.JSONObject

enum class Phase { IDLE, BUSY, CONNECTED, ERROR }

data class UiState(
    val phase: Phase = Phase.IDLE,
    val title: String = "Готов к подключению",
    val detail: String = "",
    /** Автоподбор: (проверено, всего, не прошло). */
    val batch: Triple<Int, Int, Int>? = null,
    /** true — идёт автоподбор профиля (не подключение). */
    val selecting: Boolean = false,
)

/** A legacy install may have used the default pair successfully without explicitly saving it. */
internal fun initialPickPending(
    savedChoice: Boolean,
    pending: Boolean?,
    history: () -> Collection<ProfileStat>,
): Boolean = !savedChoice && (pending ?: history().none { it.successes > 0 })

/** Общее состояние приложения: сервис и интерфейс живут в одном процессе. */
object AppState {
    const val LOG_LIMIT = 200
    private const val FIRST_PICK = "first_pick_pending"
    private const val PICK_OFFSET = "first_pick_offset"
    val ui = MutableStateFlow(UiState())
    val logs = MutableStateFlow<List<String>>(emptyList())
    val strategyIndex = MutableStateFlow(0)
    /** Рабочий адрес WARP из пула («ip:порт»), найденный подбором; пусто — первый в пуле. */
    val endpoint = MutableStateFlow("")
    /** Результаты подбора: индекс профиля -> задержка в мс (0 — не прошёл). */
    val results = MutableStateFlow<Map<Int, Int>>(emptyMap())
    /** Последняя задержка WARP в мс. */
    val delay = MutableStateFlow<Int?>(null)
    /** Байты (отправлено, получено) через тоннель. */
    val traffic = MutableStateFlow(0L to 0L)
    /** Момент подключения (мс), null — не подключено. */
    val since = MutableStateFlow<Long?>(null)
    /** Последняя проверка сервисов через WARP (заполняется по мере проверки). */
    val services = MutableStateFlow<List<ServiceResult>>(emptyList())
    val servicesChecking = MutableStateFlow(false)

    private lateinit var prefs: android.content.SharedPreferences

    @Synchronized fun init(context: Context) {
        if (::prefs.isInitialized) return
        prefs = context.applicationContext.getSharedPreferences("warp", Context.MODE_PRIVATE)
        // Каталог профилей сменился: номера в статистике и выборе указывают не туда — сбрасываем.
        val catalog = Strategies.fingerprint(Strategies.load(context))
        if (prefs.getString("catalog", null) != catalog) {
            if (prefs.contains("strategy") || prefs.contains("results")) {
                prefs.edit().remove("strategy").remove("endpoint").remove("results").remove(FIRST_PICK).remove(PICK_OFFSET).apply()
                ProfileStats.clear(context)
            }
            prefs.edit().putString("catalog", catalog).apply()
        }
        // Migrate once, before a manual test or an interrupted first scan can write probe statistics.
        val previous = if (prefs.contains(FIRST_PICK)) prefs.getBoolean(FIRST_PICK, true) else null
        val pending = initialPickPending(prefs.contains("strategy") || prefs.contains("endpoint"), previous) {
            ProfileStats.load(context).values
        }
        if (previous != pending) prefs.edit().putBoolean(FIRST_PICK, pending).apply()
        strategyIndex.value = prefs.getInt("strategy", 0)
        endpoint.value = prefs.getString("endpoint", "") ?: ""
        results.value = runCatching {
            val json = JSONObject(prefs.getString("results", "{}") ?: "{}")
            json.keys().asSequence().associate { it.toInt() to json.getInt(it) }
        }.getOrDefault(emptyMap())
    }

    internal fun needsFirstPick(context: Context): Boolean {
        init(context)
        return prefs.getBoolean(FIRST_PICK, true)
    }

    /** Persist pending before probes, and rotate the endpoint spread if this attempt never connects. */
    internal fun beginFirstPick(endpointCount: Int): Int {
        val offset = prefs.getInt(PICK_OFFSET, 0) % endpointCount
        check(prefs.edit().putBoolean(FIRST_PICK, true).putInt(PICK_OFFSET, (offset + 1) % endpointCount).commit()) {
            "Не удалось сохранить состояние подбора"
        }
        return offset
    }

    fun selectStrategy(index: Int) {
        strategyIndex.value = index
        prefs.edit().putInt("strategy", index).putBoolean(FIRST_PICK, false).remove(PICK_OFFSET).apply()
    }

    /** Подбор нашёл рабочую пару «профиль + адрес». */
    fun selectPair(index: Int, address: String) {
        prefs.edit().putInt("strategy", index).putString("endpoint", address)
            .putBoolean(FIRST_PICK, false).remove(PICK_OFFSET).apply()
        strategyIndex.value = index
        endpoint.value = address
    }

    /** Адрес из пула, выбранный вручную; профиль маскировки не меняется. */
    fun selectEndpoint(address: String) {
        endpoint.value = address
        prefs.edit().putString("endpoint", address).putBoolean(FIRST_PICK, false).remove(PICK_OFFSET).apply()
    }

    fun saveResults(map: Map<Int, Int>) {
        results.value = map
        val json = JSONObject()
        map.forEach { (key, value) -> json.put(key.toString(), value) }
        prefs.edit().putString("results", json.toString()).apply()
    }

    fun log(module: String, message: String) {
        logs.update { (it + "[$module] $message").takeLast(LOG_LIMIT) }
    }

    fun set(state: UiState) {
        ui.value = state
    }
}
