package dev.warpunblock

import android.content.Context

/**
 * Автоподбор: для каждого профиля поднимает отдельный экземпляр ядра без VPN и ждёт ответа WARP.
 * Останавливается на первом рабочем и сохраняет выбор. Это проверка доступности, а не качества связи.
 */
object Selector {
    @Volatile private var cancelled = false
    private var thread: Thread? = null

    val running: Boolean get() = thread?.isAlive == true

    fun cancel() {
        cancelled = true
    }

    fun start(context: Context, best: Boolean = false, testPair: Pair<Int, Int>? = null) {
        AppState.init(context)
        if (running || AppState.ui.value.phase == Phase.CONNECTED || AppState.ui.value.phase == Phase.BUSY) return
        cancelled = false
        val app = context.applicationContext
        thread = Thread { run(app, best, testPair) }.also { it.start() }
    }

    internal data class Candidate(val profile: Int, val endpoint: Int, val delay: Int)

    /** One round per endpoint. Each unfinished profile gets a turn before any gets a second try. */
    internal fun firstSweep(
        catalog: Catalog,
        offset: Int,
        alive: () -> Boolean,
        probe: (profile: Int, endpoint: Int, round: Int, progress: Triple<Int, Int, Int>) -> Int?,
    ): List<Candidate>? {
        val rounds = catalog.endpoints.size.coerceAtMost(3)
        val found = mutableMapOf<Int, Candidate>()
        var failed = 0
        repeat(rounds) { round ->
            for (index in catalog.profiles.indices) {
                if (!alive()) return null
                if (index in found) continue
                val slot = (index + round) % rounds
                val endpoint = (offset + slot * catalog.endpoints.size / rounds) % catalog.endpoints.size
                val progress = Triple(found.size + failed, catalog.size, failed)
                val delay = probe(index, endpoint, round, progress)
                if (!alive()) return null
                if (delay != null && delay > 0) found[index] = Candidate(index, endpoint, delay)
                else if (round == rounds - 1) failed++
            }
        }
        return found.values.toList()
    }

    /** Called synchronously by the foreground VPN worker, without starting a second selector. */
    internal fun firstPick(
        context: Context,
        core: Core,
        account: WarpAccount,
        catalog: Catalog,
        alive: () -> Boolean,
        report: (UiState) -> Unit,
    ): Candidate? {
        val offset = AppState.beginFirstPick(catalog.endpoints.size)
        val budget = WarpProbe.pickBudget(ProfileStats.load(context).values).coerceAtMost(2_000L)
        val rounds = catalog.endpoints.size.coerceAtMost(3)
        val candidates = firstSweep(catalog, offset, alive) { index, endpoint, round, progress ->
            val strategy = catalog.resolve(index, endpoint)
            report(UiState(Phase.BUSY, "Подбираю профиль · ${round + 1}/$rounds", strategy.name, progress))
            val delay = probe(core, strategy, account, budget, alive)
            if (alive()) {
                ProfileStats.record(context, index, delay)
                AppState.log("selector", "Profile ${index + 1} at ${catalog.endpoints[endpoint]}: ${delay?.let { "$it ms" } ?: "timeout"}")
            }
            delay
        } ?: return null
        if (!alive()) return null
        val passed = candidates.associate { it.profile to it.delay }
        AppState.saveResults(catalog.profiles.indices.associateWith { passed[it] ?: 0 })
        val best = ProfileStats.best(context, passed)
        return candidates.firstOrNull { it.profile == best }
    }

    /**
     * Проверка одного профиля отдельным экземпляром ядра на тестовых портах, без VPN.
     * Возвращает задержку WARP в мс или null. Годится и при живом подключении: основное
     * ядро слушает свои порты, а приложение исключено из VPN.
     */
    internal fun probe(core: Core, strategy: Strategy, account: WarpAccount, budget: Long, alive: () -> Boolean): Int? {
        if (!alive()) return null
        // A live core may still be watching its file provider during automatic recovery.
        core.writeProfile(strategy, account, test = true)
        if (!alive()) return null
        val test = core.start(true)
        try {
            val result = core.probe(Core.TEST_API_PORT, budget) { test.runningCompat() && alive() }
            if (!alive()) return null
            check(result.ready && test.runningCompat()) { "Тестовое ядро не загрузило профиль WARP" }
            return result.delay
        } finally {
            test.stopCompat()
            val stopDeadline = System.nanoTime() + 250_000_000L
            while (test.runningCompat() && System.nanoTime() < stopDeadline) Thread.sleep(10)
            check(!test.runningCompat()) { "Не удалось остановить тестовое ядро" }
        }
    }

