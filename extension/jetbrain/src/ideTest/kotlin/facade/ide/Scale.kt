package facade.ide

import com.intellij.openapi.application.ApplicationManager
import facade.framework.AgentRecord
import facade.framework.AgentRun
import facade.framework.AgentState
import facade.framework.AgentsChange
import facade.framework.AgentsSnapshot
import facade.framework.Decode
import facade.framework.obj
import facade.panel.model.AgentRow
import facade.panel.model.PanelRow
import java.lang.management.ManagementFactory
import java.nio.file.Files
import java.util.Locale
import java.util.concurrent.atomic.AtomicInteger
import javax.swing.event.ListDataEvent
import javax.swing.event.ListDataListener

/**
 * JB-5. What the panel costs the IDE's event thread as the agents grow, for docs/extension/quality/performance.md. The
 * agents are made up. The plugin gets them as if the service had reported them, so that no agent keeps the computer busy.
 */
internal object Scale {
    private const val FOLDERS = 10
    private const val ROUNDS = 5
    private const val TICKS = 10
    private const val LAST = ROUNDS * TICKS - 1
    /** The panel draws at most once in 32 ms. With this time between two reports it draws each one by itself. */
    private const val TICK = 50L
    private val window get() = Window.current

    private fun agents(count: Int, state: AgentState) = List(count) { index ->
        val where = folder.resolve("team-${index % FOLDERS}")
        Files.createDirectories(where)
        Decode.agent(obj("reference" to obj("machine_id" to window.roster.local, "agent_id" to "a$index"),
            "address" to "a$index@here", "name" to "Agent $index", "cli" to listOf("claude", "codex", "opencode")[index % 3],
            "type" to "managed", "process" to "running", "started_at" to "first", "cwd" to where.toString(),
            "said" to obj("from" to "person", "text" to "Task $index: check every open issue and fix what is still wrong")))
            .copy(state = state)
    }

    private fun show(agents: List<AgentRecord>) {
        edt { window.events.snapshot(AgentsSnapshot(agents, emptyList())) }
        awaitTrue("the panel shows ${agents.size} agents") {
            // A new project opens the IDE's own Project window in the same place.
            if (!window.tool.isVisible) window.tool.show(null)
            window.panel.list.model.size == agents.size + FOLDERS && window.panel.list.isShowing
        }
        Thread.sleep(500)
    }

    /** What the event thread uses: the milliseconds for each tick, and the percentage of one core. Medians of [ROUNDS]. */
    private fun cost(tick: (Int) -> Unit): Pair<Double, Double> {
        val threads = ManagementFactory.getThreadMXBean()
        val thread = edt { Thread.currentThread().threadId() }
        val rounds = List(ROUNDS) { round ->
            val from = System.nanoTime()
            val before = threads.getThreadCpuTime(thread)
            repeat(TICKS) { index ->
                tick(round * TICKS + index)
                Thread.sleep(TICK)
            }
            val used = (threads.getThreadCpuTime(thread) - before).toDouble()
            used / 1e6 / TICKS to used / (System.nanoTime() - from) * 100
        }
        return rounds.map { it.first }.sorted()[ROUNDS / 2] to rounds.map { it.second }.sorted()[ROUNDS / 2]
    }

    private fun report(agent: AgentRecord) = ApplicationManager.getApplication().invokeLater {
        window.events.changed(AgentsChange.Updated(agent))
    }

    /** The rows that are completely in view. The panel sorts the agents by folder. */
    private fun inView(): List<PanelRow> = edt {
        val list = window.panel.list
        (0 until list.model.size).filter { list.visibleRect.contains(list.getCellBounds(it, it)) }.map(list.model::getElementAt)
    }

    /** How many changes the list announces while [job] runs, until its last report, with [title], has reached the row of [run]. */
    private fun changes(run: AgentRun, title: String, job: () -> Unit): Int {
        val times = AtomicInteger()
        val listener = object : ListDataListener {
            override fun contentsChanged(event: ListDataEvent) { times.incrementAndGet() }
            override fun intervalAdded(event: ListDataEvent) = Unit
            override fun intervalRemoved(event: ListDataEvent) = Unit
        }
        val model = window.panel.list.model
        edt { model.addListDataListener(listener) }
        job()
        awaitTrue("the list has the last report") {
            (0 until model.size).map(model::getElementAt).any { it is AgentRow && it.run == run && it.session == title }
        }
        edt { model.removeListDataListener(listener) }
        return times.get()
    }

    fun warmUp() {
        awaitIdle()
        // The service's own list, which is empty, would replace the made-up one.
        window.awaitService()
        // The IDE is still starting. It can hold the event thread for longer than the time between two reports.
        measure(200, everyReport = false)
        report("${inView().size} rows in view")
    }

    /** One line of the page's table. */
    fun row(count: Int) = report("| $count | " + measure(count).joinToString(" | ") { String.format(Locale.ENGLISH, "%.1f", it) } + " |")

    private fun measure(count: Int, everyReport: Boolean = true): List<Double> {
        val idle = agents(count, AgentState.IDLE)
        show(idle)
        val shown = inView().filterIsInstance<AgentRow>().first().run
        val one = idle.first { it.run == shown }
        val nothing = cost { }
        // The agent starts to wait for the person, and goes on. Neither dot moves.
        var visible = 0.0
        val seen = changes(shown, "Visible $LAST") {
            visible = cost { report(one.copy(title = "Visible $it", state = if (it % 2 == 0) AgentState.WAITING else AgentState.IDLE)) }.first
        }
        check(!everyReport || seen > ROUNDS * TICKS * 0.9) { "The list announced only $seen of ${ROUNDS * TICKS} reports" }
        // The title that a CLI gives its terminal. The row shows the task instead.
        var title = 0.0
        val unseen = changes(shown, "Step $LAST") {
            title = cost { report(one.copy(title = "Step $it")) }.first
        }
        assertEquals("changes for a title that no row shows", 0, unseen)
        val busy = agents(count, AgentState.WORKING)
        show(busy)
        val working = cost { }
        // Every agent changes its title once a second.
        val second = (1000 / TICK).toInt()
        val titles = cost { tick -> busy.filterIndexed { index, _ -> index % second == tick % second }.forEach { report(it.copy(title = "Step $tick")) } }
        assertEquals("the panel shows until the end", true, edt { window.panel.list.isShowing })
        return listOf(visible - nothing.first, title - nothing.first, working.second - nothing.second, titles.second - nothing.second)
    }
}
