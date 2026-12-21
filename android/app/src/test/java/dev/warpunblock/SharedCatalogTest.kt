package dev.warpunblock

import org.junit.Assert.*
import org.junit.Test
import java.io.File

/** Общие с Windows файлы: windows/app/config/strategies.json и registration.json. */
class SharedCatalogTest {
    private fun shared(name: String) = File("../../windows/app/config/$name").readText()

    @Test fun androidUsesProfilesWithoutWinws() {
        val catalog = Strategies.parse(shared("strategies.json"))
        val list = catalog.profiles
        assertTrue(list.size >= 3)
        assertTrue(catalog.endpoints.size >= 8)
        assertEquals(list.size, list.map { it.name }.toSet().size)
        assertEquals(catalog.endpoints.size, catalog.endpoints.toSet().size)
        // Профили с полем zapret (winws) есть только в Windows-версии.
        assertEquals(0, list.count { it.name.contains("fake", ignoreCase = true) || it.name.contains("фейк") })
        assertNotEquals(Strategies.fingerprint(catalog), Strategies.fingerprint(catalog.copy(profiles = list.drop(1))))
    }

    @Test fun searchTriesEveryAddressOfTheCurrentProfileFirst() {
        val catalog = Strategies.parse(shared("strategies.json"))
        val m = catalog.endpoints.size
        val order = catalog.searchOrder(1, 3)
        assertEquals(catalog.size * m, order.size)
        assertEquals(1 to 3, order[0])
        assertEquals(1 to 2, order[m - 1])
        assertTrue(order.take(m).all { it.first == 1 })
        assertEquals(0 to 3, order[m])
        val s = catalog.resolve(0, 0)
        assertEquals(catalog.endpoints[0], "${s.endpoint}:${s.port}")
    }

    @Test fun registrationMethodsAreSharedAndSafe() {
        val methods = Bypass.parse(shared("registration.json"))
        assertTrue(methods.size >= 12)
        assertEquals(methods.size, methods.map { it.second }.distinct().size)
        assertTrue(methods.any { it.second == listOf("--tlsrec", "2", "--tlsrec", "2+s") })
        assertTrue(methods.any { it.second == listOf("--fake", "-1", "--ttl", "8") })
        assertThrows(IllegalArgumentException::class.java) {
            Bypass.parse("""[{"name":"x","byedpi":["--port","9999"]}]""")
        }
    }

    @Test fun onlyOriginalDomainListsAreEligibleForRefresh() {
        val current = shared("lists/direct-domains.txt").replace("\r\n", "\n")
        val previous = current.replace(
            "# Зоны .ru, .su и .by уже идут напрямую после проверки блокировок.", "+.ru\n+.su\n+.by",
        )
        assertTrue(DomainLists.isLegacyDefault("direct-domains.txt", previous))
        assertFalse(DomainLists.isLegacyDefault("direct-domains.txt", previous + "# my own list"))
        assertFalse(DomainLists.isLegacyDefault("direct-domains.txt", current))
    }

    @Test fun mobileAndDesktopUseTheSameDomainPolicy() {
        val assets = File("src/main/assets")
        fun rules(text: String) = text.lineSequence().dropWhile { it != "rules:" }
            .takeWhile { it != "tun:" }.filter { it.startsWith("  - ") }
            .filterNot { it.startsWith("  - PROCESS-") || "российские-приложения" in it }.toList()
        val mobile = rules(File(assets, "config.yaml").readText())
        assertEquals(rules(shared("config.yaml")), mobile)
        assertTrue(mobile.indexOf("  - RULE-SET,telegram-адреса,WARP,no-resolve") in
            0 until mobile.indexOf("  - RULE-SET,quic,REJECT"))
        assertEquals("  - MATCH,DIRECT", mobile.last())
        fun domains(file: String): Set<String> {
            val path = "lists/$file-domains.txt"
            val app = DomainLists.normalize(File(assets, path).readText())
            assertEquals(DomainLists.normalize(shared(path)), app)
            return app.lines().filter { it.isNotBlank() }.toSet()
        }
        val blocked = domains("proxy")
        val regional = domains("ai")
        val direct = domains("direct")
        assertTrue(blocked.containsAll(listOf("+.instagram.com", "+.youtube.com", "+.googlevideo.com")))
        assertTrue(regional.containsAll(listOf("+.deepl.com", "+.chatgpt.com", "+.gemini.google.com")))
        assertTrue(blocked.intersect(regional).isEmpty())
        assertTrue(direct.intersect(regional + blocked).isEmpty())
        val packages = File(assets, "lists/direct-android-packages.txt").readLines()
        assertTrue(packages.contains("com.avito.android"))
        assertFalse(packages.contains("org.telegram.messenger"))
    }
}
