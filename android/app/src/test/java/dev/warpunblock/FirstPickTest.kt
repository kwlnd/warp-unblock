package dev.warpunblock

import org.junit.Assert.*
import org.junit.Test

class FirstPickTest {
    private val catalog = Catalog(
        List(12) { "192.0.2.${it + 1}:2408" },
        List(4) { Profile("Profile $it", 0, 0, 0) },
    )

    @Test fun firstPickKeepsExistingChoicesAndHonorsInterruptedScans() {
        val success = listOf(ProfileStat(2, 1, 80))
        assertTrue(initialPickPending(false, null) { emptyList() })
        assertTrue(initialPickPending(false, null) { listOf(ProfileStat(2, 0, 0)) })
        assertFalse(initialPickPending(false, null) { success })
        assertFalse(initialPickPending(true, null) { error("manual selection must win") })
        assertFalse(initialPickPending(true, true) { error("manual selection must win") })
        assertTrue(initialPickPending(false, true) { success })
        assertFalse(initialPickPending(false, false) { error("already completed") })
    }

    @Test fun scanRotatesEndpointsAndRetiresOnlyHealthyProfiles() {
        val attempts = mutableListOf<Pair<Int, Int>>()
        val progress = mutableListOf<Triple<Int, Int, Int>>()
        val result = Selector.firstSweep(catalog, 0, { true }) { profile, endpoint, round, counts ->
            attempts += profile to endpoint
            progress += counts
            if (round == profile) 100 - profile else null
        }
        assertEquals(
            listOf(0 to 0, 1 to 4, 2 to 8, 3 to 0, 1 to 8, 2 to 0, 3 to 4, 2 to 0, 3 to 0),
            attempts,
        )
        assertEquals(
            listOf(Selector.Candidate(0, 0, 100), Selector.Candidate(1, 8, 99), Selector.Candidate(2, 0, 98)),
            result,
        )
        assertEquals(listOf(0, 1, 1, 1, 1, 2, 2, 2, 3), progress.map { it.first })
        assertTrue(progress.all { it.second == catalog.size && it.third == 0 })
        assertFalse(Selector.running)
    }

    @Test fun unavailableProfilesHaveBoundedRetriesOnDifferentAddresses() {
        fun sweep(offset: Int): List<Pair<Int, Int>> {
            val attempts = mutableListOf<Pair<Int, Int>>()
            val result = Selector.firstSweep(catalog, offset, { true }) { profile, endpoint, _, progress ->
                assertEquals(progress.first, progress.third)
                attempts += profile to endpoint
                null
            }
            assertTrue(result!!.isEmpty())
            assertEquals(3 * catalog.size, attempts.distinct().size)
            assertEquals(3 * catalog.size, attempts.size)
            return attempts
        }
        assertTrue(sweep(0).intersect(sweep(1).toSet()).isEmpty())
        val single = catalog.copy(endpoints = catalog.endpoints.take(1))
        var calls = 0
        Selector.firstSweep(single, 0, { true }) { _, endpoint, _, _ ->
            assertEquals(0, endpoint)
            calls++
            null
        }
        assertEquals(single.size, calls)
    }

    @Test fun cancelledScanNeverReturnsAPartialWinner() {
        var attempts = 0
        assertNull(Selector.firstSweep(catalog, 0, { attempts < 2 }) { _, _, _, _ ->
            attempts++
            42
        })
        assertEquals(2, attempts)
        assertNull(Selector.firstSweep(catalog, 0, { false }) { _, _, _, _ -> error("already stopped") })
    }

    private val shared = Strategies.parse(java.io.File("../../windows/app/config/strategies.json").readText())

    @Test fun onlyPaddingEightInitiallyWorksButEveryOtherProfileGetsAFullComparison() {
        val padding = shared.profiles.indexOfFirst { it.jc == 8 }
        assertTrue(padding >= 0)
        val saved = 3
        val full = mutableListOf<Int>()
        val candidates = Selector.bestSweep(shared, 0, saved, { true }) { profile, endpoint, budget, progress ->
            assertEquals(saved, endpoint)
            assertEquals(0, progress.third)
            when {
                profile == padding -> 88
                budget == WarpProbe.CONNECT_BUDGET_MS -> {
                    full.add(profile)
                    72
                }
                else -> null
            }
        }
        assertEquals(shared.profiles.indices.filterNot { it == padding }, full)
        assertEquals(shared.size, candidates!!.size)
        assertTrue(candidates.all { it.endpoint == saved })
    }

    @Test fun allDownSearchCoversPoolAndSpreadsLongRetriesBeforeGivingUp() {
        val quick = mutableListOf<Int>()
        val full = mutableListOf<Int>()
        val candidates = Selector.bestSweep(shared, 2, 1, { true }) { _, endpoint, budget, progress ->
            assertEquals(0, progress.third)
            if (budget == WarpProbe.CONNECT_BUDGET_MS) full.add(endpoint) else quick.add(endpoint)
            null
        }
        assertEquals(emptyList<Selector.Candidate>(), candidates)
        assertEquals(shared.size + shared.endpoints.size - 1, quick.size)
        assertEquals(shared.endpoints.indices.toSet(), quick.toSet())
        assertEquals(shared.size, full.distinct().size)
        assertTrue(full.map { shared.endpoints[it].substringAfterLast(':') }.distinct().size >= 3)
        assertEquals(3, shared.endpointSpread(0).take(3).map { shared.endpoints[it].substringAfterLast(':') }.distinct().size)
    }

    @Test fun lateHitReachesAllProfilesAndCancellationDiscardsPendingSelection() {
        val last = shared.endpointSpread(0).last()
        val attempts = mutableListOf<Int>()
        val result = Selector.bestSweep(shared, 0, 0, { true }) { profile, endpoint, _, _ ->
            if (endpoint == last) { attempts.add(profile); 55 } else null
        }
        assertEquals(shared.size, result!!.size)
        assertEquals(shared.profiles.indices.toSet(), attempts.toSet())
        var calls = 0
        assertNull(Selector.bestSweep(shared, 0, 0, { calls < 2 }) { _, _, _, _ -> calls++; 50 })
        assertEquals(2, calls)
    }

    @Test fun oneConfirmedEndpointDoesNotMaskOtherWorkingAddresses() {
        val result = Selector.bestSweep(shared, 0, 0, { true }) { profile, endpoint, _, _ ->
            if (profile == 0 || endpoint != 0) 48 else null
        }
        assertEquals(shared.size, result!!.size)
        assertTrue(result.filterNot { it.profile == 0 }.all { it.endpoint != 0 })
    }
}
