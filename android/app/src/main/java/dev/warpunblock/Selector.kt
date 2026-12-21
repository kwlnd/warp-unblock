package dev.warpunblock

import android.content.Context

/** Probe the draft pair without changing the saved selection until a search succeeds. */
object Selector {
    @Volatile private var cancelled = false
    private var thread: Thread? = null

    val running: Boolean get() = thread?.isAlive == true

    fun cancel() {
        cancelled = true
    }

    enum class Mode { FIRST, BEST, TEST }

    fun start(context: Context, mode: Mode, profile: Int, endpoint: Int) {
        AppState.init(context)
        if (running || AppState.ui.value.phase == Phase.CONNECTED || AppState.ui.value.phase == Phase.BUSY) return
        cancelled = false
        val app = context.applicationContext
        thread = Thread { run(app, mode, profile, endpoint) }.also { it.start() }
    }

    internal data class Candidate(val profile: Int, val endpoint: Int, val delay: Int)

    private const val QUICK_MS = 3_000L

    /**
     * Compare the saved address first, then explore each other address once until one responds.
     * A confirmed endpoint gives every unresolved profile a full handshake, including profiles
     * already tried on it with the short budget. Without a hit, distribute the full retries.
     * Worst case for P profiles and E endpoints: P + E - 1 discovery probes, P full checks,
     * and at most P - 1 short retries on a different endpoint after a partial success.
     */
    internal fun bestSweep(
        catalog: Catalog,
        profile: Int,
        offset: Int,
        alive: () -> Boolean,
        probe: (profile: Int, endpoint: Int, budget: Long, progress: Triple<Int, Int, Int>) -> Int?,
    ): List<Candidate>? {
        val endpoints = catalog.endpointSpread(offset)
        val profiles = catalog.profiles.indices.map { (profile + it) % catalog.size }
        val found = mutableMapOf<Int, Candidate>()
        val full = mutableMapOf<Int, Int>()
        var failed = 0
        fun checkPair(index: Int, endpoint: Int, budget: Long): Boolean {
            if (!alive()) return false
            val delay = probe(index, endpoint, budget, Triple(found.size + failed, catalog.size, failed))
            if (!alive()) return false
            if (delay != null && delay > 0) found[index] = Candidate(index, endpoint, delay)
            return true
        }
        for (index in profiles) {
            if (!checkPair(index, endpoints.first(), QUICK_MS)) return null
            if (found.isNotEmpty()) break
        }
        for (position in 1 until endpoints.size) {
            if (found.isNotEmpty()) break
            if (!checkPair(profiles[position % profiles.size], endpoints[position], QUICK_MS)) return null
        }
        for ((position, index) in profiles.withIndex()) {
            if (index in found) continue
            val known = found.values.firstOrNull()?.endpoint
            val endpoint = known ?: endpoints[position % endpoints.size]
            full[index] = endpoint
            if (!checkPair(index, endpoint, WarpProbe.CONNECT_BUDGET_MS)) return null
        }
        val known = found.values.firstOrNull()?.endpoint
        if (known != null && endpoints.size > 1) {
            val alternatives = endpoints.filter { it != known }
            for ((position, index) in profiles.withIndex()) {
                if (index in found) continue
                val endpoint = if (full[index] != known) known else alternatives[position % alternatives.size]
                if (!checkPair(index, endpoint, QUICK_MS)) return null
                if (index !in found) failed++
            }
        }
        return found.values.toList()
    }

