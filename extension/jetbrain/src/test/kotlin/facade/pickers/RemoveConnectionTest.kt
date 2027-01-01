package facade.pickers

import facade.shared.Words
import org.junit.Assert.*
import org.junit.Test
import java.util.Locale

class RemoveConnectionTest {
    @Test fun `JB-28 JB-117 PICK-52 only explicit answers remove a route with the requested scope`() {
        val dialog = RemoveConnection(Words(Locale.ENGLISH), "Work", "Cancel")
        assertEquals("Remove the connection to Work?", dialog.title)
        assertEquals("Remove Connection deletes this machine’s saved connection to Work. " +
            "Remove Both Connections also asks Work to remove its connection to this machine. Agents on Work keep running.",
            dialog.message)
        assertEquals(false, dialog.both(dialog.buttons.indexOf("Remove Connection")))
        assertEquals(true, dialog.both(dialog.buttons.indexOf("Remove Both Connections")))
        assertEquals("Cancel", dialog.buttons[dialog.cancel])
        assertNull(dialog.both(dialog.cancel))
        assertNull(dialog.both(-1))
        for (tag in listOf("en", "de", "es", "fr", "ja", "ko", "pl", "pt-BR", "ru", "tr", "zh-CN", "zh-TW")) {
            val translated = RemoveConnection(Words(Locale.forLanguageTag(tag)), "Work", "Cancel")
            val body = translated.message
            assertEquals(tag, tag == "en", body == dialog.message)
            assertFalse(tag, "SSH" in body || '\n' in body)
            assertEquals(tag, 3, body.windowed(4).count { it == "Work" })
            assertTrue(tag, translated.buttons.take(2).all { it in body })
        }
    }
}
