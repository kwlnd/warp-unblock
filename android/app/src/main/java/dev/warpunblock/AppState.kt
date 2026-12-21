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

/** Общее состояние приложения: сервис и интерфейс живут в одном процессе. */
object AppState {
    const val LOG_LIMIT = 200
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

    fun init(context: Context) {
        if (::prefs.isInitialized) return
        prefs = context.applicationContext.getSharedPreferences("warp", Context.MODE_PRIVATE)
        // Каталог профилей сменился: номера в статистике и выборе указывают не туда — сбрасываем.
        val catalog = Strategies.fingerprint(Strategies.load(context))
        if (prefs.getString("catalog", null) != catalog) {
            if (prefs.contains("strategy") || prefs.contains("results")) {
                prefs.edit().remove("strategy").remove("endpoint").remove("results").apply()
                ProfileStats.clear(context)
            }
            prefs.edit().putString("catalog", catalog).apply()
        }
        strategyIndex.value = prefs.getInt("strategy", 0)
        endpoint.value = prefs.getString("endpoint", "") ?: ""
        results.value = runCatching {
            val json = JSONObject(prefs.getString("results", "{}") ?: "{}")
            json.keys().asSequence().associate { it.toInt() to json.getInt(it) }
        }.getOrDefault(emptyMap())
    }

    fun selectStrategy(index: Int) {
        strategyIndex.value = index
        prefs.edit().putInt("strategy", index).apply()
    }

    /** Подбор нашёл рабочую пару «профиль + адрес». */
    fun selectPair(index: Int, address: String) {
        selectStrategy(index)
        endpoint.value = address
        prefs.edit().putString("endpoint", address).apply()
    }

    /** Адрес из пула, выбранный вручную; профиль маскировки не меняется. */
    fun selectEndpoint(address: String) {
        endpoint.value = address
        prefs.edit().putString("endpoint", address).apply()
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
