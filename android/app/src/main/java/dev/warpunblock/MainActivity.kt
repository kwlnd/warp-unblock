package dev.warpunblock

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.VpnService
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import kotlinx.coroutines.delay

class MainActivity : ComponentActivity() {
    private var onboarding by mutableStateOf(false)
    private val vpnPermission = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        if (it.resultCode == RESULT_OK) startVpn()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        connectIfRequested()
    }

    /** Плитка в шторке просит подключиться, а разрешение на VPN ещё не выдано. */
    private fun connectIfRequested() {
        if (intent.getBooleanExtra(EXTRA_CONNECT, false)) {
            intent.removeExtra(EXTRA_CONNECT)
            val phase = AppState.ui.value.phase
            if (phase != Phase.CONNECTED && phase != Phase.BUSY) toggle()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        AppState.init(this)
        connectIfRequested()
        if (!onboarding && Preferences(this).autoConnect && VpnService.prepare(this) == null && AppState.ui.value.phase == Phase.IDLE) toggle()
        UpdateState.checkOnStart(this)
        Mog.on = Preferences(this).renat
        setContent {
            WarpTheme {
                Screen(
                    onToggle = ::toggle,
                    onPick = { mode, profile, endpoint -> Selector.start(this, mode, profile, endpoint) },
                )
                if (onboarding) FirstConnectionDialog(
                    onDismiss = { onboarding = false },
                    onContinue = { onboarding = false; toggle() },
                ) else UpdateDialog()
            }
        }
    }

    private fun toggle() {
        val state = AppState.ui.value
        when {
            Selector.running -> Selector.cancel()
            state.phase == Phase.CONNECTED || state.phase == Phase.BUSY -> stopVpn()
            Preferences(this).let { !it.askedRegional && it.regionalSources.isEmpty() } -> onboarding = true
            else -> {
                if (Build.VERSION.SDK_INT >= 33 &&
                    checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
                ) {
                    requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
                }
                val intent = VpnService.prepare(this)
                if (intent != null) vpnPermission.launch(intent) else startVpn()
            }
        }
    }

    companion object {
        const val EXTRA_CONNECT = "dev.warpunblock.CONNECT"
    }

    private fun startVpn() {
        ContextCompat.startForegroundService(
            this,
            Intent(this, WarpVpnService::class.java).setAction(WarpVpnService.ACTION_START),
        )
        // Один раз при первом подключении: иначе MIUI и другие оболочки гасят VPN при блокировке.
        val prefs = Preferences(this)
        if (!prefs.askedBackground && !Background.unrestricted(this)) {
            prefs.askedBackground = true
            Background.requestUnrestricted(this)
        }
    }

    private fun stopVpn() {
        startService(Intent(this, WarpVpnService::class.java).setAction(WarpVpnService.ACTION_STOP))
    }
}

