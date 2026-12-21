package dev.warpunblock

import androidx.annotation.DrawableRes
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.sin
import kotlin.math.tanh

/** Карточка в стиле Windows-версии: поверхность, тонкая рамка, скругление 14 dp. */
@Composable
fun WarpCard(
    modifier: Modifier = Modifier,
    border: Color? = null,
    onClick: (() -> Unit)? = null,
    padding: Dp = 12.dp,
    /** Слой под содержимым, но над фоном карточки (например, светящаяся сетка). */
    backdrop: (@Composable BoxScope.() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val p = LocalPalette.current
    val shape = RoundedCornerShape(14.dp)
    val surface = if (Mog.on) SolidColor(p.surface) else Brush.linearGradient(
        0f to if (p.dark) Color(0xFF242221) else Color(0xFFFFFCF9),
        0.62f to p.surface,
    )
    Box(
        modifier
            .fillMaxWidth()
            .clip(shape)
            .background(surface)
            .border(BorderStroke(1.dp, border ?: p.border), shape)
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier),
    ) {
        backdrop?.invoke(this)
        Column(
            Modifier.fillMaxWidth().padding(padding),
            verticalArrangement = Arrangement.spacedBy(6.dp),
            content = content,
        )
    }
}

/** Тесты снимков экранов выключают бесконечные анимации, чтобы кадр «успокоился». */
object Motion {
    @Volatile var frozen = false
}

@DrawableRes
fun renatPhoto(ui: UiState): Int =
    if (ui.phase == Phase.CONNECTED) R.drawable.renat_on else R.drawable.renat_off

@Composable
fun Lucide(@DrawableRes id: Int, tint: Color, size: Dp = 22.dp, modifier: Modifier = Modifier) {
    Icon(painterResource(id), contentDescription = null, tint = tint, modifier = modifier.size(size))
}

@Composable
fun Dot(color: Color, size: Dp = 8.dp) {
    Box(Modifier.size(size).clip(CircleShape).background(color))
}

/** Цвет состояния: общий для плашки, кнопки питания и щита. */
@Composable
fun stateColor(ui: UiState): Color {
    val p = LocalPalette.current
    val lost = ui.phase == Phase.CONNECTED && ui.title.startsWith("Нет связи")
    return when {
        ui.phase == Phase.BUSY -> p.warn
        ui.phase == Phase.ERROR || lost -> p.error
        ui.phase == Phase.CONNECTED -> p.ok
        else -> p.muted
    }
}

@Composable
fun SectionTitle(title: String, hint: String) {
    val p = LocalPalette.current
    Column(Modifier.padding(top = 8.dp, bottom = 4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(title, fontSize = 22.sp, fontWeight = FontWeight.Bold, color = p.text)
        Text(hint, fontSize = 13.sp, color = p.muted)
    }
}

@Composable
internal fun WavePower(ui: UiState, onClick: () -> Unit) {
    val p = LocalPalette.current
    val busy = ui.phase == Phase.BUSY
    val active = busy || ui.phase == Phase.CONNECTED
    val failed = ui.phase == Phase.ERROR || (ui.phase == Phase.CONNECTED && ui.title.startsWith("Нет связи"))
    val energy by animateFloatAsState(if (active) 1f else 0f, tween(550), label = "energy")
    val surge by animateFloatAsState(if (busy) 1f else 0f, tween(580), label = "surge")
    val fault by animateFloatAsState(if (failed) 1f else 0f, tween(360), label = "fault")
    val phase = remember { mutableFloatStateOf(0f) }
    val moving = !Motion.frozen && !Mog.on && (active || energy > 0f || surge > 0f)
    androidx.compose.runtime.LaunchedEffect(moving) {
        if (!moving) return@LaunchedEffect
        var last = withFrameNanos { it }
        while (true) {
            withFrameNanos { time ->
                if (time - last >= 30_000_000L) {
                    val dt = (time - last).coerceAtMost(100_000_000L) / 1e9f
                    phase.floatValue += dt * (0.76f * energy + 3.44f * surge)
                    last = time
                }
            }
        }
    }
    val ink = lerp(lerp(p.muted, p.accent, energy), p.error, fault)
    val lit = energy * (1f - fault)
    val gradient = if (Mog.on) listOf(p.accent, p.warn) else listOf(
        lerp(if (p.dark) Color(0xff40403f) else p.surface, Color(0xffffbf7c), lit),
        lerp(if (p.dark) Color(0xff222222) else p.surfaceHover, Color(0xfff78635), lit),
    )
    val small = androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp < 700
    Box(Modifier.fillMaxWidth().height(if (small) 104.dp else 132.dp), contentAlignment = Alignment.Center) {
        if (!Mog.on) {
            val path = remember { Path() }
            androidx.compose.foundation.Canvas(Modifier.fillMaxSize()) {
                val angle = phase.floatValue
                val stroke = Stroke(width = 0.65.dp.toPx())
                for (line in 0..31) {
                    val t = line / 31f
                    path.reset()
                    for (n in 0..80) {
                        val u = n / 80f
                        val f = 2f * u - 1f
                        val d = abs(f)
                        val shift = if (f < 0f) angle else -angle
                        val roll = sin(7.6f*u + 2.7f*t + 0.3f + shift)*43f +
                            sin(13f*u - 2.7f*t - 1.4f + 1.12f*shift)*19f +
                            sin(19f*u + 4.1f*t + 0.78f*shift)*9f
                        val ripple = sin(16f*d - 1.38f*angle + t*4.1f)*20f + sin(23f*d - angle*1.75f - t*3.4f)*12f
                        val y = ((t - 0.5f)*(112f + surge*30f) + roll + surge*ripple)*(0.67f + 0.33f*d*d)
                        val py = size.height*(0.5f + 0.44f*tanh(y / 110f))
                        if (n == 0) path.moveTo(0f, py) else path.lineTo(size.width*u, py)
                    }
                    val intensity = sin(PI.toFloat()*t)
                    drawPath(path, ink, alpha = (0.04f + 0.33f*intensity*intensity)*(0.65f + 0.35f*energy + 0.15f*surge), style = stroke)
                }
            }
        }
        val action = when { busy -> "Отменить"; active -> "Отключить"; else -> "Подключить" }
        Box(Modifier.size(if (small) 76.dp else 94.dp).clip(CircleShape).background(Brush.linearGradient(gradient))
            .semantics { contentDescription = action }.clickable(onClick = onClick), contentAlignment = Alignment.Center) {
            if (Mog.on) Image(painterResource(renatPhoto(ui)), null, Modifier.fillMaxSize().alpha(0.75f), contentScale = ContentScale.Crop)
            Lucide(R.drawable.ic_lucide_power, lerp(lerp(p.accent, p.error, fault), p.onAccent, lit), if (small) 32.dp else 38.dp)
        }
    }
}
