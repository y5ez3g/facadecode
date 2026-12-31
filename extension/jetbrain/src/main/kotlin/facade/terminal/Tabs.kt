package facade.terminal

import facade.framework.AgentCalls
import facade.framework.AgentProcess
import facade.framework.AgentRecord
import facade.framework.AgentRef
import facade.framework.AgentRun
import facade.framework.Failure
import facade.framework.Link
import facade.shared.Notices
import facade.shared.Words
import facade.workspace.AgentTerminals
import facade.workspace.Roster

/** The editor's agent tabs, named by the agent's key. */
internal interface TabStrip {
    val keys: List<String>
    /** Selects the agent's tab, which opens if there is none, and takes the focus. */
    fun show(agent: AgentRef, title: String, cli: String)
    /** Opens the agent's tab and leaves the current file and the focus where they are. */
    fun add(agent: AgentRef, title: String, cli: String)
    fun rename(key: String, title: String)
    fun pin(key: String, pinned: Boolean)
    fun close(key: String)
}

// JB-14. Which agent's tab is in front, and which one the person asked for last. Only that last request
// may take the focus. Refreshing the titles can never open or select a tab (JB-11).
internal class Tabs(
    private val link: Link<AgentCalls>,
    private val roster: Roster,
    private val strip: TabStrip,
    private val words: Words,
    private val notices: Notices,
    private val highlight: (String?) -> Unit,
    private val changed: () -> Unit
) : AgentTerminals {
    private var request = 0L

    /**
     * Another tab came to the front. No key means a file, or that no tab is left. Only a tab that the person
     * [chose] overrules what they asked for.
     */
    fun selected(key: String?, chose: Boolean = true) {
        if (chose) request++
        highlight(key)
        roster.select(key)
        changed()
    }

    /** The person chose this run. The row answers at once, without waiting for the service. */
    fun reveal(run: AgentRun) {
        val agent = roster.find(run) ?: return
        val asked = ++request
        highlight(run.key)
        if (run.key in strip.keys) return show(agent)
        // A later row click or editor selection owns the focus, even if this lookup returns last.
        link.ask({ it.inspect(agent.ref) }, { failure ->
            if (asked == request) {
                highlight(roster.selected)
                notices.show(failure.told(words, Failure.Action.OPEN, agent.display))
            }
        }, repeat = true) { current ->
            if (asked != request) return@ask
            if (current.run == run && current.process != AgentProcess.ENDED && roster.find(run) != null) show(current)
            else highlight(roster.selected)
        }
    }

    // The IDE handles other events while it opens the tab. Whatever the person chooses then comes later than this.
    private fun show(agent: AgentRecord) {
        selected(agent.key)
        strip.show(agent.ref, title(agent), agent.cli)
        syncPin(agent.key)
    }

    override fun claim(): (AgentRecord) -> Unit {
        val asked = ++request
        return { agent -> if (asked == request) show(agent) else reopen(agent) }
    }

    override fun reopen(agent: AgentRecord) {
        if (agent.key !in strip.keys) strip.add(agent.ref, title(agent), agent.cli)
        syncPin(agent.key)
    }

    // JB-11. The workspace owns the Pin, including while the editor is closed or split.
    fun syncPin(key: String) = strip.pin(key, key in roster.pins)

    /** Only the tab whose mark changed needs its native button refreshed. */
    fun pinChanged(key: String, pinned: Boolean, save: (AgentRun, Boolean) -> Unit): Boolean {
        val agent = roster.find(key) ?: return false
        if (pinned == (key in roster.pins)) return false
        save(agent.run, pinned)
        // If persistence failed, restore the native mark to the last saved state.
        if (pinned != (key in roster.pins)) syncPin(key)
        return true
    }

    /** Updates names and Pins, and closes the tabs of agents that left. */
    fun refresh() {
        for (key in strip.keys) {
            val agent = roster.find(key)
            if (agent == null) strip.close(key) else {
                strip.rename(key, title(agent))
                syncPin(key)
            }
        }
    }

    // JB-11. The IDE draws the Pin. Only duplicate names need an address in the title.
    private fun title(agent: AgentRecord): String {
        val duplicate = roster.all.count { it.display == agent.display } > 1
        return agent.display + if (duplicate) " · " + agent.address else ""
    }
}
