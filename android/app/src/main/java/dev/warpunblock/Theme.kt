package dev.warpunblock

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.graphics.luminance
import kotlinx.coroutines.delay
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.sp
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight

/** Палитра общая с Windows-версией (windows/source/src/ui.rs). */
@Immutable
data class WarpPalette(
    val background: Color,
    val sidebar: Color,
    val surface: Color,
    val surfaceHover: Color,
    val border: Color,
    val text: Color,
    val muted: Color,
    val accent: Color,
    val onAccent: Color,
    val ok: Color,
    val warn: Color,
    val error: Color,
)

val DarkPalette = WarpPalette(
    background = Color(0xFF101010),
    sidebar = Color(0xFF161616),
    surface = Color(0xFF1C1C1C),
    surfaceHover = Color(0xFF252524),
    border = Color(0xFF383735),
    text = Color(0xFFF5F5F4),
    muted = Color(0xFFADAFAE),
    accent = Color(0xFFFF9B43),
    onAccent = Color(0xFF1C1004),
    ok = Color(0xFF4CC38A),
    warn = Color(0xFFF0B429),
    error = Color(0xFFF2666D),
)

val LightPalette = WarpPalette(
    background = Color(0xFFF4F4F2),
    sidebar = Color(0xFFFAFAF9),
    surface = Color(0xFFFFFFFF),
    surfaceHover = Color(0xFFF1F1EF),
    border = Color(0xFFDEDEDB),
    text = Color(0xFF222220),
    muted = Color(0xFF61615F),
    accent = Color(0xFFE8700F),
    onAccent = Color(0xFF1C1004),
    ok = Color(0xFF1A9A5E),
    warn = Color(0xFFB7791F),
    error = Color(0xFFD4343D),
)

/** Тёмная ли палитра: по светлоте текста (палитра Ренат мода тоже тёмная). */
val WarpPalette.dark: Boolean get() = text.luminance() > 0.5f

/** Мягкая подсветка за содержимым вкладок остаётся на месте при прокрутке. */
internal fun Modifier.ambientLight(p: WarpPalette): Modifier {
    if (Mog.on) return this
    return drawWithCache {
        val light = Brush.radialGradient(
            0f to p.accent.copy(alpha = if (p.dark) 0.075f else 0.065f),
            0.52f to p.accent.copy(alpha = 0.018f),
            1f to p.accent.copy(alpha = 0f),
            center = Offset(size.width * 0.93f, 0f),
            radius = (size.maxDimension * 0.56f).coerceAtLeast(1f),
        )
        onDrawBehind { drawRect(light) }
    }
}

/** Радуга Ренат мода: `hue` 0..1 бежит по кругу, `shift` сдвигает оттенок. */
fun rainbow(hue: Float, shift: Float = 0f): Color =
    Color.hsl(((hue + shift) % 1f + 1f) % 1f * 360f, 0.95f, 0.6f)

/** Ренат мод: полупрозрачный фон (сквозь него видно фото), радужные акцент и рамки. */
fun renatPalette(hue: Float) = WarpPalette(
    background = Color(0x40080808),
    sidebar = Color.hsl(288f, 0.6f, 0.06f, 0.6f),
    surface = Color(0x730A0A0A),
    surfaceHover = Color.hsl(270f, 0.5f, 0.1f, 0.6f),
    border = rainbow(hue, 0.5f),
    text = Color.White,
    muted = rainbow(hue, 0.25f),
    accent = rainbow(hue),
    onAccent = Color(0xFF0A0A0A),
    ok = DarkPalette.ok,
    warn = DarkPalette.warn,
    error = DarkPalette.error,
)

val LocalPalette = staticCompositionLocalOf { DarkPalette }

private val Golos = FontFamily(
    Font(R.font.golos_regular, FontWeight.Normal),
    Font(R.font.golos_medium, FontWeight.Medium),
)