    /** One round per endpoint. Each unfinished profile gets a turn before any gets a second try. */
    internal fun firstSweep(
        catalog: Catalog,
        offset: Int,
        alive: () -> Boolean,
        probe: (profile: Int, endpoint: Int, round: Int, progress: Triple<Int, Int, Int>) -> Int?,
    ): List<Candidate>? {
        val spread = catalog.endpointSpread(offset).take(3)
        val rounds = spread.size
        val found = mutableMapOf<Int, Candidate>()
        var failed = 0
        repeat(rounds) { round ->
            for (index in catalog.profiles.indices) {
                if (!alive()) return null
                if (index in found) continue
                val slot = (index + round) % rounds
                val endpoint = if (round == rounds - 1) found.values.firstOrNull()?.endpoint ?: spread[slot] else spread[slot]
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
        val rounds = catalog.endpoints.size.coerceAtMost(3)
        val candidates = firstSweep(catalog, offset, alive) { index, endpoint, round, progress ->
            val strategy = catalog.resolve(index, endpoint)
            report(UiState(Phase.BUSY, "Подбираю профиль · ${round + 1}/$rounds", strategy.name, progress))
            val budget = if (round == rounds - 1) WarpProbe.CONNECT_BUDGET_MS else QUICK_MS
            val delay = probe(core, strategy, account, budget, alive)
            if (alive()) {
                AppState.log("selector", "Profile ${index + 1} at ${catalog.endpoints[endpoint]}: ${delay?.let { "$it ms" } ?: "timeout"}")
            }
            delay
        } ?: return null
        if (!alive()) return null
        return finishComparison(context, catalog, candidates, alive)
    }

    private fun finishComparison(
        context: Context,
        catalog: Catalog,
        candidates: List<Candidate>,
        alive: () -> Boolean,
    ): Candidate? {
        val passed = candidates.associate { it.profile to it.delay }
        // Record one outcome per profile. Exploratory misses are not completed comparisons.
        for (index in catalog.profiles.indices) {
            if (!alive()) return null
            ProfileStats.record(context, index, passed[index])
        }
        if (!alive()) return null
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
        try {
            core.writeProfile(strategy, account, test = true)
            if (!alive()) return null
            val test = core.start(true)
            try {
                val port = core.testApiPort
                val running = { alive() && test.runningCompat() }
                val ready = WarpProbe.waitReady(port, WarpProbe.STARTUP_READY_MS, running)
                if (!alive()) return null
                check(ready) { "Тестовое ядро не загрузило профиль WARP.\n${core.testLogTail()}" }
                val delay = WarpProbe.testDelay(port, budget, running)
                if (!alive()) return null
                val reachable = delay != null || WarpProbe.waitReady(port, 600, running)
                if (!alive()) return null
                check(reachable && test.runningCompat()) {
                    "Прервалась связь с тестовым ядром WARP.\n${core.testLogTail()}"
                }
                return delay
            } finally {
                test.stopCompat()
                val stopDeadline = System.nanoTime() + 2_000_000_000L
                while (test.runningCompat() && System.nanoTime() < stopDeadline) Thread.sleep(20)
                check(!test.runningCompat()) { "Не удалось остановить тестовое ядро" }
            }
        } finally {
            core.clearTest()
        }
    }

    private fun run(context: Context, mode: Mode, profile: Int, offset: Int) {
        try {
            val core = Core(context)
            var account = WarpAccount.load(context.filesDir)
            if (account == null) {
                account = Bypass.register(context, alive = { !cancelled }) {
                    if (cancelled) return@register
                    AppState.set(UiState(Phase.BUSY, "Подбор профиля", it, selecting = true))
                }
            }
            val catalog = Strategies.load(context)
            if (mode == Mode.BEST) {
                var attempt = 0
                val candidates = bestSweep(catalog, profile, offset, { !cancelled }) { index, endpoint, budget, progress ->
                    val strategy = catalog.resolve(index, endpoint)
                    val address = catalog.endpoints[endpoint]
                    val title = if (progress.first == 0) "Ищу адрес · попытка ${++attempt}" else "Сравниваю профили"
                    AppState.set(UiState(Phase.BUSY, title, "${strategy.name} · $address", progress, selecting = true))
                    val delay = probe(core, strategy, account, budget) { !cancelled }
                    if (!cancelled) {
                        AppState.log("selector", "Profile ${index + 1} at $address ($budget ms): ${delay?.let { "$it ms" } ?: "timeout"}")
                    }
                    delay
                }
                if (cancelled || candidates == null) {
                    AppState.set(UiState())
                    return
                }
                val selected = finishComparison(context, catalog, candidates) { !cancelled }
                if (cancelled) {
                    AppState.set(UiState())
                    return
                }
                if (selected == null) {
                    AppState.set(UiState(Phase.ERROR, "Ни один профиль не прошёл", "Не удалось проверить WARP. Проверьте интернет и отключите другой VPN."))
                    return
                }
                val address = catalog.endpoints[selected.endpoint]
                AppState.selectPair(selected.profile, address)
                AppState.log("selector", "Selected profile ${selected.profile + 1} at $address (${selected.delay} ms)")
                AppState.set(UiState(Phase.IDLE, "Лучший профиль сохранён", "${catalog.profiles[selected.profile].name} · $address · ${selected.delay} мс"))
                return
            }
            val order = if (mode == Mode.TEST) listOf(profile to offset) else catalog.searchOrder(profile, offset)
            val results = mutableMapOf<Int, Int>()
            val budget = if (mode == Mode.TEST) WarpProbe.CONNECT_BUDGET_MS else WarpProbe.pickBudget(ProfileStats.load(context).values)
            AppState.log("selector", "${catalog.size} profiles, ${catalog.endpoints.size} endpoints, $budget ms per probe")
            var failed = 0
            for ((attempt, pair) in order.withIndex()) {
                if (cancelled) break
                val (index, endpoint) = pair
                val strategy = catalog.resolve(index, endpoint)
                val address = catalog.endpoints[endpoint]
                val name = "${strategy.name} · $address"
                AppState.set(
                    UiState(
                        Phase.BUSY, "Подбор профиля",
                        name,
                        Triple(attempt, order.size, failed), selecting = true,
                    ),
                )
                val delay = probe(core, strategy, account, budget) { !cancelled }
                if (cancelled) break
                ProfileStats.record(context, index, delay)
                // У профиля может быть несколько попыток на разных адресах: важна удачная.
                if (delay != null || index !in results) results[index] = delay ?: 0
                if (delay == null) failed++
                AppState.saveResults(AppState.results.value + results)
                if (mode == Mode.TEST) {
                    val result = delay?.let { "$it мс" } ?: "Нет ответа"
                    AppState.log("selector", "Tested profile ${index + 1} at $address: ${delay ?: "timeout"}")
                    AppState.set(UiState(Phase.IDLE, "Проверка завершена", "$name · $result"))
                    return
                }
                if (delay != null) {
                    AppState.selectPair(index, address)
                    AppState.log("selector", "Selected profile ${index + 1} at $address ($delay ms)")
                    AppState.set(UiState(Phase.IDLE, "Профиль WARP подобран", "$name · $delay мс"))
                    return
                }
                val status = delay?.let { "$it ms" } ?: "timeout"
                AppState.log("selector", "Profile ${index + 1} at $address · $status")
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
