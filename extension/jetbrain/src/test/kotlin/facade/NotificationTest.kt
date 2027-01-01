package facade

import org.junit.Assert.*
import org.junit.Test
import java.util.Locale

class NotificationTest {
    @Test fun `JB-52 EXT-10 a long reason leaves the final instruction intact`() {
        val reason = "🐞".repeat(1100)
        val action = "Select Edit in facade.json to fix the problem."
        val text = notificationText("Could not start Ada: $reason.\n$action", Locale.ENGLISH)
        assertTrue(text.startsWith("Could not start Ada: 🐞"))
        assertTrue(text.endsWith("… $action"))
        assertEquals(300, text.codePointCount(0, text.length))
        val command = "Run 'facade start --config ./facade.json' in a terminal."
        assertTrue(notificationText("Failed: $reason. $command", Locale.ENGLISH).endsWith("… $command"))
        val chinese = notificationText("连接失败：$reason。请查看日志。", Locale.SIMPLIFIED_CHINESE)
        assertTrue(chinese.endsWith("…请查看日志。"))
        assertEquals(300, chinese.codePointCount(0, chinese.length))
    }

    @Test fun `JB-52 EXT-10 notices fit on one line without splitting characters`() {
        assertEquals("Check A & B.", notificationText("  Check\r\nA \t&   B. ", Locale.ENGLISH))
        val line = "🧪".repeat(300)
        assertEquals(line, notificationText(line, Locale.ENGLISH))
        val prefix = "a".repeat(298)
        for (glyph in listOf("e\u0301", "👍🏽", "👩\u200d💻")) {
            assertEquals("$prefix…", notificationText(prefix + glyph + "more", Locale.ENGLISH))
        }
    }
}
