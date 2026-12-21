package dev.warpunblock

import org.junit.Assert.*
import org.junit.Test
import java.io.File
import java.util.Base64

class RegionalTest {
    private val key = "vless://00000000-0000-4000-8000-000000000001@edge.example:443"
    private val subscription = RegionalSource("Подписка", "https://example.org/sub/test")

    @Test fun namesPreserveEmojiAndPunctuation() {
        assertEquals("🇳🇱 A+B & C", Regional.suggestedName("$key#%F0%9F%87%B3%F0%9F%87%B1%20A+B%20&%20C"))
        assertEquals("edge.example:443", Regional.suggestedName(key))
        assertTrue(Regional.valid(subscription.link))
    }

    @Test fun parsesTransportsAndRejectsBrokenReality() {
        val reality = "$key?type=raw&security=reality&pbk=${"A".repeat(43)}&sid=abcd"
        assertTrue(Regional.valid(reality))
        assertEquals("tcp", Regional.node(reality).getString("network"))
        assertEquals("abcd", Regional.node(reality).getJSONObject("reality-opts").getString("short-id"))
        assertFalse(Regional.valid(reality.dropLast(1)))
        assertFalse(Regional.valid("$key?security=reality"))
        assertFalse(Regional.valid("$key?type=unsupported"))
        assertFalse(Regional.valid("file:///data/local/test"))
        assertFalse(Regional.valid("$key\n$key"))
        val ws = Regional.node("$key?type=ws&path=%2Fa&host=cdn.example&security=tls")
        assertTrue(ws.getBoolean("tls"))
        assertEquals("/a", ws.getJSONObject("ws-opts").getString("path"))
        assertEquals("cdn.example", ws.getJSONObject("ws-opts").getJSONObject("headers").getString("Host"))
        val h2 = Regional.node("$key?type=h2&sni=h2.example")
        assertEquals("h2.example", h2.getJSONObject("h2-opts").getJSONArray("host").getString(0))
        val grpc = Regional.node("$key?type=grpc&serviceName=name")
        assertEquals("name", grpc.getJSONObject("grpc-opts").getString("grpc-service-name"))
    }

    @Test fun partialFailureAndLargeSubscriptionsLeaveRoomForLaterSources() {
        val last = RegionalSource("Последний", key.replace("edge.", "last."))
        val links = listOf(subscription, subscription.copy(link = "https://broken.example/"), last)
        val data = List(80) { key }.joinToString("\n")
        for (body in listOf(data, Base64.getUrlEncoder().withoutPadding().encodeToString(data.toByteArray()))) {
            val result = Regional.resolve(links) { url, _ ->
                if (url == subscription.link) body else error("offline")
            }
            assertEquals(1, result.skipped)
            assertEquals(63, result.nodes.size)
            assertEquals("last.example", result.nodes.last().getString("server"))
            assertNotNull(result.warning(75))
        }
    }

    @Test fun onlyRegionalRulesChangeAndDirectOverridesStayFirst() {
        val template = File("src/main/assets/config.yaml").readText().replace("\r\n", "\n")
        val failed = Regional.resolve(listOf(subscription)) { _, _ -> error("offline") }
        assertEquals(template, failed.config(template))
        assertNotNull(failed.warning(null))
        val routes = Regional.resolve(listOf(RegionalSource("Первый", key), RegionalSource("Второй", key)))
        val yaml = routes.config(template)
        assertTrue(yaml.contains("      - AI-VLESS-1\n      - AI-VLESS-2\n"))
        assertEquals(4, yaml.lines().count { it.endsWith(",AI-VLESS") })
        assertTrue(yaml.contains("RULE-SET,заблокированные-itdog,WARP"))
        assertTrue(yaml.contains("региональные-домены,региональные-itdog:"))
        assertTrue(yaml.indexOf("RULE-SET,региональные-itdog,AI-VLESS") < yaml.indexOf("RULE-SET,заблокированные-itdog,WARP"))
        for (rule in listOf("региональные-домены", "локальные-нейросети", "нейросети", "региональные-itdog")) {
            val position = yaml.indexOf("RULE-SET,$rule,AI-VLESS")
            assertTrue(position > yaml.indexOf("RULE-SET,локальные-напрямую,DIRECT"))
            assertTrue(position < yaml.indexOf("RULE-SET,локальные-в-обход,WARP"))
        }
        assertTrue(yaml.contains("RULE-SET,youtube,WARP"))
        assertEquals(2, yaml.lines().count { "#AI-VLESS # regional" in it })
        assertTrue(yaml.contains("RULE-SET,telegram-адреса-доп,WARP,no-resolve"))
        assertTrue(yaml.contains("RULE-SET,telegram-домены-мои,WARP"))
        assertTrue(yaml.contains("RULE-SET,meta-адреса,WARP,no-resolve"))
        assertNotNull(routes.warning(null))
        assertNull(routes.warning(75))
    }
}
