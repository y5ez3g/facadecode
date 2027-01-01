package facade.workspace

import facade.framework.AgentRef
import facade.framework.AgentRun
import facade.framework.AgentsSnapshot
import facade.framework.Decode
import facade.framework.Folder
import facade.framework.MachineAgents
import facade.framework.agent
import facade.framework.obj
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException

/** A project's preferences in memory. */
internal class MemoryStorage(var data: String? = null) : Storage {
    var writes = 0
    var broken = false
    override fun read() = data
    override fun write(value: String) {
        if (broken) throw IOException("Read-only project")
        writes++
        data = value
    }
}

/** Pins an agent that a test knows only by its key. */
internal fun WorkspaceStore.pin(key: String, pinned: Boolean) {
    val ref = requireNotNull(AgentRef.parse(key))
    if (pinned) pin(agent(ref.agent, machine = ref.machine), true) else unpin(key)
}

internal open class FakeWindow : WorkspaceWindow {
    override fun changed() = Unit
    override fun launched() = Unit
    override fun inProject(folder: Folder) = folder.path.startsWith("/src")
    override fun showText(title: String, text: String) = Unit
    override fun editSettings() = Unit
}

class RosterTest {
    private val storage = MemoryStorage()
    private fun roster(hasProject: Boolean = true) =
        Roster(WorkspaceStore(storage, hasProject)).apply { connected("local") }

    private fun Roster.change(vararg data: Pair<String, Any?>) = change(requireNotNull(Decode.change(obj(*data))))

    @Test fun `JB-4 JB-11 Pins preserve saved order and selection across reloads`() {
        storage.data = """{"order":["local/a3","local/a2","local/a1"]}"""
        val store = WorkspaceStore(storage, hasProject = true)
        val roster = Roster(store).apply { connected("local") }
        roster.snapshot(AgentsSnapshot(listOf(agent("a1"), agent("a2", "/else"), agent("a3")), emptyList()))
        roster.select("local/a3")
        assertEquals(listOf("local/a3", "local/a2", "local/a1"), store.order)
        store.pin("local/a1", true)
        assertEquals(listOf("local/a1", "local/a3", "local/a2"), roster.all.map { it.key })
        val saved = WorkspaceStore(storage, hasProject = true)
        assertEquals(listOf("local/a1"), saved.pins)
        assertEquals(store.order, saved.order)
        store.pin("local/a1", false)
        assertEquals("local/a1", roster.all.last().key)
        assertEquals("local/a3", roster.selected)
    }

    @Test fun `JB-1 machine snapshots replace only their own records and keep pending cards`() {
        val roster = roster()
        roster.snapshot(AgentsSnapshot(listOf(agent("a1"), agent("a1", machine = "peer")), emptyList()))
        fun report(state: String) = roster.change("kind" to "machine_state",
            "machine" to obj("state" to state, "machine_id" to "peer", "agents" to emptyList<String>()))
        report("pending")
        assertTrue(roster.offline(requireNotNull(roster.find("peer/a1"))))
        assertFalse(roster.offline(requireNotNull(roster.find("local/a1"))))
        // Only a complete list can say that an agent is on its way out.
        val unlisted = agent("a9", machine = "peer")
        assertFalse(roster.stopping(unlisted))
        report("synced")
        assertTrue(roster.stopping(unlisted))
        assertEquals(listOf("local/a1"), roster.all.map { it.key })
        roster.disconnected("No service")
        assertTrue(roster.offline(roster.all.single()))
        assertEquals("No service", roster.problem)
        roster.snapshot(AgentsSnapshot(listOf(agent("a1")), emptyList()))
        assertEquals("", roster.problem)
    }

    @Test fun `JB-8 the last input outlives notices and reconnections but not its run`() {
        val roster = roster()
        fun said(from: String, text: String, start: String = "first") =
            agent("a1", more = arrayOf("started_at" to start, "said" to obj("from" to from, "text" to text)))
        roster.snapshot(AgentsSnapshot(listOf(said("human", "Add keyboard navigation")), emptyList()))
        roster.update(said("facade", "Delivery failed"))
        roster.disconnected("")
        roster.snapshot(AgentsSnapshot(listOf(said("facade", "Delivery failed")), emptyList()))
        assertEquals("Add keyboard navigation", roster.task(roster.all.single()))
        assertFalse(storage.data.orEmpty().contains("keyboard"))
        roster.update(said("facade", "New run", "second"))
        assertEquals("", roster.task(roster.all.single()))
    }

    @Test fun `JB-2 a run stops being found when it restarts, ends or leaves`() {
        val roster = roster()
        val run = AgentRun("local/a1", "first")
        roster.snapshot(AgentsSnapshot(listOf(agent("a1"), agent("a2", more = arrayOf("type" to "guest"))), emptyList()))
        assertNotNull(roster.find(run))
        assertNull(roster.find("local/a2"))
        roster.update(agent("a1", more = arrayOf("started_at" to "second")))
        assertNull(roster.find(run))
        assertNotNull(roster.find("local/a1"))
        roster.update(agent("a1", more = arrayOf("process" to "ended")))
        assertNull(roster.find("local/a1"))
    }

    @Test fun `JB-4 only a forgotten record loses its Pin`() {
        storage.data = """{"pins":["local/a1","local/a2"]}"""
        val roster = roster()
        roster.snapshot(AgentsSnapshot(listOf(agent("a1"), agent("a2")), emptyList()))
        roster.change("kind" to "removed", "machine_id" to "local", "agent_id" to "a1", "cause" to "expired")
        roster.change("kind" to "removed", "machine_id" to "local", "agent_id" to "a2", "cause" to "removed")
        assertEquals(emptyList<String>(), roster.all.map { it.key })
        assertEquals(listOf("local/a1"), roster.pins)
    }

    @Test fun `JB-8 a finished turn stays new until the person opens its tab`() {
        val roster = roster()
        roster.snapshot(AgentsSnapshot(listOf(agent("a1", more = arrayOf("state" to "working"))), emptyList()))
        roster.update(agent("a1"))
        assertTrue(roster.unread(roster.all.single()))
        roster.select("local/a1")
        assertFalse(roster.unread(roster.all.single()))
        roster.update(agent("a1", more = arrayOf("state" to "working")))
        roster.update(agent("a1"))
        assertFalse(roster.unread(roster.all.single()))
    }

    @Test fun `JB-8 a turn that finished during a disconnection is new, and an idle new run is not`() {
        val roster = roster()
        fun report(machine: String, vararg more: Pair<String, Any?>) = roster.snapshot(AgentsSnapshot(
            listOf(agent("a1", more = more)), listOf(MachineAgents("peer", true, listOf(agent("a1", machine = "peer", more = more))))))
            .let { roster.unread(requireNotNull(roster.find("$machine/a1"))) }
        for (machine in listOf("local", "peer")) {
            assertFalse(report(machine, "state" to "working"))
            roster.disconnected("")
            assertTrue(report(machine))
            roster.disconnected("")
            assertTrue(report(machine))
            assertFalse(report(machine, "started_at" to "second"))
            report(machine, "started_at" to "second", "state" to "working")
            assertFalse(report(machine, "started_at" to "third"))
        }
    }
}
