package facade.terminal

import facade.framework.AgentRecord
import facade.framework.AgentRef
import facade.framework.AgentRun
import facade.framework.AgentsSnapshot
import facade.framework.FakeLink
import facade.framework.FakeService
import facade.framework.agent
import facade.shared.Notice
import facade.shared.Notices
import facade.shared.Words
import facade.workspace.MemoryStorage
import facade.workspace.Roster
import facade.workspace.WorkspaceStore
import facade.workspace.pin
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException
import java.util.Locale

class TabsTest {
    private class Strip : TabStrip {
        val open = linkedMapOf<String, String>()
        val moves = mutableListOf<String>()
        val pins = mutableSetOf<String>()
        /** What the person does while the next tab opens. */
        var meanwhile: (() -> Unit)? = null
        override val keys get() = open.keys.toList()
        override fun show(agent: AgentRef, title: String, cli: String) {
            open[agent.key] = title
            moves.add("show " + agent.agent)
            meanwhile?.also { meanwhile = null }?.invoke()
        }
        override fun add(agent: AgentRef, title: String, cli: String) { open[agent.key] = title; moves.add("add " + agent.agent) }
        override fun rename(key: String, title: String) { open[key] = title }
        override fun pin(key: String, pinned: Boolean) {
            check(key in open)
            if (pinned) pins.add(key) else pins.remove(key)
        }
        override fun close(key: String) { open.remove(key); pins.remove(key) }
    }

    private val service = FakeService()
    private val store = WorkspaceStore(MemoryStorage(), hasProject = true)
    private val roster = Roster(store).apply {
        connected("local")
        snapshot(AgentsSnapshot(listOf(agent("a"), agent("b"), agent("c", more = arrayOf("name" to "Sage"))), emptyList()))
    }
    private val strip = Strip()
    private val notices = mutableListOf<Notice>()
    private var lit: String? = null
    private val tabs = Tabs(FakeLink(service.calls), roster, strip, Words(Locale.ENGLISH), Notices { notices.add(it) }, { lit = it }, {})
    private fun run(id: String) = AgentRun("local/$id", "first")

    @Test fun `JB-14 the last chosen row owns the focus whatever order the lookups answer in`() {
        tabs.reveal(run("a"))
        assertEquals("local/a", lit)
        tabs.reveal(run("b"))
        assertEquals("local/b", lit)
        val (first, second) = service.requests
        second.reply.complete(agent("b"))
        first.reply.complete(agent("a"))
        assertEquals(listOf("show b"), strip.moves)
        assertEquals("local/b", roster.selected)
        tabs.reveal(run("a"))
        tabs.selected(null)
        service.last("inspect").reply.complete(agent("a"))
        assertEquals(listOf("show b"), strip.moves)
        assertEquals(null, lit)
    }

    @Test fun `JB-14 an open tab returns without asking the service`() {
        tabs.reopen(agent("a"))
        tabs.reveal(run("a"))
        assertEquals(listOf("add a", "show a"), strip.moves)
        assertTrue(service.requests.isEmpty())
        tabs.reveal(AgentRun("local/a", "earlier"))
        assertEquals(2, strip.moves.size)
    }

    @Test fun `JB-14 a lookup that fails or finds another run gives the highlight back`() {
        tabs.reopen(agent("c"))
        tabs.reveal(run("c"))
        tabs.reveal(run("a"))
        service.last("inspect").reply.complete(agent("a", more = arrayOf("started_at" to "second")))
        assertEquals("local/c", lit)
        tabs.reveal(run("a"))
        service.last("inspect").reply.completeExceptionally(IOException("Asleep"))
        assertEquals("local/c", lit)
        assertEquals("Could not open Nova", notices.single().title)
        assertEquals("Asleep.", notices.single().text)
        assertEquals("Facade Code could not open Nova: Asleep. Fix the reported problem and try again.", notices.single().logText)
        tabs.reveal(run("a"))
        val superseded = service.last("inspect")
        tabs.reveal(run("c"))
        superseded.reply.completeExceptionally(IOException("Too late"))
        assertEquals(1, notices.size)
        assertEquals(listOf("add c", "show c", "show c"), strip.moves)
    }

