package dev.warpunblock

import android.content.Intent
import android.os.Build
import android.widget.Toast
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.IconButton
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

private const val PREVIEW_LINES = 25

internal fun logView(lines: List<String>, expanded: Boolean): String =
    (if (expanded) lines else lines.takeLast(PREVIEW_LINES)).asReversed().joinToString("\n")

@Composable
internal fun LogPage() {
    val context = LocalContext.current
    val palette = LocalPalette.current
    val events by AppState.logs.collectAsState()
    val core = remember(context) { Core(context) }
    var expanded by remember { mutableStateOf(false) }
    var pages by remember { mutableStateOf(emptyList<Long>()) }
    val snapshot by produceState(LogChunk(), core, pages, expanded) {
        do {
            value = withContext(Dispatchers.IO) { core.logChunk(pages.lastOrNull()) }
            // Keep historical pages stable during selection and copying.
            if (expanded || Motion.frozen) break
            delay(2_000)
        } while (true)
    }
    var eventSnapshot by remember { mutableStateOf<List<String>?>(null) }
    BoxWithConstraints(Modifier.fillMaxSize().padding(horizontal = 16.dp, vertical = 8.dp)) {
        val wide = maxWidth > 500.dp && maxHeight < 460.dp
        Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text("Журнал", fontSize = 20.sp, fontWeight = FontWeight.SemiBold, color = palette.text)
                    Text("Записи могут содержать домены и IP.", fontSize = 13.sp, color = palette.muted)
                }
                IconButton(
                    modifier = Modifier.semantics { contentDescription = "Поделиться журналом" },
                    onClick = {
                        val output = "WARP Unblock Android ${BuildConfig.VERSION_NAME}\n" +
                            events.joinToString("\n") + "\n\n" + snapshot.lines.takeLast(120).joinToString("\n")
                        val send = Intent(Intent.ACTION_SEND).apply {
                            type = "text/plain"
                            putExtra(Intent.EXTRA_SUBJECT, "Журнал WARP Unblock")
                            putExtra(Intent.EXTRA_TEXT, output)
                        }
                        context.startActivity(Intent.createChooser(send, "Поделиться журналом"))
                    },
                ) { Lucide(R.drawable.ic_lucide_share_2, palette.text, 20.dp) }
            }
            val panels: @Composable (Modifier) -> Unit = { modifier ->
                LogPanel(
                    "События", eventSnapshot ?: events, eventSnapshot != null,
                    { eventSnapshot = if (eventSnapshot == null) events else null }, modifier,
                    limit = AppState.LOG_LIMIT,
                )
                LogPanel(
                    "mihomo", snapshot.lines, expanded, { expanded = !expanded; pages = emptyList() }, modifier,
                    hasOlder = snapshot.start > 0,
                    page = pages.size,
                    older = { pages = pages + snapshot.start },
                    newer = { pages = pages.dropLast(1) },
                )
            }
            if (wide) {
                Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    panels(Modifier.weight(1f).fillMaxHeight())
                }
            } else {
                Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    panels(Modifier.weight(1f).fillMaxWidth())
                }
            }
        }
    }
}

