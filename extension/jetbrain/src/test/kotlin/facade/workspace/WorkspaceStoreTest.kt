package facade.workspace

import facade.framework.Folder
import facade.framework.agent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import java.io.IOException

class WorkspaceStoreTest {
    @Test fun `JB-4 earlier project data keeps both machines, order and checked worktrees across a Pin edit`() {
        val storage = MemoryStorage("""{
            "lastCli":"obsolete", "lastFolder":"/other", "mode":"places",
            "pins":["b/1"], "order":["a/1","b/1"],
            "places":[{"machine":"b","path":"/tree"}],
            "projects":[{"machine":"b","path":"/project"},{"machine":"a","path":"/project"}]
        }""")
        val view = WorkspaceStore(storage, hasProject = true)
        assertEquals(listOf("b/1"), view.pins)
        view.pin(agent("1", machine = "b"), true)
        assertEquals(0, storage.writes)
        view.pin(agent("1", machine = "a"), true)
        assertEquals(1, storage.writes)
        val reopened = WorkspaceStore(storage, hasProject = true)
        assertEquals(listOf("b/1", "a/1"), reopened.pins)
        assertEquals(listOf("a/1", "b/1"), reopened.order)
        assertEquals(listOf(Folder("b", "/project"), Folder("a", "/project")), reopened.folderOrder)
        assertEquals(FilterMode.PLACES, reopened.mode)
        assertEquals(listOf(Folder("b", "/tree")), reopened.places)
    }

    @Test fun `JB-32 a Pin keeps what its agent needs to return, and its place when it returns as another agent`() {
        val storage = MemoryStorage()
        val store = WorkspaceStore(storage, hasProject = true)
        fun saved(key: String) = WorkspaceStore(storage, hasProject = true).pinned(key)
        val first = agent("a1", more = arrayOf("session" to "s1"))
        store.remember(listOf(first, agent("a2")))
        store.pin(first, true)
        store.pin(agent("a2"), true)
        assertEquals(PinnedAgent("claude", "s1", "/src", "Nova"), saved("local/a1"))
        store.remember(listOf(agent("a1", more = arrayOf("name" to "Sage")), agent("a2", more = arrayOf("session" to "s2"))))
        assertEquals(PinnedAgent("claude", "s1", "/src", "Sage"), saved("local/a1"))
        assertEquals("s2", saved("local/a2")?.session)
        store.repin("local/a1", agent("b1", more = arrayOf("session" to "s1")))
        assertEquals(listOf("local/b1", "local/a2"), store.pins)
        assertEquals(listOf("local/b1", "local/a2"), store.order)
        assertEquals(null, saved("local/a1"))
        assertEquals("s1", saved("local/b1")?.session)
        // The CLI has not reported its session yet when the agent comes back.
        store.repin("local/b1", agent("b2"))
        store.remember(listOf(agent("b2")))
        assertEquals("s1", saved("local/b2")?.session)
        store.repin("local/b2", agent("b3", more = arrayOf("session" to "s3")))
        assertEquals("s3", saved("local/b3")?.session)
    }

    @Test fun `JB-31 a project remembers its agents until their records are gone`() {
        val storage = MemoryStorage()
        val store = WorkspaceStore(storage, hasProject = true)
        for (key in listOf("local/a1", "local/a2", "peer/a1")) store.join(key)
        store.pin(agent("a3"), true)
        store.forget("local/a2", unpin = true)
        store.retain("local", setOf("local/a4"))
        assertEquals(listOf("peer/a1", "local/a3"), WorkspaceStore(storage, hasProject = true).members)
        store.unpin("local/a3")
        assertEquals(listOf("peer/a1", "local/a3"), store.members)
    }

    @Test fun `JB-4 folded groups stay folded when the project opens again`() {
        val storage = MemoryStorage()
        WorkspaceStore(storage, hasProject = true).saveFolded(setOf("local:/src"))
        assertEquals(setOf("local:/src"), WorkspaceStore(storage, hasProject = true).folded)
    }

    @Test fun `JB-4 a failed write leaves the view intact and can be retried`() {
        val storage = MemoryStorage("{")
        val view = WorkspaceStore(storage, hasProject = false)
        storage.broken = true
        val selected = listOf(Folder("a", "/project"))
        assertThrows(IOException::class.java) { view.saveFilter(FilterMode.PLACES, selected) }
        assertEquals(FilterMode.ALL, view.mode)
        assertEquals(emptyList<Folder>(), view.places)
        storage.broken = false
        view.saveFilter(FilterMode.PLACES, selected)
        assertEquals(selected, WorkspaceStore(storage, hasProject = false).places)
        assertEquals(1, storage.writes)
    }
}
