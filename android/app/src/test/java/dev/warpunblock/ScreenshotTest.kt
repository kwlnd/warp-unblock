package dev.warpunblock

import androidx.test.core.app.ApplicationProvider
import com.github.takahirom.roborazzi.captureRoboImage
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File

/** Снимки экранов без телефона: gradle testDebugUnitTest -Pscreenshots=1 → app/build/screenshots/. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w400dp-h860dp-xxhdpi")
class ScreenshotTest {
    @Before
    fun only() {
        assumeTrue(System.getProperty("warp.screenshots").orEmpty().isNotEmpty())
        AppState.init(ApplicationProvider.getApplicationContext())
        Motion.frozen = true
    }

    private fun shot(name: String, night: Boolean, tab: Int, section: Int = 0) {
        RuntimeEnvironment.setQualifiers(if (night) "+night" else "+notnight")
        captureRoboImage("build/screenshots/$name.png") {
            WarpTheme { Screen(onToggle = {}, onPick = { _, _, _ -> }, initialTab = tab, initialSection = section) }
        }
    }

    @Test
    fun homeIdleDark() {
        AppState.set(UiState())
        shot("home-idle-dark", night = true, tab = 0)
    }

    @Test
    fun homeConnectedLight() {
        AppState.set(UiState(Phase.CONNECTED, "Обход работает", "WARP отвечает"))
        AppState.since.value = System.currentTimeMillis() - 754_000
        AppState.delay.value = 42
        AppState.traffic.value = 3_400_000L to 128_000_000L
        shot("home-connected-light", night = false, tab = 0)
    }

    @Test
    fun homeBusyLight() {
        AppState.set(UiState(Phase.BUSY, "Подключаю…"))
        shot("home-busy-light", night = false, tab = 0)
    }

    @Test
    fun homeRenat() {
        Mog.on = true
        try {
            AppState.set(UiState(Phase.CONNECTED, "Обход работает", "WARP отвечает"))
            shot("home-renat", night = true, tab = 0)
        } finally {
            Mog.on = false
        }
    }

    @Test
    fun firstPickCompact() {
        RuntimeEnvironment.setQualifiers("+w320dp-h640dp")
        AppState.set(UiState(Phase.BUSY, "Подбираю профиль · 2/3", "padding 4 · 96–160 байт", Triple(3, 6, 0)))
        shot("first-pick-compact", night = true, tab = 0)
    }

    @Test
    fun profilesDark() {
        AppState.set(UiState())
        shot("profiles-dark", night = true, tab = 1)
    }

    @Test
    fun settingsDark() {
        AppState.set(UiState())
        shot("settings-dark", night = true, tab = 3)
    }

    @Test
    fun settingsSections() {
        AppState.set(UiState())
        shot("region-dark", night = true, tab = 3, section = 1)
        shot("data-dark", night = true, tab = 3, section = 2)
        RuntimeEnvironment.setQualifiers("+w320dp-h640dp")
        shot("home-compact", night = true, tab = 0)
        shot("settings-compact", night = true, tab = 3)
        shot("lists-compact", night = false, tab = 2)
        shot("profiles-compact", night = true, tab = 1)
    }

    @Test
    fun listsLight() {
        AppState.set(UiState())
        shot("lists-light", night = false, tab = 2)
    }

    @Test
    fun journal() {
        val previous = AppState.logs.value
        val dir = Core(ApplicationProvider.getApplicationContext()).home
        dir.mkdirs()
        val file = File(dir, "mihomo.log")
        try {
            AppState.logs.value = (1..40).map { "[selector] Profile $it at 192.0.2.1:2408 · 420 ms" }
            file.writeText((1..80).joinToString("\n") { "[TCP] 127.0.0.1:$it → example.org:443 via WARP" })
            shot("journal-dark", night = true, tab = 4)
            shot("journal-light", night = false, tab = 4)
            RuntimeEnvironment.setQualifiers("+w320dp-h640dp")
            shot("journal-compact", night = true, tab = 4)
        } finally {
            AppState.logs.value = previous
            file.delete()
        }
    }
}
