package dev.warpunblock

import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private class SourceDraft(source: RegionalSource? = null) {
    var name by mutableStateOf(source?.name.orEmpty())
    var link by mutableStateOf(source?.link.orEmpty())
}

@Composable
internal fun RegionalSettings() {
    val context = LocalContext.current
    val prefs = remember { Preferences(context) }
    val p = LocalPalette.current
    val ui by AppState.ui.collectAsState()
    val warning by RegionalStatus.warning.collectAsState()
    val locked = ui.phase == Phase.BUSY || ui.phase == Phase.CONNECTED
    var sources by remember { mutableStateOf(prefs.regionalSources) }
    var editing by remember { mutableStateOf<Int?>(null) }
    var adding by remember { mutableStateOf<SourceDraft?>(null) }
    fun save(items: List<RegionalSource>) {
        prefs.regionalSources = items
        sources = items
        editing = null
    }
    WarpCard {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp)) {
            Lucide(R.drawable.ic_lucide_globe, p.accent, 20.dp)
            Text("Региональные ограничения", fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
        }
        Text("Для списка «Регион» добавьте ключ VLESS или подписку. Без них сайты откроются через WARP.",
            color = p.muted, fontSize = 13.sp)
        warning?.let { Text(it, color = p.warn, fontSize = 13.sp) }
        if (locked) Text("Для изменения источников отключите VPN.", color = p.muted, fontSize = 13.sp)
        sources.forEachIndexed { index, source ->
            val expanded = editing == index && !locked
            HorizontalDivider(color = p.border)
            Row(Modifier.fillMaxWidth().clickable(enabled = !locked) {
                editing = if (expanded) null else index
            }.heightIn(min = 48.dp).padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Lucide(R.drawable.ic_lucide_server, p.muted, 19.dp)
                Spacer(Modifier.width(10.dp))
                Column(Modifier.weight(1f)) {
                    Text(source.name, fontWeight = FontWeight.SemiBold)
                    val kind = if (source.link.startsWith("vless://")) "VLESS" else "Подписка"
                    Text(if (index == 0) "$kind · Основной" else kind, fontSize = 12.sp, color = p.muted)
                }
                if (!locked) Lucide(if (expanded) R.drawable.ic_lucide_x else R.drawable.ic_lucide_pencil, p.accent, 18.dp,
                    Modifier.semantics { contentDescription = if (expanded) "Свернуть" else "Изменить или проверить" })
            }
            if (expanded) {
                key(index, source) {
                    SourceForm(source, sources, onSave = { updated ->
                        save(sources.toMutableList().apply { set(index, updated) })
                    }, onCancel = { editing = null })
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                        if (index > 0) TextButton(onClick = {
                            save(sources.toMutableList().apply { add(0, removeAt(index)) })
                        }) { Text("Сделать основным") }
                        IconButton(onClick = { save(sources.filterIndexed { i, _ -> i != index }) },
                            modifier = Modifier.semantics { contentDescription = "Удалить источник" }) {
                            Lucide(R.drawable.ic_lucide_trash, p.error, 19.dp)
                        }
                    }
                }
            }
        }
        if (!locked && sources.size < Regional.MAX_SOURCES) {
            val draft = adding
            if (editing == null && draft != null) {
                SourceForm(null, sources, onSave = {
                    save(sources + it)
                    adding = null
                }, onCancel = { adding = null }, draft = draft)
            } else if (editing == null) {
                OutlinedButton(onClick = { adding = SourceDraft() }, modifier = Modifier.fillMaxWidth()) {
                    Text("Добавить источник")
                }
            }
        }
    }
}

@Composable
internal fun FirstConnectionDialog(onDismiss: () -> Unit, onContinue: () -> Unit) {
    val context = LocalContext.current
    val prefs = remember { Preferences(context) }
    val sources = remember { prefs.regionalSources }
    val firstPick = remember { AppState.needsFirstPick(context) }
    fun proceed() {
        prefs.askedRegional = true
        onContinue()
    }
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Box(Modifier.fillMaxSize().imePadding(), contentAlignment = Alignment.Center) {
            Spacer(Modifier.matchParentSize().pointerInput(onDismiss) { detectTapGestures { onDismiss() } })
            WarpCard(Modifier.padding(14.dp).widthIn(max = 440.dp).verticalScroll(rememberScrollState())) {
                Text("Перед первым подключением", fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                Text("Для обхода блокировок достаточно WARP. Для смены региона добавьте ключ VLESS или подписку сейчас или позже в настройках.",
                    color = LocalPalette.current.muted, fontSize = 13.sp)
                if (firstPick) Text(
                    "После нажатия «Продолжить» приложение сравнит профили WARP, выберет лучший и подключится. Подбор можно остановить кнопкой питания.",
                    fontSize = 13.sp, color = LocalPalette.current.text,
                )
                SourceForm(null, sources, onSave = {
                    prefs.regionalSources = sources + it
                    proceed()
                }, onCancel = { proceed() }, onboarding = true)
            }
        }
    }
}