private val tabs = listOf(
    Triple(0, "Связь", R.drawable.ic_lucide_globe),
    Triple(2, "Списки", R.drawable.ic_lucide_list_checks),
    Triple(3, "Настройки", R.drawable.ic_lucide_settings),
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun Screen(onToggle: () -> Unit, onPick: (Selector.Mode, Int, Int) -> Unit, initialTab: Int = 0, initialSection: Int = 0) {
    val p = LocalPalette.current
    val ui by AppState.ui.collectAsState()
    var tab by rememberSaveable { mutableIntStateOf(initialTab) }
    var section by rememberSaveable { mutableIntStateOf(initialSection) }
    var about by remember { mutableStateOf(false) }
    val listsEditor = remember { ListsEditor() }
    BackHandler(tab != 0) { tab = if (tab == 4) 3 else 0 }
    if (about) AlertDialog(
        onDismissRequest = { about = false },
        title = { Text("WARP Unblock") },
        text = { Text("Android · v${BuildConfig.VERSION_NAME}") },
        confirmButton = { TextButton(onClick = { about = false; section = 2; tab = 3 }) { Text("Данные и обновления") } },
        dismissButton = { TextButton(onClick = { about = false }) { Text("Закрыть") } },
    )
    val active = ui.phase == Phase.CONNECTED || ui.phase == Phase.BUSY
    val snackbar = remember { SnackbarHostState() }
    val color = stateColor(ui)
    // Всплывашки с итогом, как в Windows-версии: подключено, отключено, ошибка.
    var previous by remember { mutableStateOf(ui.phase) }
    LaunchedEffect(ui.phase, ui.title) {
        val message = when {
            ui.phase == previous -> null
            ui.phase == Phase.CONNECTED -> "Подключено"
            ui.phase == Phase.ERROR -> ui.title
            ui.phase == Phase.IDLE && previous == Phase.CONNECTED -> "Отключено"
            else -> null
        }
        previous = ui.phase
        if (message != null) {
            snackbar.currentSnackbarData?.dismiss()
            snackbar.showSnackbar(message)
        }
    }
    // Ренат мод: его фото на фоне всего интерфейса, поверхности над ним полупрозрачные.
    Box(Modifier.fillMaxSize()) {
    if (Mog.on) {
        Image(
            painterResource(renatPhoto(ui)),
            contentDescription = null,
            contentScale = ContentScale.Crop,
            modifier = Modifier.fillMaxSize().alpha(0.9f),
        )
    }
    Scaffold(
        containerColor = p.background,
        topBar = {
            Row(
                Modifier.fillMaxWidth().background(p.sidebar).statusBarsPadding().heightIn(min = 48.dp).padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp),
            ) {
                if (tab == 1 || tab == 4) {
                    Box(Modifier.size(48.dp).clip(CircleShape).clickable { tab = if (tab == 4) 3 else 0 }
                        .semantics { contentDescription = "Назад" }, contentAlignment = Alignment.Center) {
                        Lucide(R.drawable.ic_lucide_chevron_left, p.text)
                    }
                } else if (Mog.on) {
                    Image(painterResource(renatPhoto(ui)), null, Modifier.size(26.dp).clip(CircleShape), contentScale = ContentScale.Crop)
                } else Lucide(R.drawable.ic_logo, p.accent, 22.dp)
                val title = when (tab) {
                    1 -> "Профили WARP"
                    2 -> "Списки доменов"
                    3 -> "Настройки"
                    4 -> "Журнал"
                    else -> "WARP Unblock"
                }
                Text(title, Modifier.weight(1f, fill = false), fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = p.text)
                Row(Modifier.clip(RoundedCornerShape(8.dp)).background(p.surfaceHover).clickable { about = true }
                    .padding(horizontal = 7.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    Lucide(R.drawable.ic_lucide_info, p.muted, 14.dp)
                    Text("v${BuildConfig.VERSION_NAME}", fontSize = 12.sp, color = p.muted)
                }
            }
        },
        bottomBar = {
            Row(Modifier.fillMaxWidth().background(p.sidebar).navigationBarsPadding().padding(horizontal = 6.dp, vertical = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                tabs.forEach { (index, label, icon) ->
                    val selected = index == when (tab) { 1 -> 0; 4 -> 3; else -> tab }
                    val shape = RoundedCornerShape(13.dp)
                    Column(Modifier.weight(1f).clip(shape).background(if (selected) p.surfaceHover else Color.Transparent)
                        .border(1.dp, if (selected) p.border else Color.Transparent, shape)
                        .clickable { tab = index }.heightIn(min = 48.dp).padding(vertical = 4.dp),
                        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(2.dp, Alignment.CenterVertically)) {
                        Lucide(icon, if (selected) p.accent else p.muted, 18.dp)
                        Text(label, fontSize = 12.sp, color = if (selected) p.text else p.muted, textAlign = TextAlign.Center)
                    }
                }
            }
        },
        snackbarHost = {
            SnackbarHost(snackbar) { data ->
                Row(
                    Modifier
                        .padding(horizontal = 16.dp, vertical = 8.dp)
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(p.surface)
                        .border(1.dp, p.border, RoundedCornerShape(12.dp))
                        .padding(horizontal = 14.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Dot(color, 9.dp)
                    Text(data.visuals.message, fontSize = 14.sp, color = p.text)
                }
            }
        },
    ) { padding ->
        // Страница появляется с коротким сдвигом снизу, как в Windows-версии.
        AnimatedContent(
            targetState = tab,
            transitionSpec = {
                (fadeIn(tween(180)) + slideInVertically(tween(180)) { it / 40 }) togetherWith fadeOut(tween(90))
            },
            label = "page",
            modifier = Modifier.padding(padding).ambientLight(p),
        ) { page ->
            if (page == 2) { ListsPage(listsEditor); return@AnimatedContent }
            if (page == 4) {
                LogPage()
                return@AnimatedContent
            }
            Column(
                Modifier
                    .fillMaxSize()
                    .then(if (page == 3) Modifier else Modifier.verticalScroll(rememberScrollState()))
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                when (page) {
                    0 -> Home(ui, onToggle) { tab = 1 }
                    1 -> Profiles(ui, onPick) { tab = 0 }
                    3 -> SettingsPage(active, section, { section = it }, { tab = 4 })
                }
            }
        }
    }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Home(ui: UiState, onToggle: () -> Unit, onProfiles: () -> Unit) {
    val p = LocalPalette.current
    val latency by AppState.delay.collectAsState()
    val traffic by AppState.traffic.collectAsState()
    val since by AppState.since.collectAsState()
    val now by produceState(System.currentTimeMillis(), since) {
        while (since != null && !Motion.frozen) {
            delay(1000)
            value = System.currentTimeMillis()
        }
    }
    val context = LocalContext.current
    val catalog = remember { Strategies.load(context) }
    val index by AppState.strategyIndex.collectAsState()
    val endpoint by AppState.endpoint.collectAsState()
    val current = catalog.resolve(index, catalog.endpointIndex(endpoint))
    val connected = ui.phase == Phase.CONNECTED
    val healthy = connected && ui.title == "Обход работает"
    WarpCard(padding = 0.dp) {
        Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
            WavePower(ui, onToggle)
            val title = when {
                healthy -> "Подключено"
                ui.phase == Phase.IDLE && ui.title == "Готов к подключению" -> "Отключено"
                else -> ui.title
            }
            Text(title, Modifier.padding(horizontal = 10.dp), fontSize = 19.sp, fontWeight = FontWeight.SemiBold, color = p.text, textAlign = TextAlign.Center)
            Box(Modifier.fillMaxWidth().heightIn(min = 26.dp).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
                val batch = ui.batch
                if (batch != null) {
                    val (done, total, failed) = batch
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        Text(ui.detail, fontSize = 12.sp, color = p.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (done == 0) {
                            LinearProgressIndicator(color = p.accent, modifier = Modifier.padding(vertical = 6.dp))
                        } else {
                            Text("Проверено $done из $total · без ответа $failed", fontSize = 13.sp, color = p.muted)
                            LinearProgressIndicator(progress = { done.toFloat() / total.coerceAtLeast(1) }, color = p.accent, drawStopIndicator = {})
                        }
                    }
                } else if (healthy && since != null) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Lucide(R.drawable.ic_lucide_timer, p.muted, 15.dp)
                        Text(uptime(now - (since ?: now)), fontFamily = FontFamily.Monospace, fontSize = 13.sp, color = p.muted)
                    }
                } else {
                    Text(ui.detail.ifBlank { when { ui.phase == Phase.BUSY -> "Нажмите, чтобы отменить"; connected -> "Нажмите, чтобы отключиться"; else -> "Нажмите, чтобы подключиться" } },
                        fontSize = 13.sp, color = p.muted, textAlign = TextAlign.Center)
                }
            }
        }
        Row(Modifier.fillMaxWidth().background(p.text.copy(alpha = 0.045f)).clickable(onClick = onProfiles)
            .heightIn(min = 48.dp).padding(horizontal = 12.dp, vertical = 7.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(7.dp)) {
            Lucide(R.drawable.ic_lucide_layout_grid, p.muted, 17.dp)
            Column(Modifier.weight(1f)) {
                Text("Профиль WARP", fontSize = 12.sp, color = p.muted)
                Text(current.name, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            }
            if (healthy) {
                Lucide(R.drawable.ic_lucide_activity, p.ok, 16.dp)
                Text(latency?.let { "$it мс" } ?: "—", fontSize = 12.sp)
            }
            Lucide(R.drawable.ic_lucide_chevrons_up_down, p.muted, 17.dp)
        }
    }
    val warning by RegionalStatus.warning.collectAsState()
    if (connected) warning?.let { Text(it, color = p.warn, fontSize = 13.sp) }
    ServicesCard(ui)
    WarpCard {
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Text("Трафик VPN", fontSize = 13.sp, color = p.muted)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Lucide(R.drawable.ic_lucide_arrow_down, p.ok, 16.dp)
                Text(bytes(traffic.second), fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = p.text)
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Lucide(R.drawable.ic_lucide_arrow_up, p.accent, 16.dp)
                Text(bytes(traffic.first), fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = p.text)
            }
        }
    }
}

/** Проверка сервисов через WARP, как на главной Windows-версии. */
@Composable
private fun ServicesCard(ui: UiState) {
    val p = LocalPalette.current
    val services by AppState.services.collectAsState()
    val checking by AppState.servicesChecking.collectAsState()
    val connected = ui.phase == Phase.CONNECTED
    WarpCard {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text("Сервисы", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = p.text)
                Text(
                    when {
                        checking -> "Проверяю через WARP…"
                        connected -> "HTTPS через WARP"
                        else -> "Нужно подключение"
                    },
                    fontSize = 12.sp,
                    color = p.muted,
                )
            }
            FilledTonalButton(onClick = { ServiceCheck.start() }, enabled = connected && !checking,
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp)) { Text("Проверить") }
        }
        val names = ServiceCheck.targets.map { it.first }
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            val columns = if (maxWidth < 250.dp * androidx.compose.ui.platform.LocalDensity.current.fontScale) 1 else 2
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                names.chunked(columns).forEach { pair ->
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        pair.forEach { name ->
                            val result = services.firstOrNull { connected && it.name == name }
                            Row(
                                Modifier.weight(1f).clip(RoundedCornerShape(10.dp)).background(p.surfaceHover).padding(horizontal = 8.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(5.dp),
                            ) {
                                Lucide(when (name) {
                                    "Discord" -> R.drawable.service_discord
                                    "YouTube" -> R.drawable.service_youtube
                                    "Telegram" -> R.drawable.service_telegram
                                    else -> R.drawable.service_meta
                                }, p.text, 16.dp)
                                Dot(
                                    when {
                                        result == null -> p.border
                                        result.delay != null -> p.ok
                                        else -> p.error
                                    },
                                )
                                Column(Modifier.weight(1f)) {
                                    Text(name, fontSize = 13.sp, color = p.text)
                                    Text(result?.detail ?: if (checking) "…" else "Нет данных", fontSize = 12.sp, color = p.muted)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun AccountCard(locked: Boolean) {
    val context = LocalContext.current
    val p = LocalPalette.current
    var hasAccount by remember { mutableStateOf(WarpAccount.load(context.filesDir) != null) }
    val scanner = rememberLauncherForActivityResult(ScanContract()) { result ->
        result.contents?.let { text ->
            runCatching { WarpAccount.parseWgcf(text).save(context.filesDir) }
                .onSuccess { hasAccount = true; AppState.log("warp", "Profile imported from QR"); AppState.set(UiState(Phase.IDLE, "Профиль импортирован")) }
                .onFailure { AppState.log("warp", "QR import failed"); AppState.set(UiState(Phase.ERROR, "QR не содержит профиль WARP", it.message ?: "")) }
        }
    }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) {
            runCatching {
                val text = context.contentResolver.openInputStream(uri)!!.bufferedReader().use { it.readText() }
                WarpAccount.parseWgcf(text).save(context.filesDir)
            }.onSuccess {
                hasAccount = true
                AppState.log("warp", "Profile imported from file")
                AppState.set(UiState(Phase.IDLE, "Профиль импортирован", "Можно подключаться"))
            }.onFailure {
                AppState.log("warp", "File import failed (${it.javaClass.simpleName})")
                AppState.set(UiState(Phase.ERROR, "Импорт не удался", it.message ?: ""))
            }
        }
    }
    WarpCard {
        Text("Аккаунт WARP", fontSize = 13.sp, color = p.muted)
        Text(
            if (hasAccount) "Готов к подключению" else "Создастся при подключении",
            fontSize = 14.sp,
            fontWeight = FontWeight.SemiBold,
            color = p.text,
        )
        Text(
            "При ошибке импортируйте wgcf-profile.conf или QR-код из Windows.",
            fontSize = 13.sp,
            color = p.muted,
        )
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            FilledTonalButton(onClick = { picker.launch(arrayOf("*/*")) }, enabled = !locked) { Text("Файл") }
            FilledTonalButton(
                onClick = { scanner.launch(ScanOptions().setDesiredBarcodeFormats(ScanOptions.QR_CODE).setPrompt("Профиль WARP с компьютера").setBeepEnabled(false)) },
                enabled = !locked,
            ) { Text("QR") }
            if (hasAccount) {
                TextButton(onClick = { WarpAccount.delete(context.filesDir); hasAccount = false }, enabled = !locked) { Text("Сбросить") }
            }
        }
    }
}

@Composable
private fun Profiles(ui: UiState, onPick: (Selector.Mode, Int, Int) -> Unit, close: () -> Unit) {
    val context = LocalContext.current
    val p = LocalPalette.current
    val catalog = remember { Strategies.load(context) }
    val index by AppState.strategyIndex.collectAsState()
    val address by AppState.endpoint.collectAsState()
    val results by AppState.results.collectAsState()
    var choice by rememberSaveable(index) { mutableIntStateOf(index) }
    var endpoint by rememberSaveable(address) { mutableStateOf(catalog.endpoints[catalog.endpointIndex(address)]) }
    var expanded by remember { mutableStateOf(false) }
    var query by rememberSaveable { mutableStateOf("") }
    val locked = ui.phase == Phase.BUSY || ui.phase == Phase.CONNECTED
    WarpCard {
        Text("Адрес WARP", fontSize = 13.sp, color = p.muted)
        Box {
            Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(p.surfaceHover)
                .clickable(enabled = !locked) { expanded = true }.heightIn(min = 48.dp).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(endpoint, Modifier.weight(1f), fontFamily = FontFamily.Monospace, fontSize = 13.sp)
                Lucide(R.drawable.ic_lucide_chevrons_up_down, p.muted, 18.dp)
            }
            DropdownMenu(expanded, { expanded = false }) {
                catalog.endpoints.forEach { item ->
                    DropdownMenuItem(text = { Text(item) }, onClick = { endpoint = item; expanded = false })
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilledTonalButton(onClick = { onPick(Selector.Mode.FIRST, choice, catalog.endpointIndex(endpoint)); close() }, enabled = !locked, modifier = Modifier.weight(1f), contentPadding = PaddingValues(8.dp)) { Text("Автоподбор") }
            FilledTonalButton(onClick = { onPick(Selector.Mode.BEST, choice, catalog.endpointIndex(endpoint)); close() }, enabled = !locked, modifier = Modifier.weight(1f), contentPadding = PaddingValues(8.dp)) { Text("Найти лучший") }
        }
        Text(if (locked) "Для изменения профиля отключите VPN." else "Автоподбор проверяет адреса без VPN и сразу сохраняет результат.", fontSize = 13.sp, color = p.muted)
        OutlinedTextField(query, { query = it }, Modifier.fillMaxWidth(), singleLine = true,
            leadingIcon = { Lucide(R.drawable.ic_lucide_search, p.muted, 18.dp) }, placeholder = { Text("Поиск по профилям") })
        val listHeight = if (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp < 700) 192.dp else 300.dp
        Column(Modifier.heightIn(max = listHeight).verticalScroll(rememberScrollState())) {
            catalog.profiles.forEachIndexed { i, strategy ->
                if (!strategy.name.contains(query.trim(), true)) return@forEachIndexed
                val selected = choice == i
                Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp))
                    .background(if (selected) p.accent.copy(alpha = 0.12f) else Color.Transparent)
                    .clickable(enabled = !locked) { choice = i }.heightIn(min = 48.dp).padding(horizontal = 10.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Dot(if (selected) p.accent else p.border)
                    Text(strategy.name, Modifier.weight(1f), fontSize = 13.sp)
                    results[i]?.let { Text(if (it > 0) "$it мс" else "Нет ответа", fontSize = 12.sp, color = if (it > 0) p.ok else p.error) }
                }
            }
            if (catalog.profiles.none { it.name.contains(query.trim(), true) }) Text("Нет совпадений", color = p.muted)
        }
        if (ui.selecting || ui.title == "Проверка завершена") {
            Text(ui.detail, fontSize = 13.sp, color = p.muted)
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            if (ui.selecting) {
                TextButton(onClick = { Selector.cancel() }) { Text("Остановить") }
            } else {
                TextButton(onClick = {
                    onPick(Selector.Mode.TEST, choice, catalog.endpointIndex(endpoint))
                }, enabled = !locked) { Text("Тест профиля") }
            }
            androidx.compose.material3.Button(onClick = { AppState.selectPair(choice, endpoint); close() }, enabled = !locked) { Text("Применить") }
        }
    }
}

private fun uptime(millis: Long): String {
    val total = (millis / 1000).coerceAtLeast(0)
    return "%02d:%02d:%02d".format(total / 3600, total % 3600 / 60, total % 60)
}

private fun bytes(value: Long): String = when {
    value >= 1L shl 30 -> "%.2f ГБ".format(value / (1L shl 30).toDouble())
    value >= 1L shl 20 -> "%.1f МБ".format(value / (1L shl 20).toDouble())
    value >= 1L shl 10 -> "%.0f КБ".format(value / 1024.0)
    else -> "$value Б"
}
