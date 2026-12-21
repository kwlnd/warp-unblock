package dev.warpunblock

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class RuleCacheTest {
    @Test fun firstStartUsesBundledRulesAndReconnectPreservesDownloadsAndEdits() {
        val ctx = ApplicationProvider.getApplicationContext<Context>()
        val core = Core(ctx)
        val rules = File(core.home, "rule-sets").apply { mkdirs() }
        val seeds = listOf("ru-inside.mrs", "itdog-geoblock.mrs")
        File(rules, seeds.first()).writeBytes(byteArrayOf())
        core.prepare()
        for (name in seeds) {
            val file = File(rules, name)
            val snapshot = ctx.assets.open("rule-seeds/$name").use { it.readBytes() }
            assertTrue(snapshot.size > 1_000)
            assertArrayEquals(snapshot, file.readBytes())
            assertTrue(file.lastModified() < System.currentTimeMillis() - 86_400_000)
            file.writeText("downloaded")
        }
        val edited = File(core.home, "lists/ai-domains.txt")
        edited.writeText("+.test.example\n")
        core.prepare()
        for (name in seeds) assertEquals("downloaded", File(rules, name).readText())
        assertEquals("+.test.example\n", edited.readText())
    }
}
