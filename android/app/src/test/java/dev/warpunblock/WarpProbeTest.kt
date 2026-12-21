package dev.warpunblock

import org.junit.Assert.*
import org.junit.Test
import java.net.ServerSocket
import java.net.InetAddress
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

class WarpProbeTest {
    @Test fun packageDefaultsAreLazyAndNeverOverrideManualModes() {
        val choices = setOf("app.manual", "app.vpn")
        val defaults = setOf("app.direct")
        assertEquals(defaults + "app.vpn", vpnPackages("rules", "app.vpn", choices) { defaults })
        assertEquals(setOf("app.vpn"), vpnPackages("all", "app.vpn", choices) { error("unexpected defaults") })
        assertEquals(setOf("app.manual"), vpnPackages("allow", "app.vpn", choices) { error("unexpected defaults") })
        assertEquals(choices, vpnPackages("exclude", "app.vpn", setOf("app.manual")) { error("unexpected defaults") })
        assertTrue(vpnPackages("allow", "app.vpn", setOf("app.vpn")) { defaults }.isEmpty())
    }

    @Test fun stalledResponseCannotExceedOverallBudget() {
        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
            val worker = thread {
                server.accept().use { socket ->
                    socket.getInputStream().read(ByteArray(2048))
                    Thread.sleep(1000)
                }
            }
            val started = System.nanoTime()
            assertNull(WarpProbe.waitDelay(server.localPort, 250) { true })
            val elapsed = TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - started)
            assertTrue("Probe exceeded budget: $elapsed ms", elapsed < 750)
            worker.join()
        }
    }
    @Test fun pickBudgetFollowsFastestKnownProfile() {
        assertEquals(1_500L, WarpProbe.pickBudget(emptyList()))
        assertEquals(1_500L, WarpProbe.pickBudget(listOf(ProfileStat(3, 3, 900), ProfileStat(1, 1, 4_000))))
        assertEquals(2_500L, WarpProbe.pickBudget(listOf(ProfileStat(1, 1, 1_000), ProfileStat(5, 0, 0))))
        assertEquals(5_000L, WarpProbe.pickBudget(listOf(ProfileStat(1, 1, 4_000))))
    }
    @Test fun readinessWaitsForCoreApi() {
        val requests = serve(listOf("{}", """{"all":["COMPATIBLE"]}""", """{"all":["WARP-WG"]}""")) {
            assertTrue(WarpProbe.waitReady(it, 1_500) { true })
        }
        assertEquals(3, requests.size)
        assertTrue(requests.all { it.startsWith("GET /proxies/WARP HTTP/") })
        val started = System.nanoTime()
        assertFalse(WarpProbe.waitReady(1, 300) { true })
        assertTrue(TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - started) < 900)
    }

    @Test fun unreachableFirstTargetDoesNotRejectWorkingTunnel() {
        val requests = serve(listOf("""{"delay":0}""", """{"delay":56}""")) {
            assertEquals(56, WarpProbe.waitDelay(it, 1_500) { true })
        }
        assertTrue(requests[0].contains("www.gstatic.com"))
        assertTrue(requests[1].contains("1.1.1.1"))
        assertTrue(requests.all { it.startsWith("GET /proxies/WARP/delay?") })
    }

    @Test fun coldScanStartsWithoutDnsAndCanRecoverOnSecondTarget() {
        val requests = serve(listOf("""{"delay":0}""", """{"delay":38}""")) {
            assertEquals(38, WarpProbe.testDelay(it, WarpProbe.CONNECT_BUDGET_MS) { true })
        }
        assertTrue(requests.first().contains("1.1.1.1"))
        assertTrue(requests.first().contains("expected=200"))
        assertTrue(requests.last().contains("www.gstatic.com"))
        assertTrue(requests.last().contains("expected=204"))
        val timeout = requests.first().substringAfter("timeout=").substringBefore('&').toInt()
        assertTrue("Cold handshake timeout was $timeout", timeout > 3000)
    }

    @Test fun controllerErrorsAreNotProfileTimeouts() {
        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
            val worker = thread(isDaemon = true) {
                server.accept().use { socket ->
                    socket.getInputStream().read(ByteArray(2048))
                    socket.getOutputStream().write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
                }
            }
            val failure = assertThrows(IllegalStateException::class.java) {
                WarpProbe.testDelay(server.localPort, 1500) { true }
            }
            assertTrue(failure.message.orEmpty().contains("404"))
            worker.join(2000)
        }
    }

    @Test fun disposableConfigDoesNotRequireMainPortsOrRoutingAssets() {
        val config = warpTestConfig(45678)
        assertTrue(config.contains("external-controller: 127.0.0.1:45678"))
        assertTrue(config.contains("path: ./test-warp.yaml"))
        assertTrue(config.contains("MATCH,WARP"))
        assertFalse(config.contains("mixed-port:"))
        assertFalse(config.contains("rule-providers:"))
        assertFalse(config.contains("tun:"))
    }

    @Test fun cancellationInterruptsWaitingForStalledLocalApi() {
        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
            val alive = AtomicBoolean(true)
            val worker = thread(isDaemon = true) {
                server.accept().use { socket ->
                    socket.getInputStream().read(ByteArray(2048))
                    alive.set(false)
                    Thread.sleep(1000)
                }
            }
            val started = System.nanoTime()
            assertNull(WarpProbe.waitDelay(server.localPort, 10_000) { alive.get() })
            assertTrue(TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - started) < 750)
            worker.join()
        }
    }

    @Test fun startupRetriesOnlyOnceAndRespectsCancellation() {
        val budgets = mutableListOf<Long>()
        val recovered = WarpProbe.startup({ true }) {
            budgets.add(it)
            WarpProbe.Result(true, if (budgets.size == 2) 85 else null)
        }
        assertEquals(85, recovered?.delay)
        assertEquals(listOf(10_000L, 5_000L), budgets)
        var attempts = 0
        assertNull(WarpProbe.startup({ attempts == 0 }) { attempts++; WarpProbe.Result(false) })
        assertEquals(1, attempts)
        attempts = 0
        assertEquals(WarpProbe.Result(true), WarpProbe.startup({ true }) { attempts++; WarpProbe.Result(true) })
        assertEquals(2, attempts)
        attempts = 0
        assertEquals(WarpProbe.Result(false), WarpProbe.startup({ true }) { attempts++; WarpProbe.Result(false) })
        assertEquals(1, attempts)
        attempts = 0
        assertEquals(42, WarpProbe.startup({ true }) { attempts++; WarpProbe.Result(true, 42) }?.delay)
        assertEquals(1, attempts)
    }

    private fun serve(bodies: List<String>, run: (Int) -> Unit): List<String> {
        val requests = mutableListOf<String>()
        ServerSocket(0, 4, InetAddress.getByName("127.0.0.1")).use { server ->
            server.soTimeout = 2_000
            val worker = thread(isDaemon = true) {
                for (body in bodies) server.accept().use { socket ->
                    requests.add(socket.getInputStream().bufferedReader().readLine())
                    val response = "HTTP/1.1 200 OK\r\nContent-Length: ${body.length}\r\nConnection: close\r\n\r\n$body"
                    socket.getOutputStream().write(response.toByteArray())
                }
            }
            run(server.localPort)
            worker.join(2500)
            assertFalse(worker.isAlive)
        }
        return requests
    }
    @Test fun availableProfileReturnsWithoutWaitingForTimeout() {
        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
            val worker = thread {
                server.accept().use { socket ->
                    socket.getInputStream().read(ByteArray(2048))
                    val body = "{\"delay\":42}"
                    socket.getOutputStream().write("HTTP/1.1 200 OK\r\nContent-Length: ${body.length}\r\nConnection: close\r\n\r\n$body".toByteArray())
                }
            }
            assertEquals(42, WarpProbe.waitDelay(server.localPort, 1000) { true })
            worker.join()
        }
    }
}
