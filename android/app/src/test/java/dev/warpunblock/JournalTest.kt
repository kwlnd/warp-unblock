package dev.warpunblock

import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class JournalTest {
    @get:Rule val folder = TemporaryFolder()

    @Test fun applicationEventsKeepModuleAndMostRecentHistory() {
        val previous = AppState.logs.value
        try {
            AppState.logs.value = emptyList()
            for (i in 0..AppState.LOG_LIMIT) AppState.log("vpn", "Event $i")
            assertEquals(AppState.LOG_LIMIT, AppState.logs.value.size)
            assertEquals("[vpn] Event 1", AppState.logs.value.first())
            assertEquals("[vpn] Event ${AppState.LOG_LIMIT}", AppState.logs.value.last())
        } finally {
            AppState.logs.value = previous
        }
    }

    @Test fun previewShowsLatest25InTheSameOrderAsExpanded() {
        val lines = (1..80).map { "[warp] result $it" }
        val preview = logView(lines, false)
        assertEquals(lines.takeLast(25).reversed(), preview.lines())
        assertEquals(lines.reversed(), logView(lines, true).lines())
        assertEquals("", logView(emptyList(), false))
    }

    @Test fun pagesPreserveLineBoundariesWithUtf8AndCrlf() {
        val file = folder.newFile()
        val lines = (1..550).map { "сообщение $it " + "x".repeat(240) }
        for (ending in listOf("", "\r\n")) {
            file.writeText(lines.joinToString("\r\n") + ending)
            val last = readLogChunk(file)
            assertEquals(lines.takeLast(200), last.lines)
            val previous = readLogChunk(file, last.start)
            val first = readLogChunk(file, previous.start)
            assertEquals(0L, first.start)
            assertEquals(lines, first.lines + previous.lines + last.lines)
        }
    }

    @Test fun shortLinesDoNotRepeatAcrossPageBoundaries() {
        val file = folder.newFile()
        file.writeText("a\nb\nc\nd\ne\n")
        val page = readLogChunk(file, limit = 3)
        assertEquals(listOf("c", "d", "e"), page.lines)
        assertEquals(listOf("a", "b"), readLogChunk(file, page.start, limit = 3).lines)
        file.writeText("")
        assertEquals(LogChunk(), readLogChunk(file, page.start))
    }

    @Test fun sensitiveDataIsNeverIncludedInTheDisplayedOrCopiedOutput() {
        val file = folder.newFile()
        file.writeText("lookup example.com\nvless://secret@host\nprivate-key: secret\nGET https://example.com/api?token=secret\n")
        val output = logView(readLogChunk(file).lines, true)
        assertFalse(output.contains("secret"))
        assertTrue(output.contains("lookup example.com"))
    }
}
