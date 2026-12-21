package dev.warpunblock

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.VpnService
import android.os.ParcelFileDescriptor
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import hev.htproxy.TProxyService
import java.io.File

/** In explicit modes only the user's choices apply. The VPN process must always bypass itself. */
internal fun vpnPackages(mode: String, self: String, selected: Set<String>, defaults: () -> Set<String>): Set<String> =
    when (mode) {
        "allow" -> selected - self
        "exclude" -> selected + self
        "rules" -> defaults() + self
        else -> setOf(self)
    }

/**
 * VPN-сервис: поднимает ядро mihomo (локальный mixed-порт), создаёт TUN и пробрасывает его в ядро
 * через hev-socks5-tunnel. Само приложение исключено из VPN, чтобы WireGuard-трафик ядра не зациклился.
 */
class WarpVpnService : VpnService() {
    private var worker: Thread? = null
    @Volatile private var stopping = false
    @Volatile private var mihomo: Process? = null
    private var tun: ParcelFileDescriptor? = null
    private var tproxy: TProxyService? = null
    private var account: WarpAccount? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        AppState.init(this)
        if (intent?.action == ACTION_STOP) {
            shutdown(UiState())
            return START_NOT_STICKY
        }
        if (Selector.running) { stopSelf(startId); return START_NOT_STICKY }
        if (intent == null && !alwaysOn() && !Preferences(this).autoConnect && !Preferences(this).boot) { stopSelf(startId); return START_NOT_STICKY }
        if (worker?.isAlive != true) {
            startForegroundCompat("Подключаю…")
            stopping = false
            AppState.set(UiState(Phase.BUSY, "Подключаю…", "Готовлю ядро"))
            worker = Thread { run() }.also { it.start() }
        }
        return if (alwaysOn() || Preferences(this).autoConnect || Preferences(this).boot) START_STICKY else START_NOT_STICKY
    }

    private fun alwaysOn() = android.os.Build.VERSION.SDK_INT >= 29 && isAlwaysOn

    @Synchronized private fun progress(state: UiState) {
        if (!stopping) AppState.set(state)
    }

    private fun run() {
        try {
            val core = Core(this)
            core.prepare()
            if (stopping) return
            var account = WarpAccount.load(filesDir)
            if (account == null) {
                account = Bypass.register(this, alive = { !stopping }) {
                    progress(UiState(Phase.BUSY, "Подключаю…", it))
                }
            }
            if (stopping) return
            this.account = account
            val catalog = Strategies.load(this)
            val picked = if (AppState.needsFirstPick(this)) {
                updateNotification("Подбираю лучший профиль…")
                val candidate = Selector.firstPick(this, core, account, catalog, { !stopping }, ::progress)
                if (stopping) return
                checkNotNull(candidate) {
                    "Не удалось подобрать профиль WARP. Проверьте интернет и повторите подключение или выберите профиль вручную."
                }
            } else null
            if (stopping) return
            val index = picked?.profile ?: AppState.strategyIndex.value
            val endpoint = picked?.endpoint ?: catalog.endpointIndex(AppState.endpoint.value)
            val strategy = catalog.resolve(index, endpoint)
            if (picked != null) {
                progress(UiState(Phase.BUSY, "Подключаю…", "Выбран профиль ${strategy.name} · ${picked.delay} мс"))
                updateNotification("Подключаю…")
            }
            AppState.log("warp", "Profile ${index + 1} at ${strategy.endpoint}:${strategy.port}")
            core.writeProfile(strategy, account)
            if (stopping) return
            core.prepareRegional()
            if (stopping) return
            val result = WarpProbe.startup({ !stopping }) { budget ->
                val retry = mihomo != null
                if (retry) {
                    AppState.log("warp", "Retrying the same profile and endpoint with a fresh core")
                    stopCoreForRestart()
                }
                if (stopping) return@startup WarpProbe.Result(false)
                val detail = if (retry) "Повторяю проверку на том же адресе" else "Проверяю тоннель WARP"
                progress(UiState(Phase.BUSY, "Подключаю…", detail))
                val current = startCore(core) ?: return@startup WarpProbe.Result(false)
                core.probe(Core.API_PORT, budget, WarpProbe.STARTUP_READY_MS) { !stopping && current.runningCompat() }
            } ?: return
            if (stopping) return
            val process = mihomo ?: return
            check(process.runningCompat()) { "Ядро остановилось при запуске.\n" + core.logTail(8) }
            check(result.ready) { "Ядро не загрузило профиль WARP.\n" + core.logTail(8) }
            val delay = result.delay
            ProfileStats.record(this, index, delay)
            if (delay == null) {
                AppState.log("warp", "Neither probe target responded after retrying the same pair")
                error("Не удалось проверить WARP по двум адресам. Проверьте интернет или попробуйте автоподбор.")
            }
            if (stopping) return
            AppState.log("warp", "Latency $delay ms")
            if (!establishTun()) return
            synchronized(this) {
                if (stopping) return
                if (picked != null) AppState.selectPair(index, catalog.endpoints[endpoint])
                AppState.log("vpn", "Tunnel started")
                AppState.delay.value = delay
                AppState.traffic.value = 0L to 0L
                AppState.since.value = System.currentTimeMillis()
                AppState.set(UiState(Phase.CONNECTED, "Обход работает", "WARP отвечает · $delay мс"))
                updateNotification("Обход работает")
            }
            checkRegional(core, delay)
            health(core, process)
        } catch (error: Throwable) {
            if (!stopping) {
                AppState.log("vpn", "Connection failed (${error.javaClass.simpleName})")
                shutdown(UiState(Phase.ERROR, "Не удалось подключиться", error.message ?: ""))
            }
        }
    }

    private fun startCore(core: Core): Process? {
        if (stopping) return null
        val process = core.start(false)
        mihomo = process
        // A stop action may arrive between ProcessBuilder.start() and publication.
        if (!stopping) return process
        process.stopCompat()
        return null
    }

    private fun stopCoreForRestart() {
        val old = mihomo ?: return
        old.stopCompat()
        val deadline = System.nanoTime() + 2_000_000_000L
        while (!stopping && old.runningCompat() && System.nanoTime() < deadline) Thread.sleep(20)
        check(stopping || !old.runningCompat()) { "Не удалось остановить ядро перед повторным запуском" }
    }

    private fun checkRegional(core: Core, warpDelay: Int) {
        val routes = core.regional
        val delay = if (routes.nodes.isNotEmpty()) Regional.delay(Core.API_PORT) else null
        if (stopping) return
        val warning = routes.warning(delay)
        RegionalStatus.warning.value = warning
        val detail = warning ?: "WARP отвечает · $warpDelay мс"
        AppState.set(UiState(Phase.CONNECTED, "Обход работает", detail))
    }

    private fun establishTun(): Boolean {
        val builder = Builder()
            .setSession("WARP Unblock")
            .setMtu(1500)
            .addAddress("198.18.0.1", 30)
            .addAddress("fdfe:dcba:9876::1", 126)
            .addRoute("0.0.0.0", 0)
            .addRoute("::", 0)
            .addDnsServer("1.1.1.1")
        val preferences = Preferences(this)
        val mode = preferences.appMode
        val packages = vpnPackages(mode, packageName, preferences.apps) {
            val direct = try {
                assets.open("lists/direct-android-packages.txt").bufferedReader().useLines { lines ->
                    lines.map(String::trim).filter(String::isNotEmpty).toSet()
                }
            } catch (_: java.io.IOException) {
                AppState.log("vpn", "Bundled app exclusions unavailable, keeping apps inside VPN")
                return@vpnPackages emptySet()
            }
            @Suppress("DEPRECATION")
            packageManager.getInstalledApplications(0).mapNotNullTo(mutableSetOf()) { app ->
                app.packageName.takeIf { it in direct }
            }
        }
        var applied = 0
        for (pkg in packages) {
            try {
                if (mode == "allow") builder.addAllowedApplication(pkg) else builder.addDisallowedApplication(pkg)
                applied++
            } catch (_: PackageManager.NameNotFoundException) {
                // An app can disappear between enumeration and VPN setup.
            }
        }
        check(mode != "allow" || applied > 0) { "Выберите хотя бы одно установленное приложение для VPN" }
        if (stopping) return false
        val config = File(filesDir, "hev.yml")
        config.writeText(
            """
            tunnel:
              mtu: 1500
              ipv4: 198.18.0.1
              ipv6: 'fdfe:dcba:9876::1'
            socks5:
              port: ${Core.PROXY_PORT}
              address: 127.0.0.1
              udp: 'udp'
            misc:
              task-stack-size: 81920
              log-level: warn
            """.trimIndent() + "\n",
        )
        if (stopping) return false
        val fd = builder.establish() ?: error("Система не выдала VPN-интерфейс (разрешение отозвано?)")
        synchronized(this) {
            if (stopping) {
                fd.close()
                return false
            }
            tun = fd
            val service = TProxyService()
            tproxy = service
            service.TProxyStartService(config.absolutePath, fd.fd)
        }
        return true
    }

    /**
     * Проверка тоннеля раз в 30 секунд; ошибка проверки тоннель не рвёт. Два промаха подряд —
     * и, если включено, поиск другого рабочего профиля с переподключением ядра (TUN остаётся).
     */
    private fun health(core: Core, started: Process) {
        var process = started
        var counter = 0
        var failures = 0
        while (!stopping && process.runningCompat()) {
            Thread.sleep(1000)
            runCatching {
                val stats = tproxy?.TProxyGetStats()
                if (stats != null && stats.size >= 4) AppState.traffic.value = stats[1] to stats[3]
            }
            if (++counter < 30) continue
            counter = 0
            val result = core.probe(Core.API_PORT, WarpProbe.HEALTH_BUDGET_MS) { !stopping && process.runningCompat() }
            if (stopping) return
            if (!result.ready) {
                AppState.delay.value = null
                failures = 0
                counter = 20
                AppState.set(UiState(Phase.CONNECTED, "Проверка WARP недоступна", "Ядро не ответило, повторю через 10 с"))
                continue
            }
            val delay = result.delay
            AppState.delay.value = delay
            if (delay != null) {
                failures = 0
                checkRegional(core, delay)
                continue
            }
            failures++
            val auto = Preferences(this).autoSwitch
            if (failures >= 2 && auto) {
                failures = 0
                switchProfile(core)?.let { process = it }
                continue
            }
            // Один промах бывает от сети; второй проверяем уже через 10 с.
            counter = 20
            AppState.set(UiState(Phase.CONNECTED, "Нет связи с WARP", if (auto) "Повторю проверку через 10 с" else "Проверка не прошла, повторю через 10 с"))
        }
        if (!stopping) {
            AppState.log("mihomo", "Core stopped unexpectedly")
            shutdown(UiState(Phase.ERROR, "Ядро остановилось", core.logTail(6)))
        }
    }

    /**
     * WARP перестал отвечать: проверяет тот же профиль на следующих адресах пула (сломанный —
     * последним), затем другие профили, и перезапускает основное ядро на первой рабочей паре.
     * Провайдер обычно режет конкретный адрес, а маскировка работает на соседнем. Возвращает ядро.
     */
    private fun switchProfile(core: Core): Process? {
        val account = this.account ?: return null
        val catalog = Strategies.load(this)
        val profile = AppState.strategyIndex.value.coerceIn(catalog.profiles.indices)
        val broken = catalog.endpointIndex(AppState.endpoint.value)
        AppState.log("warp", "${catalog.endpoints[broken]} timed out, switching endpoint")
        updateNotification("Ищу другой адрес…")
        val budget = WarpProbe.pickBudget(ProfileStats.load(this).values)
        val order = catalog.searchOrder(profile, broken + 1)
        for ((attempt, pair) in order.withIndex()) {
            if (stopping) return null
            val (index, endpoint) = pair
            val strategy = catalog.resolve(index, endpoint)
            val address = catalog.endpoints[endpoint]
            AppState.set(UiState(Phase.BUSY, "WARP пропал · ищу адрес", "${attempt + 1}/${order.size} · ${strategy.name} · $address"))
            val delay = runCatching { Selector.probe(core, strategy, account, budget) { !stopping } }.getOrElse {
                if (!stopping) {
                    AppState.log("mihomo", "Could not test replacement profile (${it.javaClass.simpleName})")
                    AppState.set(UiState(Phase.CONNECTED, "Подбор недоступен", "Повторю проверку текущего профиля позже"))
                    updateNotification("Подбор недоступен")
                }
                return null
            }
            if (stopping) return null
            ProfileStats.record(this, index, delay)
            if (delay == null) continue
            AppState.log("warp", "Switching to profile ${index + 1} at $address ($delay ms)")
            stopCoreForRestart()
            if (stopping) return null
            core.writeProfile(strategy, account)
            val fresh = startCore(core) ?: return null
            val result = core.probe(Core.API_PORT, WarpProbe.CONNECT_BUDGET_MS, WarpProbe.STARTUP_READY_MS) {
                !stopping && fresh.runningCompat()
            }
            if (stopping) return null
            AppState.selectPair(index, address)
            val ok = result.delay
            AppState.delay.value = ok
            AppState.set(
                if (ok != null) UiState(Phase.CONNECTED, "Обход работает", "WARP отвечает · $ok мс")
                else UiState(Phase.CONNECTED, "Нет связи с WARP", "Новый профиль не ответил, повторю проверку"),
            )
            updateNotification(if (ok != null) "Обход работает" else "Нет связи с WARP")
            return fresh
        }
        AppState.log("warp", "No response from any profile, retrying later")
        AppState.set(UiState(Phase.CONNECTED, "Нет связи с WARP", "Другие профили тоже не ответили, повторю позже"))
        updateNotification("Нет связи с WARP")
        return null
    }

    @Synchronized private fun shutdown(result: UiState) {
        stopping = true
        RegionalStatus.warning.value = null
        runCatching { tproxy?.TProxyStopService() }
        tproxy = null
        runCatching { tun?.close() }
        tun = null
        mihomo?.stopCompat()
        mihomo = null
        AppState.since.value = null
        AppState.delay.value = null
        AppState.set(result)
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onRevoke() = shutdown(UiState())

    @Synchronized override fun onDestroy() {
        stopping = true
        RegionalStatus.warning.value = null
        runCatching { tproxy?.TProxyStopService() }
        runCatching { tun?.close() }
        mihomo?.stopCompat()
        super.onDestroy()
    }

    private fun notification(text: String): Notification {
        val manager = getSystemService(NotificationManager::class.java)
        if (android.os.Build.VERSION.SDK_INT >= 26) {
            manager.createNotificationChannel(
                NotificationChannel(CHANNEL, "Подключение", NotificationManager.IMPORTANCE_LOW),
            )
        }
        val openIntent = Intent(this, MainActivity::class.java)
            .setAction(Intent.ACTION_MAIN)
            .addCategory(Intent.CATEGORY_LAUNCHER)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        val open = PendingIntent.getActivity(
            this, 0, openIntent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val stop = PendingIntent.getService(
            this, 1, Intent(this, WarpVpnService::class.java).setAction(ACTION_STOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_notify)
            // Цветом знака в шторке обозначается состояние, как в трее Windows.
            .setColor(stateTint(text))
            .setContentTitle("WARP Unblock")
            .setContentText(text)
            .setContentIntent(open)
            .addAction(0, "Открыть", open)
            .addAction(0, "Отключить", stop)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setOnlyAlertOnce(true)
            .setOngoing(true)
            .build()
    }

    /** Цвет состояния по тексту уведомления: подключение, работает, нет связи. */
    private fun stateTint(text: String): Int = when {
        text.startsWith("Нет связи") -> 0xFFF2666D.toInt()
        text.startsWith("Обход работает") -> 0xFFFD8119.toInt()
        else -> 0xFFF0B429.toInt()
    }

    private fun startForegroundCompat(text: String) {
        ServiceCompat.startForeground(
            this, NOTIFICATION_ID, notification(text),
            if (android.os.Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0,
        )
    }

    @Synchronized private fun updateNotification(text: String) {
        if (stopping) return
        getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification(text))
    }

    companion object {
        const val ACTION_START = "dev.warpunblock.START"
        const val ACTION_STOP = "dev.warpunblock.STOP"
        private const val CHANNEL = "connection"
        private const val NOTIFICATION_ID = 1
    }
}
