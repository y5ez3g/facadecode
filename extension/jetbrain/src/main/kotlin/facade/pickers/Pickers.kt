package facade.pickers

import com.intellij.CommonBundle
import com.intellij.openapi.ui.Messages
import com.intellij.util.execution.ParametersListUtil
import com.intellij.util.ui.UIUtil
import facade.framework.Folder
import facade.launch.Catalog
import facade.launch.Launcher
import facade.launch.MachineRow
import facade.launch.Machines
import facade.launch.Repository
import facade.launch.SettingsFile
import facade.launch.machineRows
import facade.panel.model.FilterDraft
import facade.panel.model.PanelModel
import facade.panel.model.filterRows
import facade.panel.model.resumeRows
import facade.shared.Words
import facade.terminal.Icons
import facade.workspace.FilterMode
import facade.workspace.ResumeResults
import facade.workspace.ResumeSearch
import facade.workspace.ViewPreferences
import facade.workspace.Workspace

// JB-2, JB-15. What each picker lists. A choice names its target by reference and hands it to its owner.
internal class Pickers(
    popups: Popups,
    private val words: Words,
    private val model: PanelModel,
    private val preferences: ViewPreferences,
    private val catalog: Catalog,
    private val workspace: Workspace,
    private val saved: ResumeSearch,
    private val launcher: Launcher,
    private val machines: Machines,
    private val settings: SettingsFile,
    /** The icon that a person chose for a CLI, read again as New Agent opens. */
    private val icon: (cli: String) -> String,
    private val refreshIcons: () -> Unit,
    private val changed: () -> Unit
) {
    private val project = popups.project

    private fun cliIcon(cli: String) = Icons.panel(icon(cli), UIUtil.getLabelForeground().red > 180)
    private fun folderDetail(folder: Folder) =
        if (folder.machine == catalog.local) folder.name else folder.name + " · " + catalog.machineName(folder.machine, words)

    // JB-10, JB-17. The draft keeps every check while a search or a late checkout changes the rows.
    fun filter(picker: Picker) {
        val draft = FilterDraft(preferences, catalog)
        val order = preferences.folderOrder.toList()
        val view = AgentPicker(words, words.t("Filter Agents"), PickerKind.FILTER)
        view.placeholder(words.t("Search folders"))
        // JB-10, PICK-6, PICK-7. Snapshot the runs, not just the current (possibly filtered) panel.
        val running = model.runningFolders()
        val used = model.usedFolders(running)
        val auto = model.openingAuto()
        fun scope(mode: FilterMode, name: String, description: String, count: Int) =
            Choice(mode, words.t(name), words.t(description), count = count, preferred = draft.mode == mode,
                checked = { draft.mode == mode }) { draft.toggle(mode) }
        fun rows() = listOf(
            scope(FilterMode.ALL, "All", "Agents on all reachable machines", running.size),
            scope(FilterMode.AUTO, "Auto", "Agents in this project or pinned here", auto())
        ) + filterRows(catalog, used, words, order, running).map { row ->
            Choice(row.repository, row.label.name, row.label.context, location = row.label, folder = row.repository.main,
                group = row.group, count = row.count, search = row.search,
                preferred = row.repository in draft.repositories,
                checked = { row.repository in draft.repositories }) { draft.toggle(row.repository) }
        }
        view.results(rows())
        picker.locationsChanged = {
            draft.refresh()
            view.update(rows()) { id -> if (id is Repository) catalog.repository(id.main) else id }
        }
        picker.centered(view) {
            draft.apply()
            changed()
        }
    }

    /** Everything that can be resumed, or only what was in one folder and its checkouts. */
    fun resume(picker: Picker, here: Folder? = null) {
        val view = AgentPicker(words, words.t("Resume Agent") + here?.let { " · " + folderDetail(it) }.orEmpty(),
            PickerKind.RESUME)
        view.placeholder(words.t("Search agents and sessions"))
        view.loading()
        view.whenReady { picker.centered(view) }
        val empty = words.t(if (here == null)
            "No agents or saved sessions are available to resume. Use New Agent to start one."
            else "No agents or saved sessions to resume here.")
        fun show(found: ResumeResults) {
            if (!picker.current) return
            val rows = resumeRows(found.items, catalog, words) { words.cliName(Icons.cliKey(it)) }.map { row ->
                val target = row.candidate.target
                Choice(target, row.title, row.detail, cliIcon(row.candidate.cli), row.time, search = row.search,
                    folder = row.candidate.folder, group = row.group,
                    pathIcon = catalog.place(catalog.resolve(row.candidate.folder)).icon) { workspace.resume(target, row.title) }
            }
            view.results(rows, empty, waiting = found.waiting, problem = found.problem?.let {
                words.t("Facade Code could not load agents or saved sessions: {0}. Use Resume Agent to try again.", it)
            })
        }
        if (here == null) saved.everywhere(catalog.local, catalog.reachable, ::show) else saved.here(here, ::show)
    }

    fun newAgent(picker: Picker, here: Folder? = null) {
        refreshIcons()
        launcher.draft(here) { draft ->
            if (!picker.current) return@draft
            val launch = NewAgent(picker, launcher, draft, catalog, model, preferences.folderOrder.toList(), project, words, ::cliIcon, settings::open)
            picker.locationsChanged = launch::locationsChanged
            launch.view.whenReady { picker.centered(launch.view) }
            launch.load()
        }
    }

    fun settings() = settings.open()

    // JB-28. Menu actions operate on the same machine identity even if the catalog changes.
    fun machines(picker: Picker) = machines.list { rows ->
        if (!picker.current) return@list
        val title = words.t("Manage Machines")
        lateinit var view: MachinePicker
        view = MachinePicker(title, rows, catalog.local, words, add = {
            picker.edit(PickerForm.addMachine(words)) { text ->
                picker.close()
                machines.add(ParametersListUtil.parse(text))
            }
        }) { machine ->
            view.menu { owner, corner, closed -> picker.menu(owner, corner, choices(picker, machine), closed) }
        }
        picker.locationsChanged = { if (picker.current) view.update(catalog.machineRows(words)) }
        picker.machines(title, view)
    }

    private fun choices(picker: Picker, machine: MachineRow) = buildList {
        if (machine.signIn != null) add(Row(words.t("Sign In...").replace("...", "…")) {
            picker.close()
            machines.signIn(machine)
        })
        add(Row(words.t("Rename...").replace("...", "…")) {
            picker.edit(PickerForm.renameMachine(words, machine.name)) { value ->
                machines.rename(machine, value)
            }
        })
        if (machine.saved) add(Row(words.t("Remove...").replace("...", "…"), separator = true) {
            val dialog = RemoveConnection(words, machine.name, CommonBundle.getCancelButtonText())
            val choice = Messages.showDialog(project, dialog.message, dialog.title, dialog.buttons,
                dialog.cancel, Messages.getWarningIcon())
            if (picker.current) dialog.both(choice)?.let { machines.remove(machine, it) }
        })
    }
}

// JB-28, JB-117, PICK-52. Escape and Cancel leave both directions alone. Only an explicit choice has a scope.
internal class RemoveConnection(words: Words, name: String, cancelText: String) {
    val title = words.t("Remove the connection to {0}?", name)
    val message = words.t(
        "Remove Connection deletes this machine’s saved connection to {0}. Remove Both Connections also asks {0} to remove its connection to this machine. Agents on {0} keep running.", name)
    val buttons = arrayOf(words.t("Remove Connection"), words.t("Remove Both Connections"), cancelText)
    val cancel = buttons.lastIndex

    fun both(choice: Int): Boolean? = when (choice) {
        0 -> false
        1 -> true
        else -> null
    }
}
