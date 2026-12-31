package facade.panel

import com.intellij.openapi.ui.Messages
import facade.framework.AgentRecord
import facade.framework.AgentRun
import facade.framework.Folder
import facade.panel.model.AgentRow
import facade.panel.model.Heading
import facade.panel.model.PanelModel
import facade.panel.model.PanelRow
import facade.pickers.Picker
import facade.pickers.PickerForm
import facade.pickers.Pickers
import facade.pickers.Popups
import facade.pickers.Row
import facade.shared.Words
import facade.workspace.AgentsView
import facade.workspace.FilterMode
import facade.workspace.ViewPreferences
import facade.workspace.Workspace
import java.awt.Component
import java.awt.Point
import javax.swing.JComponent

// JB-38. A stale tab or selected row must never redirect a destructive action to another run.
internal fun AgentsView.target(command: String, editorKey: String?, selection: PanelRow?): AgentRecord? {
    val agent = if (editorKey != null) find(editorKey) else (selection as? AgentRow)?.run?.let(::find)
    agent ?: return null
    return when (command) {
        "pinAgent" -> agent.takeUnless { it.key in pins }
        "unpinAgent" -> agent.takeIf { it.key in pins }
        "stopAgent", "renameAgent", "showAgentDetails" -> agent
        else -> null
    }
}

// JB-6. Pinned has no location or position among folders.
internal fun groupMenu(words: Words, pinned: Boolean, stop: () -> Unit, folder: MutableList<Row>.() -> Unit): List<Row> =
    buildList {
        if (pinned) add(Row(words.command("stopPinnedAgents"), run = stop))
        else {
            folder()
            add(Row(words.command("stopProjectAgents"), separator = true, run = stop))
        }
    }

// JB-2, CMD-1. The commands of the title, Find Action and the rows. A menu can outlive what it was
// opened on, so each choice finds its agent or folder again before it acts.
internal class Commands(
    private val popups: Popups,
    private val words: Words,
    private val panel: Panel,
    private val agents: AgentsView,
    private val model: PanelModel,
    private val preferences: ViewPreferences,
    private val workspace: Workspace,
    private val pickers: Pickers,
    private val reveal: (AgentRun) -> Unit,
    private val changed: () -> Unit
) : PanelActions {
    init {
        panel.component.putClientProperty(Commands::class.java, this)
    }

    // JB-37. Pickers need the first snapshot. Calls made from a picker have their own service timeout.
    override fun execute(command: String, button: Component?) {
        if (!agents.online) {
            panel.waitFor(command)
            return
        }
        val picker = popups.begin(button)
        when (command) {
            "newAgent" -> pickers.newAgent(picker)
            "resumeAgent" -> pickers.resume(picker)
            "filter" -> pickers.filter(picker)
            "manageMachines" -> pickers.machines(picker)
            "openSettingsFile" -> pickers.settings()
        }
    }

    fun connected() {
        panel.takeWaiting()?.let { execute(it) }
    }

    override fun closePicker() = popups.close()

    // JB-4. Do not change the visible fold if the project could not remember it.
    override fun saveFolded(keys: Set<String>): Boolean = try {
        preferences.saveFolded(keys)
        true
    } catch (error: Exception) {
        val reason = error.message?.takeIf { it.isNotBlank() } ?: words.t("no error details were provided")
        Messages.showErrorDialog(popups.project, words.t("Error: {0}", reason), "Facade Code")
        false
    }

    override fun showAll() {
        preferences.saveFilter(FilterMode.ALL, emptyList())
        changed()
    }

    private fun shown(run: AgentRun) = model.visible().find { it.run == run }

    override fun activate(row: AgentRow) {
        shown(row.run)?.let { reveal(it.run) }
    }

    override fun rename(row: AgentRow) {
        shown(row.run)?.let { rename(popups.begin(), it) }
    }

    // JB-13. The name opens away from its row. The highlight shows which of two equal names it is.
    private fun rename(picker: Picker, agent: AgentRecord, editor: JComponent? = null) =
        picker.edit(PickerForm.renameAgent(words, agent.display),
            panel.hold(agent.key), editor = editor) { workspace.rename(agent.run, it) }

    override fun menu(row: PanelRow, anchor: Point) {
        val picker = popups.begin(point = anchor)
        val menu = when (row) {
            is Heading -> groupMenu(picker, row.key)
            is AgentRow -> if (shown(row.run) == null) emptyList() else agentMenu(picker, row.run)
        }
        picker.pick(null, menu, panel::menuClosed)
    }

    // JB-6, JB-65. Use the same labels as the header, with a single ellipsis for a follow-up picker.
    private fun itemTitle(command: String) = words.command(command).replace("...", "…")

    // JB-64. Capture the runs at opening and read the same group again when the person chooses Stop.
    private fun groupMenu(picker: Picker, key: String): List<Row> {
        val opened = model.shownRuns(key)
        if (opened.isEmpty()) return emptyList()
        val pinned = key == Heading.PINNED
        return groupMenu(words, pinned, { workspace.stopShown(opened, model.shownRuns(key), pinned) }) {
            val (up, down) = model.moves(key)
            fun item(command: String, separator: Boolean = false, action: (Folder) -> Unit) =
                add(Row(itemTitle(command), separator = separator) {
                    model.currentGroup(key)?.repository?.let { action(it.main) }
                })
            fun move(delta: Int) {
                model.moveGroup(key, delta)
                changed()
            }
            item("newAgent") { pickers.newAgent(picker, it) }
            item("resumeAgent") { pickers.resume(picker, it) }
            if (up) item("moveGroupUp", separator = true) { move(-1) }
            if (down) item("moveGroupDown", separator = !up) { move(1) }
        }
    }

    // JB-38. Only a row menu is scoped to the current filter. A terminal may be outside it.
    fun agentAction(command: String, editorKey: String?, editor: JComponent?): (() -> Unit)? {
        val run = agents.target(command, editorKey, panel.list.selectedValue)?.run ?: return null
        return {
            if (agents.target(command, editorKey, panel.list.selectedValue)?.run == run) {
                act(command, popups.begin(), run, editor)
            }
        }
    }

    private fun act(command: String, picker: Picker, run: AgentRun, editor: JComponent? = null) {
        val agent = agents.find(run) ?: return
        when (command) {
            "showAgentDetails" -> panel.details(run.key, editor) { model.detailRow(run) }
            "pinAgent" -> workspace.pin(run, true)
            "unpinAgent" -> workspace.pin(run, false)
            "renameAgent" -> rename(picker, agent, editor)
            "stopAgent" -> workspace.stop(run)
        }
    }

    // JB-65. Inspect first, then manage the agent, then stop it.
    private fun agentMenu(picker: Picker, run: AgentRun): List<Row> = buildList {
        fun item(command: String, separator: Boolean = false) = add(Row(itemTitle(command), separator = separator) {
            if (shown(run) != null) act(command, picker, run)
        })
        item("showAgentDetails")
        item(if (run.key in agents.pins) "unpinAgent" else "pinAgent", separator = true)
        item("renameAgent")
        item("stopAgent", separator = true)
    }
}
