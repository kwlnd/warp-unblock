package dev.warpunblock

import androidx.compose.ui.text.input.TextFieldValue
import org.junit.Assert.*
import org.junit.Test

class ListsPageTest {
    @Test fun searchUsesEditorOffsetsAfterUnicodeComments() {
        val text = "# Сайты 🌍\nEXAMPLE.com\nexample.org"
        assertEquals(listOf(text.indexOf("EXAMPLE"), text.indexOf("example")), domainMatches(text, "Example"))
        assertTrue(domainMatches(text, "").isEmpty())
        assertEquals(listOf(0, 2), domainMatches("aaaaa", "aa"))
    }

    @Test fun sortPreservesSectionsAndTrailingNewline() {
        val text = "z.com\nA.com\n  # note\nd.com\nc.com\n\nz.org\n"
        assertEquals("A.com\nz.com\n  # note\nc.com\nd.com\n\nz.org\n", sortDomains(text))
        assertEquals("", sortDomains(""))
        assertEquals("a.com\nb.com", sortDomains("b.com\na.com"))
    }

    @Test fun undoRestoresAllListsAndClearsValidationError() {
        val editor = ListsEditor()
        val saved = listOf("warp.test", "direct.test", "region.test")
        editor.reset(saved)
        editor.drafts[0] = TextFieldValue("new.test")
        editor.tab = 2
        editor.drafts[2] = TextFieldValue("invalid")
        editor.error = "invalid"
        assertTrue(editor.changed)
        editor.reset()
        assertFalse(editor.changed)
        assertEquals(saved, editor.drafts.map { it.text })
        assertNull(editor.error)
        assertEquals(2, editor.tab)
    }
}