private fun typography(): Typography {
    val base = Typography()
    fun TextStyle.m() = copy(fontFamily = Golos)
    return Typography(
        displayLarge = base.displayLarge.m(), displayMedium = base.displayMedium.m(), displaySmall = base.displaySmall.m(),
        headlineLarge = base.headlineLarge.m(), headlineMedium = base.headlineMedium.m(), headlineSmall = base.headlineSmall.m(),
        titleLarge = base.titleLarge.m().copy(fontWeight = FontWeight.Bold), titleMedium = base.titleMedium.m(), titleSmall = base.titleSmall.m(),
        bodyLarge = base.bodyLarge.m().copy(fontSize = 14.sp, lineHeight = 19.sp),
        bodyMedium = base.bodyMedium.m().copy(fontSize = 13.sp, lineHeight = 18.sp),
        bodySmall = base.bodySmall.m().copy(fontSize = 12.sp, lineHeight = 16.sp),
        labelLarge = base.labelLarge.m().copy(fontSize = 13.sp, lineHeight = 17.sp), labelMedium = base.labelMedium.m(), labelSmall = base.labelSmall.m(),
    )
}

internal enum class Appearance(val title: String) {
    SYSTEM("Система"), DARK("Тёмная"), LIGHT("Светлая")
}

internal val LocalAppearance = staticCompositionLocalOf { mutableStateOf(Appearance.SYSTEM) }

@Composable
fun WarpTheme(content: @Composable () -> Unit) {
    // Радуга Ренат мода: ~15 смен оттенка в секунду, круг за 4 с.
    val hue by produceState(0f, Mog.on) {
        if (!Mog.on || Motion.frozen) return@produceState
        val start = System.nanoTime()
        while (true) {
            value = ((System.nanoTime() - start) / 4e9f) % 1f
            delay(66)
        }
    }
    val context = LocalContext.current
    val options = remember(context) { context.getSharedPreferences("options", 0) }
    val appearance = remember(options) {
        mutableStateOf(Appearance.entries.firstOrNull { it.name == options.getString("theme", null) } ?: Appearance.SYSTEM)
    }
    androidx.compose.runtime.LaunchedEffect(appearance.value) {
        options.edit().putString("theme", appearance.value.name).apply()
    }
    val p = when {
        Mog.on -> renatPalette(hue)
        appearance.value == Appearance.DARK || (appearance.value == Appearance.SYSTEM && isSystemInDarkTheme()) -> DarkPalette
        else -> LightPalette
    }
    val dark = p.dark
    val common = { s: androidx.compose.material3.ColorScheme ->
        s.copy(
            // На светлой подложке для текста и мелких элементов нужен более тёмный оранжевый.
            primary = if (dark) p.accent else Color(0xFFA54609),
            onPrimary = if (dark) p.onAccent else Color.White,
            secondary = p.muted, onSecondary = p.background,
            surfaceTint = p.accent,
            primaryContainer = p.accent.copy(alpha = 0.18f), onPrimaryContainer = p.text,
            secondaryContainer = p.surfaceHover, onSecondaryContainer = p.text,
            background = p.background, onBackground = p.text,
            surface = p.background, onSurface = p.text,
            surfaceVariant = p.surfaceHover, onSurfaceVariant = p.muted,
            surfaceContainerLowest = p.surface, surfaceContainerLow = p.surface,
            surfaceContainer = p.surface, surfaceContainerHigh = p.surface,
            surfaceContainerHighest = p.surfaceHover,
            outline = p.border, outlineVariant = p.border,
            error = p.error, onError = Color.White,
            errorContainer = p.error.copy(alpha = 0.16f), onErrorContainer = p.text,
        )
    }
    val scheme = common(if (dark) darkColorScheme() else lightColorScheme())
    CompositionLocalProvider(LocalPalette provides p, LocalAppearance provides appearance) {
        MaterialTheme(colorScheme = scheme, typography = typography(), content = content)
    }
}
