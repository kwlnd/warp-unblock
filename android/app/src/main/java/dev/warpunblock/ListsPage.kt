package dev.warpunblock

import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.IconButton
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.*
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.*
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal fun domainMatches(text: String, query: String): List<Int> = buildList {
    if (query.isEmpty()) return@buildList
    var start = 0
    while (true) {
        val next = text.indexOf(query, start, ignoreCase = true)
        if (next < 0) break
        add(next)
        start = next + query.length
    }
}

internal fun sortDomains(text: String): String {
    val lines = text.lines().toMutableList()
    var start = 0
    for (i in 0..lines.size) {
        if (i == lines.size || lines[i].isBlank() || lines[i].trimStart().startsWith('#')) {
            lines.subList(start, i).sortBy { it.trim().lowercase() }
            start = i + 1
        }
    }
    return lines.joinToString("\n")
}

internal class ListsEditor {
    var original by mutableStateOf(emptyList<String>())
        private set
    val drafts = mutableStateListOf<TextFieldValue>()
    var tab by mutableIntStateOf(0)
    var error by mutableStateOf<String?>(null)
    var saving by mutableStateOf(false)
    val changed get() = drafts.indices.any { drafts[it].text != original[it] }

    fun reset(values: List<String> = original) {
        original = values
        drafts.clear()
        drafts.addAll(values.map { TextFieldValue(it) })
        error = null
    }
}

@Composable
internal fun ListsPage(editor: ListsEditor = remember { ListsEditor() }) {
    val context = LocalContext.current
    val p = LocalPalette.current
    val clipboard = LocalClipboardManager.current
    val scope = rememberCoroutineScope()
    val ui by AppState.ui.collectAsState()
    val locked = ui.phase == Phase.CONNECTED || ui.phase == Phase.BUSY
    val editable = !locked && !editor.saving
    if (editor.drafts.isEmpty()) {
        LaunchedEffect(editor) {
            try {
                // Screenshot capture waits for Compose but cannot observe work on the IO dispatcher.
                val dispatcher = if (Motion.frozen) Dispatchers.Main.immediate else Dispatchers.IO
                editor.reset(withContext(dispatcher) { DomainLists.names.map { DomainLists.read(context, it) } })
            } catch (error: java.io.IOException) {
                editor.error = error.message ?: "Не удалось загрузить списки"
            }
        }
        Text(editor.error ?: "Загрузка…", Modifier.padding(16.dp), color = p.muted)
        return
    }

    val index = editor.tab
    val value = editor.drafts[index]
    var query by remember(index) { mutableStateOf("") }
    var cursor by remember(index, query, value.text) { mutableIntStateOf(0) }
    val matches = remember(value.text, query) { domainMatches(value.text, query) }
    fun step(direction: Int) {
        if (matches.isNotEmpty()) cursor = (cursor + direction + matches.size) % matches.size
    }
    fun edit(next: TextFieldValue) {
        if (next.text != value.text) editor.error = null
        editor.drafts[index] = next
    }
    fun toast(message: String) = Toast.makeText(context, message, Toast.LENGTH_SHORT).show()

    BoxWithConstraints(Modifier.fillMaxSize().imePadding().padding(horizontal = 12.dp, vertical = 6.dp)) {
        val compact = maxHeight < 410.dp
        val showCounts = maxWidth >= 350.dp
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).height(maxHeight.coerceAtLeast(290.dp)),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Row(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(p.sidebar)
                    .border(1.dp, p.border, RoundedCornerShape(12.dp)).horizontalScroll(rememberScrollState()).padding(2.dp),
            ) {
                listOf("Блокировки", "Напрямую", "Регион").forEachIndexed { i, title ->
                    val text = editor.drafts[i].text
                    val count = remember(text) { text.lineSequence().count { it.substringBefore('#').isNotBlank() } }
                    val selected = index == i
                    Row(
                        Modifier.clip(RoundedCornerShape(9.dp))
                            .then(if (selected) Modifier.background(p.surfaceHover) else Modifier)
                            .selectable(selected, role = Role.Tab) { editor.tab = i }
                            .heightIn(min = 44.dp).padding(horizontal = 7.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp),
                    ) {
                        Text(title, color = if (selected) p.text else p.muted, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                        if (showCounts || selected) Text("$count", color = if (selected) p.accent else p.muted, fontSize = 12.sp)
                    }
                }
            }
            WarpCard(Modifier.weight(1f), padding = 0.dp) {
                Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    Lucide(R.drawable.ic_lucide_search, p.muted, 17.dp)
                    BasicTextField(
                        query, { query = it }, singleLine = true,
                        modifier = Modifier.weight(1f).semantics { contentDescription = "Найти домен" }.padding(8.dp),
                        textStyle = TextStyle(color = p.text, fontSize = 14.sp), cursorBrush = SolidColor(p.accent),
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                        keyboardActions = KeyboardActions(onSearch = { step(1) }),
                        decorationBox = { input ->
                            Box {
                                if (query.isEmpty()) Text("Найти домен", color = p.muted, fontSize = 14.sp, maxLines = 1)
                                input()
                            }
                        },
                    )
                    if (query.isNotEmpty()) {
                        Text(if (matches.isEmpty()) "Не найдено" else "${cursor + 1}/${matches.size}", color = p.muted, fontSize = 12.sp)
                        if (matches.isNotEmpty()) {
                            ListAction("Назад", R.drawable.ic_lucide_arrow_up) { step(-1) }
                            ListAction("Далее", R.drawable.ic_lucide_arrow_down) { step(1) }
                        }
                        ListAction("Сбросить поиск", R.drawable.ic_lucide_x) { query = "" }
                    } else {
                        ListAction("Сортировать", R.drawable.ic_lucide_arrow_up_down, editable) {
                            edit(TextFieldValue(sortDomains(value.text)))
                        }
                        ListAction("Скопировать список", R.drawable.ic_lucide_copy) {
                            clipboard.setText(AnnotatedString(value.text))
                            toast("Список скопирован")
                        }
                        ListAction("Вставить список", R.drawable.ic_lucide_clipboard, editable) {
                            val paste = clipboard.getText()?.text.orEmpty().trim()
                            if (paste.isEmpty()) toast("В буфере обмена нет текста")
                            else {
                                val joined = listOf(value.text.trimEnd(), paste).filter { it.isNotEmpty() }.joinToString("\n")
                                edit(TextFieldValue(joined, TextRange(joined.length)))
                            }
                        }
                    }
                }
                key(index) {
                    DomainField(value, ::edit, !editable, matches.getOrNull(cursor), query.length, Modifier.weight(1f))
                }
                val route = when (index) {
                    0 -> "Обход блокировок через WARP."
                    1 -> "Прямое соединение без WARP и регионального сервера."
                    else -> "Через сервер по ключу VLESS или подписке. Без них — через WARP."
                }
                val hint = when {
                    locked -> "Для правок отключите VPN."
                    compact -> ""
                    else -> "Один домен на строку. +.example.com включает поддомены."
                }
                Text(listOf(route, hint).filter { it.isNotEmpty() }.joinToString(" "),
                    Modifier.padding(start = 10.dp, end = 10.dp, bottom = 8.dp),
                    color = if (locked) p.warn else p.muted, fontSize = 12.sp)
            }
            if (editor.error != null) Text(editor.error.orEmpty(), color = p.error, fontSize = 13.sp)
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                val changed = editor.changed
                val enabled = changed && editable
                Text(when {
                    editor.saving -> "Сохранение…"
                    changed -> "Есть изменения"
                    else -> "Всё сохранено"
                }, Modifier.weight(1f), color = p.muted, fontSize = 12.sp)
                TextButton(onClick = { editor.reset() }, enabled = enabled) { Text("Отменить", fontSize = 13.sp) }
                Button(onClick = {
                    val texts = editor.drafts.map { it.text }
                    scope.launch {
                        // Keep the shared editor consistent if navigation removes the page during a write.
                        withContext(NonCancellable) {
                            editor.saving = true
                            try {
                                editor.reset(withContext(Dispatchers.IO) {
                                    DomainLists.save(context, texts[0], texts[1], texts[2])
                                })
                            } catch (error: Exception) {
                                editor.error = error.message ?: "Не удалось сохранить списки"
                            } finally {
                                editor.saving = false
                            }
                        }
                    }
                }, enabled = enabled, contentPadding = PaddingValues(horizontal = 12.dp)) { Text("Сохранить", fontSize = 13.sp) }
            }
        }
    }
}

