package facade.shared

import com.google.gson.JsonObject
import com.google.gson.JsonParser
import java.util.Locale

// DEV-18. Every text a person reads, in the IDE's language, from the catalogs shared with VS Code and compact/strings.json.
internal class Words(val locale: Locale) {
    private val suffix = when (locale.language) {
        "zh" -> if (locale.country in listOf("TW", "HK") || locale.script == "Hant") "zh-tw" else "zh-cn"
        "pt" -> "pt-br"
        else -> locale.language
    }
    private val translations = load("bundle.l10n")
    private val commands = load("package.nls")

    private fun load(name: String) = read("$name.$suffix.json") ?: requireNotNull(read("$name.json")) { name }
    private fun read(file: String): JsonObject? = Words::class.java.getResourceAsStream("/l10n/$file")
        ?.bufferedReader()?.use { JsonParser.parseReader(it).asJsonObject }
    private fun JsonObject.word(key: String) = get(key)?.takeIf { it.isJsonPrimitive }?.asString.orEmpty()

    // JB-112. An open project keeps its current Facade home until it reopens.
    fun homeDescription() = t("{0} {1}", commands.word("config.home").substringBefore("\n\n").replace("`", ""),
        t("Changes take effect when you reopen the project."))
    fun homePattern() = commands.word("config.home.pattern")
    fun stopOnClose(choice: String) = commands.word("config.stopOnClose.$choice")
    fun cliName(id: String) = commands.word("config.$id.title").ifBlank { id }
    fun command(id: String) = commands.word("command.$id")
    fun t(key: String, vararg args: String) = translations.word(key).ifEmpty { key }
        .replace(PLACEHOLDER) { args.getOrNull(it.groupValues[1].toInt()) ?: it.value }

    // JB-34. A service can return a clause or a complete sentence, with or without a recovery command.
    fun reason(text: String, next: String = ""): String {
        val message = text.trim()
        val sentence = when {
            message.isEmpty() || message == t("no error details were provided") -> t("No error details were provided.")
            message.last() in ".!?…。！？" -> message
            else -> t("{0}.", message)
        }
        return if (next.isBlank()) sentence else t("{0} {1}", sentence, next)
    }

    private companion object {
        val PLACEHOLDER = Regex("\\{(\\d+)}")
    }
}