@Composable
private fun LogPanel(
    title: String, lines: List<String>, expanded: Boolean, toggle: () -> Unit, modifier: Modifier,
    hasOlder: Boolean = false, page: Int = 0, older: () -> Unit = {}, newer: () -> Unit = {},
    limit: Int? = null,
) {
    val palette = LocalPalette.current
    val clipboard = LocalClipboardManager.current
    val context = LocalContext.current
    val content = remember(lines, expanded) { logView(lines, expanded) }
    val scroll = rememberScrollState()
    LaunchedEffect(page, expanded) { scroll.scrollTo(0) }
    WarpCard(modifier, padding = 12.dp) {
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            val compact = maxWidth < 300.dp * LocalDensity.current.fontScale
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(title, fontSize = 16.sp, fontWeight = FontWeight.SemiBold,
                        color = palette.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (expanded && lines.size == limit) {
                        Text("Последние $limit", fontSize = 12.sp, color = palette.muted)
                    }
                }
                if (expanded || hasOlder || lines.size > PREVIEW_LINES) {
                    val label = if (expanded) "Свернуть" else "Развернуть"
                    if (compact) {
                        IconButton(onClick = toggle, modifier = Modifier.semantics { contentDescription = "$label · $title" }) {
                            Lucide(if (expanded) R.drawable.ic_lucide_arrow_up else R.drawable.ic_lucide_arrow_down,
                                palette.accent, 18.dp)
                        }
                    } else {
                        TextButton(onClick = toggle) { Text(label, fontSize = 13.sp) }
                    }
                }
                TextButton(
                    enabled = content.isNotEmpty(),
                    onClick = {
                        clipboard.setText(AnnotatedString(content))
                        if (Build.VERSION.SDK_INT < 33) Toast.makeText(context, "Скопировано", Toast.LENGTH_SHORT).show()
                    },
                ) { Text("Копировать", fontSize = 13.sp) }
            }
        }
        Box(
            Modifier.weight(1f).fillMaxWidth().clip(RoundedCornerShape(10.dp))
                .background(palette.background).padding(start = 12.dp, top = 8.dp, bottom = 8.dp),
        ) {
            if (content.isEmpty()) {
                Text("Записей пока нет", fontSize = 13.sp, color = palette.muted)
            } else {
                Box(Modifier.fillMaxSize().padding(end = 20.dp).verticalScroll(scroll)) {
                    SelectionContainer {
                        // Technical output must stay verbatim, including in Renat mode.
                        androidx.compose.material3.Text(
                            content, fontSize = 13.sp, lineHeight = 20.sp,
                            fontFamily = FontFamily.Monospace, color = palette.text,
                        )
                    }
                }
                LogScrollbar(scroll, Modifier.align(Alignment.CenterEnd))
            }
        }
        if (expanded && (hasOlder || page > 0)) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                TextButton(onClick = older, enabled = hasOlder) { Text("Ранее") }
                TextButton(onClick = newer, enabled = page > 0) { Text("Новее") }
            }
        }
    }
}

@Composable
private fun LogScrollbar(scroll: ScrollState, modifier: Modifier) {
    val minThumb = with(LocalDensity.current) { 24.dp.toPx() }
    // Measure after the text has been laid out, including the first frame of an async page.
    fun travel(): Float {
        val height = scroll.viewportSize.toFloat()
        val range = scroll.maxValue
        if (range == 0 || range == Int.MAX_VALUE || height <= minThumb) return 0f
        return height - (height * height / (height + range)).coerceAtLeast(minThumb)
    }
    val palette = LocalPalette.current
    var dragging by remember { mutableStateOf(false) }
    val width by animateDpAsState(
        if (dragging || scroll.isScrollInProgress) 6.dp else 4.dp,
        tween(280, easing = CubicBezierEasing(0.333333f, 1.567193f, 0.666667f, 1f)), label = "scrollbar",
    )
    Spacer(
        modifier.fillMaxHeight().width(20.dp)
            .draggable(
                rememberDraggableState {
                    val distance = travel()
                    if (distance > 0f) scroll.dispatchRawDelta(it * scroll.maxValue / distance)
                },
                Orientation.Vertical, onDragStarted = { dragging = true }, onDragStopped = { dragging = false },
            )
            .drawBehind {
                val distance = travel()
                if (distance <= 0f) return@drawBehind
                val height = scroll.viewportSize.toFloat()
                val w = width.toPx()
                val x = (size.width - w) / 2f
                drawRoundRect(palette.border, Offset(x, 0f), Size(w, height), CornerRadius(w))
                drawRoundRect(palette.muted, Offset(x, distance * scroll.value / scroll.maxValue),
                    Size(w, height - distance), CornerRadius(w))
            },
    )
}