@Composable
private fun SourceForm(
    initial: RegionalSource?,
    sources: List<RegionalSource>,
    onSave: (RegionalSource) -> Unit,
    onCancel: () -> Unit,
    onboarding: Boolean = false,
    draft: SourceDraft = remember(initial) { SourceDraft(initial) },
) {
    val p = LocalPalette.current
    val clipboard = LocalClipboardManager.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val name = draft.name
    val link = draft.link
    var error by remember { mutableStateOf<String?>(null) }
    var latency by remember { mutableStateOf<Int?>(null) }
    var checking by remember { mutableStateOf(false) }
    val suggestion = remember(link) { Regional.suggestedName(link) }
    fun change(value: String) {
        draft.link = value.trim().take(16385)
        error = null
        latency = null
    }
    fun sourceToSave(): RegionalSource? {
        error = when {
            !Regional.valid(link) -> "Проверьте ключ vless:// или ссылку на подписку http(s)://."
            sources.any { it != initial && it.link == link } -> "Этот источник уже добавлен."
            initial == null && sources.size >= Regional.MAX_SOURCES -> "Можно добавить до 32 источников."
            else -> null
        }
        if (error != null) return null
        return RegionalSource(name.trim().ifEmpty { suggestion.ifEmpty { "Сервер ${sources.size + 1}" } }, link)
    }
    OutlinedTextField(name, { if (it.length <= 200) draft.name = it }, Modifier.fillMaxWidth(),
        leadingIcon = { Lucide(R.drawable.ic_lucide_tag, p.muted, 18.dp) },
        label = { Text("Название") }, placeholder = { Text(suggestion.ifEmpty { "Необязательно" }, maxLines = 1) },
        singleLine = true)
    OutlinedTextField(link, ::change, Modifier.fillMaxWidth(), enabled = !checking,
        label = { Text("Ключ или подписка", maxLines = 1) }, singleLine = true,
        leadingIcon = { Lucide(R.drawable.ic_lucide_key_round, p.muted, 18.dp) },
        trailingIcon = {
            IconButton(onClick = {
                val value = clipboard.getText()?.text?.trim()
                when {
                    value.isNullOrBlank() -> error = "Буфер обмена пуст."
                    value.lines().size > 1 -> error = "Вставьте один ключ или одну подписку."
                    else -> change(value)
                }
            }, enabled = !checking, modifier = Modifier.semantics { contentDescription = "Вставить из буфера обмена" }) {
                Lucide(R.drawable.ic_lucide_clipboard, p.accent, 19.dp)
            }
        },
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
        visualTransformation = PasswordVisualTransformation(), isError = error != null)
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically) {
        latency?.let { Text("$it мс", fontSize = 13.sp, color = p.ok) }
        TextButton(onClick = {
            val source = sourceToSave() ?: return@TextButton
            checking = true
            latency = null
            scope.launch {
                latency = withContext(Dispatchers.IO) {
                    runCatching { Core(context).checkRegional(Regional.resolve(listOf(source))) }.getOrNull()
                }
                if (latency == null) error = "Сервер не ответил. Проверьте ключ и подключение."
                checking = false
            }
        }, enabled = !checking && link.isNotBlank()) { Text(if (checking) "Проверяю…" else "Проверить") }
    }
    error?.let { Text(it, fontSize = 13.sp, color = p.warn) }
    Button(onClick = {
        if (onboarding && link.isBlank()) onCancel() else sourceToSave()?.let(onSave)
    }, enabled = !checking && (onboarding || link.isNotBlank()), modifier = Modifier.fillMaxWidth()) {
        Text(if (onboarding) "Продолжить" else "Сохранить")
    }
    if (!onboarding || link.isNotBlank()) {
        TextButton(onClick = onCancel, modifier = Modifier.fillMaxWidth()) {
            Text(if (onboarding) "Продолжить без ключа" else "Отмена")
        }
    }
}