    @Test fun `JB-14 a start takes the focus only while the person waits for it`() {
        tabs.claim()(agent("a"))
        val late = tabs.claim()
        tabs.selected("local/a")
        late(agent("b"))
        assertEquals(listOf("show a", "add b"), strip.moves)
        assertEquals("local/a", roster.selected)
    }

    @Test fun `JB-14 a tab that nobody chose leaves the focus to the request that is still open`() {
        val later = tabs.claim()
        tabs.reopen(agent("a"))
        tabs.selected("local/a", chose = false)
        assertEquals("local/a", lit)
        later(agent("b"))
        assertEquals(listOf("add a", "show b"), strip.moves)
        assertEquals("local/b", roster.selected)
    }

    @Test fun `JB-14 a request made while another tab opens takes the focus`() {
        lateinit var later: (AgentRecord) -> Unit
        strip.meanwhile = { later = tabs.claim() }
        tabs.claim()(agent("a"))
        later(agent("b"))
        assertEquals(listOf("show a", "show b"), strip.moves)
        strip.meanwhile = { tabs.reveal(run("a")) }
        tabs.claim()(agent("c"))
        assertEquals(listOf("show a", "show b", "show c", "show a"), strip.moves)
        assertEquals("local/a", roster.selected)
        assertEquals("local/a", lit)
    }

    @Test fun `JB-11 native Pin and Unpin update the same run once and roll back failed writes`() {
        tabs.reopen(agent("a"))
        tabs.reopen(agent("b"))
        tabs.selected("local/b")
        val writes = mutableListOf<Pair<AgentRun, Boolean>>()
        fun save(run: AgentRun, value: Boolean) {
            writes.add(run to value)
            store.pin(run.key, value)
            tabs.refresh()
        }
        val run = run("a")
        for (value in listOf(true, false)) {
            strip.pin(run.key, value)
            assertTrue(tabs.pinChanged(run.key, value, ::save))
            assertFalse(tabs.pinChanged(run.key, value, ::save))
            assertEquals(value, run.key in roster.pins)
            assertEquals(value, run.key in strip.pins)
            assertEquals("local/b", lit)
            assertEquals("local/b", roster.selected)
        }
        strip.pin(run.key, true)
        tabs.pinChanged(run.key, true) { _, _ -> /* The save failed. */ }
        assertTrue(strip.pins.isEmpty())
        assertFalse(tabs.pinChanged("peer/a", true, ::save))
        assertEquals(listOf(run to true, run to false), writes)
        assertEquals(listOf("add a", "add b"), strip.moves)
        assertTrue(service.requests.isEmpty())
    }

    @Test fun `JB-4 JB-11 closed Pins return on reveal or restoration and keep their original titles`() {
        store.pin("local/a", true)
        tabs.refresh()
        assertTrue(strip.keys.isEmpty())
        tabs.reveal(run("a"))
        service.last("inspect").reply.complete(agent("a"))
        assertEquals(setOf("local/a"), strip.pins)
        strip.close("local/a")
        assertEquals(listOf("local/a"), roster.pins)
        tabs.reopen(agent("a"))
        assertEquals(setOf("local/a"), strip.pins)
        assertEquals("Nova · a@local", strip.open["local/a"])
        assertEquals(listOf("show a", "add a"), strip.moves)
    }

    @Test fun `JB-4 JB-11 Pins mark open tabs and a refresh renames, closes what left and never opens one`() {
        tabs.reopen(agent("a"))
        tabs.reopen(roster.all.last())
        val titles = mapOf("local/a" to "Nova · a@local", "local/c" to "Sage")
        assertEquals(titles, strip.open)
        for (pinned in listOf(true, false, true)) {
            for (key in listOf("local/a", "local/b", "local/c")) store.pin(key, pinned)
            tabs.refresh()
            assertEquals(if (pinned) titles.keys else emptySet<String>(), strip.pins)
            assertEquals(titles, strip.open)
        }
        roster.update(agent("b", more = arrayOf("name" to "Iris")))
        tabs.refresh()
        assertEquals(titles + ("local/a" to "Nova"), strip.open)
        roster.update(agent("a", more = arrayOf("process" to "ended")))
        tabs.refresh()
        assertEquals(listOf("local/c"), strip.keys)
        assertEquals(listOf("add a", "add c"), strip.moves)
    }
}
