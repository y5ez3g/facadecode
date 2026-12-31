package facade.shared

import com.google.gson.JsonParser
import facade.framework.Failure
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.awt.Font
import java.awt.image.BufferedImage
import java.io.File
import java.util.Locale

class WordsTest {
    @Test fun `DEV-18 JB-22 literal messages come from a catalog in every supported language`() {
        // A sentence can also reach the catalog as an argument, so that every complete sentence counts.
        val calls = Regex("""\bt\(\s*"([^"$]+)"|\bcommand\("([^"$]+)"\)|"([A-Z{][^"$]* [^"$]*[.…?])"""")
        val sources = File("src/main/kotlin").walkTopDown().filter { it.extension == "kt" }.toList()
        val keys = sources.flatMap { file ->
            calls.findAll(file.readText()).map { match ->
                val (_, message, command, sentence) = match.groupValues
                if (command.isEmpty()) message + sentence else "command.$command"
            }
        }.toSet()
        val actions = Failure.Action.entries.flatMap { listOf(it.heading, it.sentence) }
        assertTrue("Filter Agents" in keys)
        val catalogs = File("../l10n").listFiles()!!.filter { it.name.startsWith("bundle.l10n.") }
        for (catalog in catalogs) {
            val name = catalog.name
            fun read(path: String) = javaClass.getResourceAsStream("/l10n/$path")!!.bufferedReader().use {
                JsonParser.parseReader(it).asJsonObject.keySet()
            }
            val available = read(name) + read(name.replace("bundle.l10n.", "package.nls."))
            assertEquals(name, emptySet<String>(), (keys + actions) - available)
        }
    }

    @Test fun `JB-112 the home explanation includes when the change takes effect`() {
        val home = Words(Locale.ENGLISH).homeDescription()
        assertTrue(home, home.endsWith("Changes take effect when you reopen the project."))
        assertTrue("FACADE_HOME" in home && "~/.facade" in home)
    }

    @Test fun `JB-60 project close options fit the narrow settings page in all languages`() {
        val g = BufferedImage(1, 1, BufferedImage.TYPE_INT_RGB).createGraphics()
        try {
            val choices = listOf("workspaceanddescendants", "workspace", "auto", "none")
            for (language in listOf("en", "de", "es", "fr", "ja", "ko", "pl", "pt-BR", "ru", "tr", "zh-CN", "zh-TW")) {
                val words = Words(Locale.forLanguageTag(language))
                for (scale in listOf(1f, 1.5f)) {
                    val metrics = g.getFontMetrics(Font(Font.DIALOG, Font.PLAIN, 13).deriveFont(13f * scale))
                    // Leave room for both insets and the native arrow.
                    for (label in choices.map(words::stopOnClose)) {
                        val width = metrics.stringWidth(label)
                        assertTrue("$language $scale $width $label", width <= (480 - 40) * scale)
                    }
                }
            }
        } finally {
            g.dispose()
        }
    }

    @Test fun `JB-25 JB-31 the project close options use the IDE terminology in every locale`() {
        val keys = listOf("workspaceanddescendants", "workspace", "auto", "none")
        for (language in listOf("en", "de", "es", "fr", "ja", "ko", "pl", "pt-BR", "ru", "tr", "zh-CN", "zh-TW")) {
            val words = Words(Locale.forLanguageTag(language))
            val options = keys.map(words::stopOnClose)
            assertTrue(language, options.none(String::isBlank))
            assertEquals(language, 4, options.toSet().size)
            if (language != "en") assertTrue(language, words.t("When a project closes") != "When a project closes")
        }
        assertEquals("Stop project agents only", Words(Locale.ENGLISH).stopOnClose("workspace"))
        assertEquals("仅停止项目中的 Agent", Words(Locale.SIMPLIFIED_CHINESE).stopOnClose("workspace"))
    }

    @Test fun `JB-6 JB-10 JB-15 generated resources keep local command names and formatted messages`() {
        val words = Words(Locale.SIMPLIFIED_CHINESE)
        assertEquals("上移分组", words.command("moveGroupUp"))
        assertEquals("下移分组", words.command("moveGroupDown"))
        assertEquals("批量停止 Agent", words.command("stopProjectAgents"))
        assertEquals("停止并取消固定 Agent", words.command("stopPinnedAgents"))
        assertEquals("搜索 CLI", words.t("Search CLIs"))
        assertEquals("12分钟前", words.t("{0}m", "12"))
        val english = Words(Locale.ENGLISH)
        assertEquals("Move Group Up", english.command("moveGroupUp"))
        assertEquals("Move Group Down", english.command("moveGroupDown"))
        assertEquals("Stop Agents", english.command("stopProjectAgents"))
        assertEquals("Stop and Unpin Agents", english.command("stopPinnedAgents"))
    }
}
