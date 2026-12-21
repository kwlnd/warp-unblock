package dev.warpunblock

import android.content.Context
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
class ProfileChoiceTest {
    @get:Rule val compose = createComposeRule()

    @Test fun bestUsesTheDraftAddressAndProfileWithoutSavingThem() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        AppState.init(context)
        AppState.set(UiState())
        val catalog = Strategies.load(context)
        val selected = catalog.profiles.indexOfFirst { it.jc == 8 }
        val original = AppState.strategyIndex.value to AppState.endpoint.value
        val current = catalog.endpointIndex(original.second)
        val next = (current + 1) % catalog.endpoints.size
        var requested: Triple<Selector.Mode, Int, Int>? = null
        compose.setContent {
            WarpTheme {
                Screen(onToggle = {}, onPick = { mode, profile, endpoint ->
                    requested = Triple(mode, profile, endpoint)
                }, initialTab = 1)
            }
        }
        compose.onNodeWithText(catalog.endpoints[current]).performClick()
        compose.onNodeWithText(catalog.endpoints[next]).performClick()
        compose.onNodeWithText(catalog.profiles[selected].name).performScrollTo().performClick()
        compose.onNodeWithText("Найти лучший").performScrollTo().performClick()
        compose.runOnIdle {
            assertEquals(Triple(Selector.Mode.BEST, selected, next), requested)
            assertEquals(original, AppState.strategyIndex.value to AppState.endpoint.value)
        }
    }
}