@Composable
private fun ListAction(label: String, icon: Int, enabled: Boolean = true, onClick: () -> Unit) {
    val p = LocalPalette.current
    IconButton(onClick, Modifier.size(42.dp).semantics { contentDescription = label }, enabled = enabled) {
        Lucide(icon, if (enabled) p.text else p.muted.copy(alpha = 0.5f), 18.dp)
    }
}

@Composable
private fun DomainField(
    value: TextFieldValue, edit: (TextFieldValue) -> Unit, readOnly: Boolean, match: Int?, length: Int, modifier: Modifier,
) {
    val p = LocalPalette.current
    val scroll = rememberScrollState()
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    val starts = remember(value.text) {
        buildList {
            add(0)
            value.text.forEachIndexed { i, c -> if (c == '\n') add(i + 1) }
        }
    }
    val paint = remember(p.muted) {
        android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG).apply {
            color = p.muted.toArgb()
            textAlign = android.graphics.Paint.Align.RIGHT
        }
    }
    LaunchedEffect(layout, match, length, value.selection) {
        val result = layout ?: return@LaunchedEffect
        if (result.layoutInput.text.text != value.text) return@LaunchedEffect
        val rect = result.getCursorRect(match ?: value.selection.end)
        val top = scroll.value
        val height = scroll.viewportSize
        if (rect.top < top || rect.bottom > top + height) {
            scroll.scrollTo((rect.top.toInt() - height / 3).coerceAtLeast(0))
        }
    }
    BasicTextField(
        value, edit, readOnly = readOnly, onTextLayout = { layout = it },
        textStyle = TextStyle(fontFamily = FontFamily.Monospace, fontSize = 13.sp, lineHeight = 20.sp, color = p.text),
        cursorBrush = SolidColor(p.accent),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false),
        visualTransformation = VisualTransformation { source ->
            val highlighted = if (match == null || match + length > source.length) source else buildAnnotatedString {
                append(source)
                addStyle(SpanStyle(background = p.accent.copy(alpha = 0.35f)), match, match + length)
            }
            TransformedText(highlighted, OffsetMapping.Identity)
        },
        modifier = modifier.fillMaxWidth().background(p.background).semantics { contentDescription = "Домены" }
            .verticalScroll(scroll).padding(vertical = 8.dp).drawBehind {
                val result = layout ?: return@drawBehind
                if (result.layoutInput.text.text != value.text) return@drawBehind
                paint.textSize = 11.sp.toPx()
                val first = result.getLineForVerticalPosition(scroll.value.toFloat())
                val last = result.getLineForVerticalPosition((scroll.value + scroll.viewportSize).toFloat())
                for (line in first..last) {
                    val number = starts.binarySearch(result.getLineStart(line))
                    if (number >= 0) drawContext.canvas.nativeCanvas.drawText(
                        (number + 1).toString(), 30.dp.toPx(), result.getLineBaseline(line), paint,
                    )
                }
            }.padding(start = 39.dp, end = 8.dp),
    )
}