    private fun run(context: Context, best: Boolean, testPair: Pair<Int, Int>?) {
        try {
            val core = Core(context)
            core.prepare()
            var account = WarpAccount.load(context.filesDir)
            if (account == null) {
                account = Bypass.register(context, alive = { !cancelled }) {
                    if (cancelled) return@register
                    AppState.set(UiState(Phase.BUSY, "Подбор профиля", it, selecting = true))
                }
            }
            val catalog = Strategies.load(context)
            val order = testPair?.let { listOf(it) } ?: catalog.searchOrder(AppState.strategyIndex.value, catalog.endpointIndex(AppState.endpoint.value))
            val results = mutableMapOf<Int, Int>()
            // Режим «лучший»: у профиля достаточно одного рабочего адреса.
            val found = mutableMapOf<Int, String>()
            val budget = if (testPair != null) WarpProbe.CONNECT_BUDGET_MS else WarpProbe.pickBudget(ProfileStats.load(context).values)
            AppState.log("selector", "${catalog.size} profiles, ${catalog.endpoints.size} endpoints, $budget ms per probe")
            var failed = 0
            for ((attempt, pair) in order.withIndex()) {
                if (cancelled) break
                val (index, endpoint) = pair
                if (best && index in found) continue
                val strategy = catalog.resolve(index, endpoint)
                val address = catalog.endpoints[endpoint]
                val name = "${strategy.name} · $address"
                AppState.set(
                    UiState(
                        Phase.BUSY, "Подбор профиля",
                        "${attempt + 1}/${order.size} · $name",
                        Triple(attempt, order.size, failed), selecting = true,
                    ),
                )
                val delay = probe(core, strategy, account, budget) { !cancelled }
                if (cancelled) break
                ProfileStats.record(context, index, delay)
                // У профиля может быть несколько попыток на разных адресах: важна удачная.
                if (delay != null || index !in results) results[index] = delay ?: 0
                if (delay == null) failed++ else found[index] = address
                AppState.saveResults(AppState.results.value + results)
                if (testPair != null) {
                    val result = delay?.let { "$it мс" } ?: "Нет ответа"
                    AppState.log("selector", "Tested profile ${index + 1} at $address: ${delay ?: "timeout"}")
                    AppState.set(UiState(Phase.IDLE, "Проверка завершена", "$name · $result"))
                    return
                }
                if (delay != null && !best) {
                    AppState.selectPair(index, address)
                    AppState.log("selector", "Selected profile ${index + 1} at $address ($delay ms)")
                    AppState.set(UiState(Phase.IDLE, "Профиль WARP подобран", "$name · $delay мс"))
                    return
                }
                val status = delay?.let { "$it ms" } ?: "timeout"
                AppState.log("selector", "Profile ${index + 1} at $address · $status")
            }
            if (best && !cancelled) {
                val index = ProfileStats.best(context, results.filterValues { it > 0 })
                if (index != null) {
                    AppState.selectPair(index, found.getValue(index))
                    AppState.log("selector", "Selected profile ${index + 1} at ${found[index]} (${results[index]} ms)")
                    AppState.set(UiState(Phase.IDLE, "Лучший профиль сохранён", "${catalog.profiles[index].name} · ${found[index]} · ${results[index]} мс"))
                    return
                }
            }
            AppState.log("selector", if (cancelled) "Search cancelled" else "No working profile")
            AppState.set(
                if (cancelled) UiState() else UiState(
                    Phase.ERROR, "Ни один профиль не прошёл",
                    "Проверьте интернет и отключите другой VPN",
                ),
            )
        } catch (error: Throwable) {
            if (cancelled) {
                AppState.set(UiState())
                return
            }
            AppState.log("selector", "Search failed (${error.javaClass.simpleName})")
            AppState.set(UiState(Phase.ERROR, "Подбор не удался", error.message ?: ""))
        }
    }
}
