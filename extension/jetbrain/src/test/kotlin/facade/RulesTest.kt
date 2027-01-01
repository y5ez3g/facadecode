package facade

import org.junit.Assert.assertEquals
import org.junit.Test
import java.io.File

/** The rules in docs/extension/spec/jetbrains.md and the code that they name agree in both directions. */
class RulesTest {
    private val rules = File("../../docs/extension/spec/jetbrains.md").readLines().filter { it.startsWith("| JB-") }
        .map { row -> row.trim('|', ' ').split(" | ") }
    private val files = (File("src").walkTopDown() + File(".").listFiles()!! + File("../../.github/workflows").listFiles()!!)
        .filter { it.isFile }.toList()

    // As in ci/check_docs.py, which reads the code of the other products: each one's prefixes, and an ID is defined where
    // it starts a table row or a list item of its documents.
    private val products = mapOf(
        "framework" to "OVR|START|MSG|TERM|NET|LIFE|SEC|SHELL|MCP|DAPI|KAPI|STORE|SET|ARCH|ENG|REL",
        "extension" to "EXT|VIEW|PICK|AGENT|TAB|WIN|CMD|DATA|CALL|ISL|DEV"
    )

    @Test fun `JB-21 code and tests cite defined rules, and each JB rule is defined once`() {
        val own = rules.map { it.first() }
        assertEquals(own.distinct(), own)
        val defined = own + products.flatMap { (product, prefixes) ->
            val definition = Regex("""(?m)^\s*(?:\||[-*+]\s|\d+[.)]\s)\s*[*_`]*((?:$prefixes)-\d+)\b(?!\.\d)""")
            File("../../docs/$product").walkTopDown().filter { it.extension == "md" }
                .flatMap { page -> definition.findAll(page.readText()).map { it.groupValues[1] } }
        }
        val citation = Regex("""\b(?:JB|${products.values.joinToString("|")})-\d+\b(?!\.\d)""")
        assertEquals(emptyList<String>(), files.filter { it.extension in setOf("kt", "kts", "mjs", "xml", "yml") }
            .flatMap { file -> citation.findAll(file.readText()).map { it.value }.filter { it !in defined }.map { "$file $it" } })
    }

    private fun holds(line: String, parts: List<String>): Boolean {
        var from = 0
        return parts.all { part -> line.indexOf(part, from).also { from = it + part.length } >= 0 }
    }

    // A name follows its file. A title follows its own, starts with … and can leave out more in the same way.
    @Test fun `JB-21 every rule names code and a check that exist`() {
        val missing = mutableListOf<String>()
        for ((id, _, code, check) in rules) {
            for (cell in listOf(code, check)) {
                var file: File? = null
                for (name in Regex("`([^`]+)`").findAll(cell).map { it.groupValues[1] }) {
                    val text = file?.readText().orEmpty()
                    val named = files.filter { it.invariantSeparatorsPath.endsWith("/$name") }
                    if (name.startsWith("…")) {
                        if (text.lineSequence().none { holds(it, name.split('…')) }) missing.add("$id ${file?.name} $name")
                    } else if (named.isNotEmpty()) {
                        file = named.first()
                        if (named.size > 1) missing.add("$id $name is ${named.size} files")
                    } else if (!Regex("""\b${Regex.escape(name.substringAfterLast('.'))}\b""").containsMatchIn(text)) {
                        missing.add("$id ${file?.name} $name")
                    }
                }
                if (file == null && !cell.startsWith("Manual. ")) missing.add("$id names no file in: $cell")
            }
        }
        assertEquals(emptyList<String>(), missing)
    }
}
