package facade.launch

import facade.framework.Failure
import facade.framework.LaunchCalls
import facade.framework.Link
import facade.shared.Notice
import facade.shared.Notices
import facade.shared.Words
import java.nio.file.Path

/** Opens a local file in an editor tab and answers whether it was there. */
internal fun interface FileOpener {
    fun open(path: Path, done: (Boolean) -> Unit)
}

internal class SettingsFile(
    private val link: Link<LaunchCalls>,
    private val files: FileOpener,
    private val words: Words,
    private val notices: Notices
) {
    fun open() = link.ask({ it.settingsFile() }, ::failed, repeat = true) { name ->
        fun missing() = notices.show(Notice(words.t("Could not find facade.json"),
            words.t("Open the file manually from your Facade Code data folder."),
            words.t("Facade Code could not find the path to facade.json. Open the file manually from your Facade Code data folder.")))
        val path = Path.of(name)
        if (!path.isAbsolute) missing()
        else files.open(path) { found ->
            // SET-2. Framework writes the initial template on its first settings read.
            if (!found) link.ask({ it.writeSettings() }, ::failed, repeat = true) { files.open(path) { if (!it) missing() } }
        }
    }

    private fun failed(failure: Failure) = notices.show(Notice(words.t("Could not open {0}", "facade.json"),
        words.reason(failure.text, failure.next),
        words.t("Facade Code could not open facade.json: {0}. Fix the reported problem and try again.", failure.clause)))
}
