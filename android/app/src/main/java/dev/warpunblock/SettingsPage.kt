package dev.warpunblock

import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

@Composable
internal fun ColumnScope.SettingsPage(locked: Boolean, section: Int, onSection: (Int) -> Unit, onJournal: () -> Unit) {
    val context = LocalContext.current
    val prefs = remember { Preferences(context) }
    var boot by remember { mutableStateOf(prefs.boot) }
    var auto by remember { mutableStateOf(prefs.autoConnect) }
    var mode by remember { mutableStateOf(prefs.appMode) }
    var selected by remember { mutableStateOf(prefs.apps) }
    var checkUpdates by remember { mutableStateOf(prefs.checkUpdates) }
    var autoSwitch by remember { mutableStateOf(prefs.autoSwitch) }
    val checking by UpdateState.checking.collectAsState()
    val available by UpdateState.available.collectAsState()
    val updateMessage by UpdateState.message.collectAsState()
    var showApps by remember { mutableStateOf(false) }
    var search by remember { mutableStateOf("") }
    val apps by produceState<List<Pair<String, String>>>(emptyList(), showApps) {
        if (!showApps) return@produceState
        value = withContext(Dispatchers.IO) {
            val intent = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
            @Suppress("DEPRECATION")
            context.packageManager.queryIntentActivities(intent, 0).map {
                it.activityInfo.packageName to it.loadLabel(context.packageManager).toString()
            }.filter { it.first != context.packageName }.distinctBy { it.first }.sortedBy { it.second.lowercase() }
        }
    }
    val p = LocalPalette.current
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text("Настройки", Modifier.weight(1f), fontSize = 21.sp, fontWeight = FontWeight.SemiBold)
    }
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(5.dp)) {
        listOf("Общие", "Регионы", "Данные").forEachIndexed { index, label ->
            val selected = index == section
            Surface(onClick = { onSection(index) }, modifier = Modifier.weight(1f),
                shape = androidx.compose.foundation.shape.RoundedCornerShape(11.dp),
                color = if (selected) p.surfaceHover else p.surface,
                border = androidx.compose.foundation.BorderStroke(1.dp, if (selected) p.accent else p.border)) {
                Box(Modifier.heightIn(min = 44.dp), contentAlignment = Alignment.Center) {
                    Text(label, fontSize = 14.sp, color = if (selected) p.text else p.muted)
                }
            }
        }
    }
    key(section) {
        Column(Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (section == 1) RegionalSettings()
            if (section == 0) {
                WarpCard {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("Оформление", fontSize = 16.sp, fontWeight = FontWeight.Bold)
                        val appearance = LocalAppearance.current
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            Appearance.entries.forEach { option ->
                                val selected = appearance.value == option
                                Surface(onClick = { appearance.value = option }, modifier = Modifier.weight(1f),
                                    color = if (selected) p.accent.copy(alpha = 0.14f) else p.surfaceHover,
                                    shape = androidx.compose.foundation.shape.RoundedCornerShape(10.dp)) {
                                    Box(Modifier.heightIn(min = 45.dp), contentAlignment = Alignment.Center) {
                                        Text(option.title, fontSize = 13.sp, color = if (selected) p.text else p.muted)
                                    }
                                }
                            }
                        }
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                            Text("РЕНАТ", Modifier.weight(1f))
                            Switch(Mog.on, { Mog.on = it; prefs.renat = it })
                        }

                    }
                }
                WarpCard {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("Подключение", fontSize = 16.sp, fontWeight = FontWeight.Bold)
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                            Text("При открытии приложения", Modifier.weight(1f))
                            Switch(auto, { auto = it; prefs.autoConnect = it }, enabled = !locked)
                        }
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                            Text("После загрузки телефона", Modifier.weight(1f))
                            Switch(boot, { boot = it; prefs.boot = it }, enabled = !locked)
                        }
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                            Text("Автоматически переключать профиль при сбое WARP", Modifier.weight(1f))
                            Switch(autoSwitch, { autoSwitch = it; prefs.autoSwitch = it })
                        }

                        TextButton(onClick = { context.startActivity(Intent(Settings.ACTION_VPN_SETTINGS)) }) { Text("Системные настройки VPN") }
                        Text("Если включить «Блокировать соединения без VPN», исключённые приложения могут потерять сеть.", fontSize = 13.sp, color = p.muted)
                    }
                }
                // Статус перечитывается при возврате из системных настроек.
                var unrestricted by remember { mutableStateOf(Background.unrestricted(context)) }
                val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current
                DisposableEffect(lifecycle) {
                    val observer = androidx.lifecycle.LifecycleEventObserver { _, event ->
                        if (event == androidx.lifecycle.Lifecycle.Event.ON_RESUME) unrestricted = Background.unrestricted(context)
                    }
                    lifecycle.lifecycle.addObserver(observer)
                    onDispose { lifecycle.lifecycle.removeObserver(observer) }
                }
                WarpCard {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("Работа в фоне", fontSize = 16.sp, fontWeight = FontWeight.Bold)
                        Text(
                            if (unrestricted) "Экономия батареи VPN не ограничивает."
                            else "Экономия батареи может закрыть VPN, когда экран погаснет.",
                        )
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            if (!unrestricted) {
                                FilledTonalButton(onClick = { Background.requestUnrestricted(context) }) { Text("Снять ограничение") }
                            }
                            if (Background.xiaomi) {
                                FilledTonalButton(onClick = { Background.openAutostart(context) }) { Text("Автозапуск") }
                            }
                        }
                        if (Background.xiaomi) {
                            Text("На Xiaomi включите автозапуск, а в настройках приложения → «Контроль активности» выберите «Нет ограничений». В недавних приложениях карточку можно закрепить замком.", style = MaterialTheme.typography.bodySmall)
                        }
                    }
                }
                WarpCard {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("Приложения в VPN", fontSize = 16.sp, fontWeight = FontWeight.Bold)
                        listOf("all" to "Все приложения", "allow" to "Только выбранные", "exclude" to "Кроме выбранных").forEach { (key, label) ->
                            TextButton(onClick = { mode = key; prefs.appMode = key }, enabled = !locked) { Text((if (mode == key) "● " else "○ ") + label) }
                        }
                        Text("Доменные правила действуют внутри VPN. Сам WARP Unblock всегда исключён для защиты от петли. Изменения применятся после подключения.")
                        TextButton(onClick = { showApps = !showApps }, enabled = !locked && mode != "all") { Text("Выбрано ${selected.size} · изменить") }
                        if (showApps && mode != "all") {
                            OutlinedTextField(search, { search = it }, label = { Text("Поиск приложения") }, modifier = Modifier.fillMaxWidth())
                            LazyColumn(Modifier.fillMaxWidth().heightIn(min = 80.dp, max = 320.dp)) {
                            items(apps.filter { search.isBlank() || it.first.contains(search, true) || it.second.contains(search, true) }, key = { it.first }) { (pkg, label) ->
                                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                                    Column(Modifier.weight(1f)) { Text(label); Text(pkg, style = MaterialTheme.typography.bodySmall) }
                                    Checkbox(pkg in selected, { checked -> selected = if (checked) selected + pkg else selected - pkg; prefs.apps = selected }, enabled = !locked)
                                }
                            }
                            }
                        }
                    }
                }
            }
            if (section == 2) {
                    AccountCard(locked)
                WarpCard {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("Версия ${BuildConfig.VERSION_NAME}", fontSize = 16.sp, fontWeight = FontWeight.Bold)
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                            Text("Проверять обновления при запуске", Modifier.weight(1f))
                            Switch(checkUpdates, { checkUpdates = it; prefs.checkUpdates = it })
                        }
                        Text("Если вышла новая версия, появится окно: скачать APK, проверить SHA-256 и открыть установщик.")
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            FilledTonalButton(onClick = { UpdateState.check(context, manual = true) }, enabled = !checking) {
                                Text(if (checking) "Проверяю…" else "Проверить обновления")
                            }
                            available?.let { release ->
                                Button(onClick = { UpdateState.dialog.value = UpdateState.Dialog.Available(release) }) { Text("Установить ${release.version}") }
                            }
                        }
                        if (updateMessage.isNotEmpty()) Text(updateMessage, style = MaterialTheme.typography.bodySmall)
                        TextButton(onClick = { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://github.com/kwlnd/warp-unblock/releases"))) }) { Text("Открыть релизы") }
                    }
                }
            }
        }
    }
    WarpCard(onClick = onJournal, padding = 15.dp) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Lucide(R.drawable.ic_lucide_scroll_text, p.accent)
            Text("Журнал событий", Modifier.weight(1f), fontWeight = FontWeight.Medium)
            Lucide(R.drawable.ic_lucide_chevron_right, p.muted, 18.dp)
        }
    }
}
