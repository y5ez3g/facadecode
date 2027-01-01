package facade.launch

import facade.framework.CliRecord
import facade.framework.Folder
import facade.framework.LaunchCalls
import facade.framework.Link
import facade.framework.LocationKind
import facade.framework.StartRequest
import facade.shared.Log
import facade.shared.Notice
import facade.shared.Notices
import facade.shared.Post
import facade.shared.Words
import java.nio.file.Files
import java.nio.file.Path
import java.util.concurrent.Executor

/** The CLIs that can start in the draft's folder, for the revision they were read at. */
internal data class CliList(val revision: Int, val clis: List<CliRecord>, val problem: String = "", val offerSettings: Boolean = false)

// JB-15. What New Agent decides, without its controls: where to start, what can start there and when.
internal class Launcher(
    private val link: Link<LaunchCalls>,
    private val catalog: Catalog,
    private val locations: Locations,
    private val home: String,
    private val background: Executor,
    private val post: Post,
    private val words: Words,
    private val notices: Notices,
    private val log: Log,
    private val editSettings: () -> Unit,
    private val launch: (request: StartRequest, cli: String) -> Unit
) {
    /** The problems of facade.json that the person has been told about. */
    private val told = mutableSetOf<String>()

    /** The folder that the person named, else the project while its directory exists, else the home folder. */
    fun draft(here: Folder?, ready: (LaunchDraft) -> Unit) {
        // A worktree can have been created in a terminal since the last look.
        locations.refreshProject()
        if (here != null) return ready(LaunchDraft(catalog.resolve(here)))
        val roots = catalog.roots
        background.execute {
            val path = roots.firstOrNull { runCatching { Files.isDirectory(Path.of(it)) }.getOrDefault(false) } ?: home
            post.run { ready(LaunchDraft(catalog.resolve(Folder(catalog.local, path)))) }
        }
    }

    /** Lists the CLIs for the current location. The answer for a location that the person has left is dropped. */
    fun clis(draft: LaunchDraft, show: (CliList) -> Unit) {
        val folder = draft.folder
        val revision = draft.revision
        val local = folder.machine == catalog.local
        fun answer(clis: List<CliRecord>, problem: String = "") {
            if (revision == draft.revision) show(CliList(revision, clis, problem, offerSettings = local && problem.isNotEmpty()))
        }
        val machine = catalog.machineName(folder.machine, words)
        link.ask({ it.clis(folder) }, { failure ->
            log.write("Facade Framework could not list the CLIs for ${folder.path} on $machine: ${failure.text}")
            // PICK-20. Name what to change: the folder, or only another attempt.
            if (!local) answer(emptyList(), words.t("Facade Code could not load the CLI list on {0}. Run New Agent to try again.", machine))
            else background.execute {
                val readable = runCatching { Files.isReadable(Path.of(folder.path)) }.getOrDefault(false)
                post.run {
                    answer(emptyList(), if (readable) words.t("Facade Code could not load the CLI list on this machine. Run New Agent to try again.")
                        else words.t("Facade Code could not read the selected folder. Select Location to choose another folder."))
                }
            }
        }, repeat = true) { found ->
            val clis = found.clis.filter { it.available }
            // JB-34, PICK-20. Say once why a configured CLI is missing here. Another machine's file cannot be opened.
            if (local) (found.clis.map { it.problem } + found.problem).filter { it.isNotEmpty() && told.add(it) }.forEach {
                notices.show(Notice(words.t("Invalid CLI settings in facade.json"), it, level = Notice.Level.WARNING,
                    actions = listOf(Notice.Action(words.t("Edit in facade.json"), editSettings))))
            }
            answer(clis, when {
                clis.isNotEmpty() -> ""
                local -> words.t("No CLIs are available on this machine. Install or configure a CLI to start an agent.")
                else -> words.t("No CLIs are available on {0}. Install or configure a CLI on that machine.", machine)
            })
        }
    }

    fun start(draft: LaunchDraft, list: CliList, cli: CliRecord, name: String) {
        if (cli.available && cli in list.clis) draft.submit(list.revision, cli.id, name)?.let { launch(it, cli.name) }
    }

    /** Reads a folder that the person entered. A repository can also start in a new worktree. */
    fun inspect(folder: Folder, failed: (String) -> Unit, done: (repository: Boolean) -> Unit) =
        link.ask({ it.locations(folder.machine, listOf(folder.path)) }, {
            failed(words.t("Facade Code could not read the selected folder: {0}.", it.clause))
        }, repeat = true) { rows ->
            catalog.remember(rows)
            done(rows.any { it.kind != LocationKind.FOLDER })
        }
}
