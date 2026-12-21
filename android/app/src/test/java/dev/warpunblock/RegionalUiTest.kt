package dev.warpunblock

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.annotation.LooperMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@LooperMode(LooperMode.Mode.PAUSED)
@Config(sdk = [34], qualifiers = "w400dp-h860dp-xxhdpi")
class RegionalUiTest {
    @get:Rule val compose = createComposeRule()

    @Test fun firstConnectionCanContinueWithoutCredentials() {
        val prefs = Preferences(ApplicationProvider.getApplicationContext())
        prefs.askedRegional = false
        prefs.regionalSources = emptyList()
        var continued = false
        compose.setContent { WarpTheme { FirstConnectionDialog({}, { continued = true }) } }
        compose.onNodeWithText("Продолжить").performScrollTo().performClick()
        compose.runOnIdle {
            assertTrue(continued)
            assertTrue(prefs.askedRegional)
            assertTrue(prefs.regionalSources.isEmpty())
        }
    }

    @Test fun firstConnectionWithSubscriptionPreservesThePendingSearch() {
        val ctx = ApplicationProvider.getApplicationContext<android.content.Context>()
        val prefs = Preferences(ctx)
        prefs.askedRegional = false
        prefs.regionalSources = emptyList()
        var continued = 0
        compose.setContent { WarpTheme { FirstConnectionDialog({}, { continued++ }) } }
        compose.onNodeWithText("сравнит профили WARP", substring = true).assertExists()
        compose.onAllNodes(hasSetTextAction())[1].performTextReplacement("https://sub.example/test#Berlin")
        compose.onNodeWithText("Продолжить").performScrollTo().performClick()
        compose.runOnIdle {
            assertEquals(1, continued)
            assertTrue(AppState.needsFirstPick(ctx))
            assertEquals("https://sub.example/test#Berlin", prefs.regionalSources.single().link)
        }
    }

    @Test fun inlineEditingMasksKeysAndPreservesOtherSources() {
        val prefs = Preferences(ApplicationProvider.getApplicationContext())
        val first = RegionalSource("Первый", "https://first.example/test")
        val second = RegionalSource("Второй", "https://second.example/test")
        prefs.regionalSources = listOf(first, second)
        AppState.set(UiState())
        compose.setContent {
            WarpTheme { Column(Modifier.verticalScroll(rememberScrollState())) { RegionalSettings() } }
        }
        compose.onNodeWithText("Добавить источник").performClick()
        compose.onAllNodes(hasSetTextAction())[0].performTextReplacement("Черновик")
        compose.onAllNodes(hasSetTextAction())[1].performTextReplacement("https://draft.example/test")
        compose.onNodeWithText(second.name).performClick()
        compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.Password)).assertExists()
        compose.onAllNodes(hasSetTextAction())[0].performTextReplacement("🇳🇱 Амстердам")
        compose.onNodeWithText("Сохранить").performScrollTo().performClick()
        compose.runOnIdle {
            assertEquals(listOf(first, second.copy(name = "🇳🇱 Амстердам")), prefs.regionalSources)
        }
        compose.onNodeWithText("Черновик").assertExists()
        compose.onNodeWithText("🇳🇱 Амстердам").performClick()
        compose.onNodeWithText("Сделать основным").performScrollTo().performClick()
        compose.runOnIdle { assertEquals(listOf(second.link, first.link), prefs.regionalSources.map { it.link }) }
        compose.onNodeWithText("Сохранить").performScrollTo().performClick()
        compose.runOnIdle { assertEquals(RegionalSource("Черновик", "https://draft.example/test"), prefs.regionalSources.last()) }
    }
}
