package facade.panel.model

import facade.framework.AgentRecord
import facade.framework.AgentRef
import facade.framework.AgentState
import facade.framework.AgentsSnapshot
import facade.framework.Decode
import facade.framework.Encode
import facade.framework.FakeLink
import facade.framework.FakeService
import facade.framework.Folder
import facade.framework.LocationKind.MAIN
import facade.framework.LocationKind.WORKTREE
import facade.framework.MachineRecord
import facade.framework.MachineState
import facade.framework.StopOutcome
import facade.framework.agent
import facade.framework.child
import facade.framework.obj
import facade.framework.rows
import facade.launch.Catalog
import facade.launch.LocationLabel
import facade.launch.place
import facade.shared.Notices
import facade.shared.Words
import facade.workspace.AgentTerminals
import facade.workspace.FakeWindow
import facade.workspace.FilterMode
import facade.workspace.MemoryStorage
import facade.workspace.Roster
import facade.workspace.Workspace
import facade.workspace.WorkspaceStore
import facade.workspace.pin
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Locale

/** One project's panel without an editor. */
internal class PanelFixture(project: String? = null, val storage: MemoryStorage = MemoryStorage()) {
    val store = WorkspaceStore(storage, hasProject = project != null)
    val roster = Roster(store).apply { connected("local") }
    val catalog = Catalog(project).apply { connected("local") }
    val model = PanelModel(roster, store, catalog) { it }

    fun show(vararg agents: AgentRecord) = apply { roster.snapshot(AgentsSnapshot(agents.toList(), emptyList())) }
    fun remove(id: String) = roster.change(requireNotNull(
        Decode.change(obj("kind" to "removed", "machine_id" to "local", "agent_id" to id, "cause" to "expired"))))
    fun visible() = model.visible().map { it.key }
    fun names() = model.groups().map { it.name }
    fun members(index: Int) = model.groups()[index].members.map { it.key }
}

class PanelModelTest {
    private val words = Words(Locale.ENGLISH)
    private val idle = object : AgentTerminals {
        override fun claim(): (AgentRecord) -> Unit = {}
        override fun reopen(agent: AgentRecord) = Unit
    }

    @Test fun `JB-16 the local caption survives the first and last remote folder`() {
        val local = Folder("local", "/src")
        val remote = Folder("peer", "/src")
        val catalog = Catalog(local.path).apply { connected(local.machine) }
        fun groups(vararg folders: Folder) = filterRows(catalog, folders.toList(), words).map { it.group }
        assertTrue(groups().isEmpty())
        assertEquals(listOf("This machine · Local"), groups(local))
        catalog.machines(listOf(MachineRecord("local", "Mac", MachineState.ONLINE),
            MachineRecord("peer", "Server", MachineState.ONLINE)))
        assertEquals(listOf("Mac · Local"), groups(local))
        assertEquals(listOf("Mac · Local", "Server"), groups(remote, local))
        assertEquals(listOf("Server"), groups(remote))
        assertEquals(listOf("Mac · Local"), groups(local))
    }

    @Test fun `JB-10 PICK-6 PICK-7 opening counts group worktrees once and keep other machines and Pins separate`() {
        val repo = Folder("local", "/src")
        val tree = Folder("local", "/trees/one")
        val saved = Folder("local", "/empty")
        val panel = PanelFixture("/src").show(agent("a", repo.path), agent("b", tree.path),
            agent("c", repo.path, "peer"), agent("d", "/other"))
        panel.store.pin("peer/c", true)
        panel.store.saveFilter(FilterMode.PLACES, listOf(saved))
        val auto = panel.model.openingAuto()
        assertEquals(2, auto())
        panel.catalog.projectCheckouts(listOf(place(MAIN, repo), place(WORKTREE, tree)))
        val runs = panel.model.runningFolders()
        assertEquals(4, runs.size)
        assertEquals(3, panel.model.visible(FilterMode.AUTO).size)
        val used = panel.model.usedFolders(runs)
        panel.roster.update(agent("later", repo.path))
        panel.remove("d")
        assertEquals(3, auto())
        val rows = filterRows(panel.catalog, used, words, running = runs)
        assertEquals(mapOf(repo to 2, repo.copy(machine = "peer") to 1, saved to 0, Folder("local", "/other") to 1),
            rows.associate { it.repository.main to it.count })
    }

    @Test fun `JB-17 JB-18 launch counts resolve aliases but keep each checkout and machine separate`() {
        val main = Folder("local", "/src")
        val tree = Folder("local", "/trees/topic")
        val alias = Folder("local", "/shortcut")
        val saved = Folder("local", "/checked")
        val peer = main.copy(machine = "peer")
        val panel = PanelFixture().show(agent("a", main.path), agent("b", tree.path),
            agent("c", alias.path), agent("d", peer.path, peer.machine))
        panel.store.pin("local/b", true)
        panel.store.saveFilter(FilterMode.PLACES, listOf(saved, tree))
        val opening = panel.model.runningFolders()
        assertEquals(4, opening.size)
        assertTrue(saved in panel.model.usedFolders(opening))
        panel.remove("a")
        panel.catalog.alias(mapOf(alias to tree))
        panel.catalog.projectCheckouts(listOf(place(MAIN, main), place(WORKTREE, tree)))
        assertEquals(mapOf(main to 1, tree to 2, peer to 1), panel.model.launchCounts(opening))
        assertEquals(mapOf(tree to 2, peer to 1), panel.model.launchCounts(panel.model.runningFolders()))
    }

    @Test fun `JB-17 repository selection includes future worktrees but excludes nested folders and other machines`() {
        val repo = Folder("pc", "/data/project")
        val panel = PanelFixture().show(agent("a", "/trees/one", "pc"), agent("b", "/data/project/src", "pc"), agent("c", repo.path))
        panel.store.saveFilter(FilterMode.PLACES, listOf(repo))
        val main = place(MAIN, repo)
        val tree = place(WORKTREE, Folder("pc", "/trees/one"))
        panel.catalog.remember(listOf(main, tree))
        assertEquals(listOf("pc/a"), panel.visible())
        assertEquals(repo, panel.model.groups().single().repository?.main)
        panel.roster.update(agent("d", repo.path, "pc"))
        panel.roster.update(agent("e", "/trees/two", "pc"))
        panel.catalog.remember(listOf(main, tree, place(WORKTREE, Folder("pc", "/trees/two"))))
        assertEquals(listOf("pc/a", "pc/d", "pc/e"), panel.members(0))
    }

    @Test fun `JB-4 Auto uses path components and local machine identity, with visible Pins`() {
        val panel = PanelFixture("/src").show(agent("a1", "/src/mod"), agent("a2", "/src-old"),
            agent("a3", "/src", "peer"), agent("a4", "/src", more = arrayOf("type" to "guest")))
        assertEquals(listOf("local/a1"), panel.visible())
        panel.store.pin("peer/a3", true)
        assertEquals(listOf("peer/a3", "local/a1"), panel.visible())
        assertFalse(panel.model.state().toString().contains("private"))
        panel.store.saveFilter(FilterMode.PLACES, listOf(Folder("peer", "/src")))
        assertEquals(listOf("peer/a3"), panel.visible())
    }

    @Test fun `JB-4 PICK-6 agents under two spellings of the project folder are both in Auto and in one group`() {
        val path = Folder("local", "/private/tmp/example")
        val panel = PanelFixture(path.path).show(agent("a1", "/tmp/example"), agent("a2", path.path))
        panel.catalog.alias(mapOf(Folder("local", "/tmp/example") to path))
        assertEquals(2, panel.visible().size)
        assertEquals(listOf("local/a1", "local/a2"), panel.members(0))
    }

    @Test fun `JB-4 PICK-12 no project folder defaults to All and Auto keeps only Pins`() {
        val panel = PanelFixture().show(agent("a1", "/tmp"), agent("a2", "/src"))
        assertEquals(2, panel.visible().size)
        panel.store.pin("local/a2", true)
        assertEquals(listOf("local/a2"), panel.model.visible(FilterMode.AUTO).map { it.key })
    }

    @Test fun `JB-5 JB-17 saved worktree checks include the main checkout with Pins once above the groups`() {
        val panel = PanelFixture().show(agent("a1", "/alpha/src"), agent("a2", "/beta/src"),
            agent("a3", "/alpha/feature"), agent("a4", "/beta/src", "peer"), agent("a5", "/extra"))
        panel.catalog.machines(listOf(MachineRecord("peer", "Laptop", MachineState.ONLINE)))
        panel.catalog.remember(listOf(place(MAIN, Folder("local", "/alpha/src"), "/alpha/feature"),
            place(WORKTREE, Folder("local", "/alpha/feature"), "/alpha/feature")))
        panel.store.pin("local/a5", true)
        assertEquals(listOf("", "src · alpha", "src · beta", "src · Laptop"), panel.names())
        assertEquals(listOf("local/a1", "local/a3"), panel.members(1))
        assertEquals("local/a2", panel.store.order[1])
        panel.store.saveFilter(FilterMode.PLACES, listOf(Folder("local", "/alpha/feature")))
        val state = panel.model.state()
        val cards = state.groups.flatMap { it.members }
        assertEquals(listOf("local/a5", "local/a1", "local/a3"), cards.map { it.key })
        assertEquals("pinned", cards.first().group)
        assertEquals("src", state.groups.last().heading.name)
    }

    @Test fun `JB-5 first folder move keeps hidden slots across upgrades and reloads`() {
        val agents = arrayOf(agent("a1", "/c"), agent("a2", "/b"), agent("a3", "/a"))
        val panel = PanelFixture(storage = MemoryStorage("""{"mode":"places","pins":[]}""")).show(*agents)
        panel.store.saveFilter(FilterMode.PLACES, listOf(Folder("local", "/c"), Folder("local", "/a")))
        assertEquals(listOf("a", "c"), panel.names())
        panel.model.moveGroup(panel.model.groups().last().key, -1)
        assertEquals(listOf("c", "a"), panel.names())
        panel.store.saveFilter(FilterMode.ALL, emptyList())
        val restored = PanelFixture(storage = MemoryStorage(panel.storage.data)).show(*agents)
        restored.roster.update(agent("a4", "/aa"))
        assertEquals(listOf("c", "b", "a", "aa"), restored.names())
        assertEquals(listOf("local/a1", "local/a2", "local/a3", "local/a4"), restored.store.order)
        val groups = restored.model.groups()
        assertEquals(listOf(false to true, true to true, true to false),
            listOf(groups.first(), groups[1], groups.last()).map { restored.model.moves(it.key) })
    }

    @Test fun `JB-6 folder actions exclude hidden, newly pinned, removed and unseen agents`() {
        val panel = PanelFixture().show(agent("a1", "/one"), agent("a2", "/one"), agent("a3", "/one"), agent("a4", "/two"))
        val key = panel.model.state().groups.first().heading.key
        fun current(group: String) = panel.model.currentGroup(group)?.members?.map { it.key }
        panel.store.pin("local/a1", true)
        panel.remove("a2")
        panel.roster.update(agent("a5", "/one"))
        assertEquals(listOf("local/a3"), current(key))
        assertNull(current("pinned"))
        panel.model.state()
        assertEquals(listOf("local/a3", "local/a5"), current(key))
        panel.store.saveFilter(FilterMode.PLACES, emptyList())
        assertNull(current(key))
        assertEquals(listOf("local/a1"), current("pinned"))
        assertEquals(listOf("local/a1"), panel.model.shownRuns(Heading.PINNED).map { it.key })
    }

    @Test fun `JB-64 group stop intersects the displayed runs with the original menu even after refresh`() {
        val service = FakeService()
        val listed = (1..6).map { agent("a$it") }
        val panel = PanelFixture().show(*listed.toTypedArray(), agent("a7", machine = "peer"), agent("a8", "/other"))
        val workspace = Workspace(FakeLink(service.calls), panel.roster, panel.store, words, Notices { error(it.text) }, idle, FakeWindow())
        panel.store.pin("local/a1", true)
        val key = panel.model.state().groups.first { it.heading.name == "src" }.heading.key
        val opened = panel.model.shownRuns(key)
        assertEquals((2..6).map { "local/a$it" }, opened.map { it.key })
        panel.store.pin("local/a1", false)
        panel.store.pin("local/a2", true)
        panel.roster.update(agent("a3", more = arrayOf("started_at" to "second")))
        panel.remove("a4")
        panel.roster.update(agent("a9"))
        panel.model.state()
        workspace.stopShown(opened, panel.model.shownRuns(key))
        val stop = service.requests.single()
        assertEquals("stop", stop.name)
        val targets = listOf(AgentRef("local", "a5"), AgentRef("local", "a6"))
        assertEquals(targets, stop.args.single())
        assertEquals(targets, Encode.stop(targets).child("selection").rows("targets").map(Decode::ref))
        panel.store.saveFilter(FilterMode.PLACES, emptyList())
        workspace.stopShown(opened, panel.model.shownRuns(key))
        assertEquals(1, service.requests.size)
    }

    @Test fun `JB-6 JB-64 Pinned stops only the same runs and clears only confirmed Pins`() {
        val service = FakeService()
        val agents = (1..7).map { agent("a$it") } + agent("a8", machine = "peer")
        val panel = PanelFixture().show(*agents.toTypedArray())
        val failures = mutableListOf<String>()
        val workspace = Workspace(FakeLink(service.calls), panel.roster, panel.store, words, Notices { failures.add(it.text) },
            idle, FakeWindow())
        val key = Heading.PINNED
        agents.drop(1).forEach { panel.store.pin(it, true) }
        panel.store.saveFolded(setOf(key))
        assertTrue((panel.model.state().rows().first() as Heading).folded)
        val opened = panel.model.shownRuns(key)
        panel.store.pin(agents[0], true)
        panel.store.pin(agents[1], false)
        panel.roster.update(agents[2].copy(started = "second"))
        panel.remove("a4")
        panel.model.state()
        workspace.stopShown(opened, panel.model.shownRuns(key), pinned = true)
        val call = service.requests.single()
        assertEquals("stop", call.name)
        assertEquals(agents.drop(4).map { it.ref }, call.args.single())
        // A notification may arrive before the stop reply, including a replacement under the same reference.
        panel.remove("a5")
        panel.roster.update(agents[5].copy(started = "second"))
        call.reply.complete(listOf(StopOutcome(agents[4].ref, true), StopOutcome(agents[5].ref, true),
            StopOutcome(agents[6].ref, false, "Busy"), StopOutcome(agents[7].ref, true)))
        assertEquals(setOf("local/a1", "local/a3", "local/a4", "local/a6", "local/a7"), panel.store.pins.toSet())
        assertTrue("Busy" in failures.single())
    }

    @Test fun `JB-9 VIEW-5 count each live red or yellow row once across folds filters and Pins`() {
        val panel = PanelFixture("/demo")
        val outside = agent("a4", "/other", "peer", "state" to "error")
        panel.show(*alerting(), outside)
        val first = panel.model.state()
        assertEquals(2, first.alertCount)
        assertEquals(Alert.ERROR, first.alert)
        val group = first.groups.single()
        assertEquals(listOf(Alert.ATTENTION, Alert.ERROR, Alert.NONE), group.members.map { it.alert })
        assertTrue(first.rows(setOf(group.heading.key)).single() is Heading)
        assertEquals(2, first.alertCount)

        panel.store.pin("local/a0", true)
        assertEquals(2, panel.model.state().alertCount)
        panel.store.pin(outside.key, true)
        assertEquals(3, panel.model.state().alertCount)
        panel.roster.update(outside.copy(unreachable = true))
        assertEquals(2, panel.model.state().alertCount)
        panel.remove("a1")
        val onlyWait = panel.model.state()
        assertEquals(1, onlyWait.alertCount)
        assertEquals(Alert.ATTENTION, onlyWait.alert)
        panel.roster.disconnected("")
        assertEquals(0, panel.model.state().alertCount)
    }

    @Test fun `JB-8 JB-9 tasks survive notices and reconnects, and only visible live alerts reach the stripe`() {
        val panel = PanelFixture("/src")
        fun record(state: String, from: String, text: String, start: String = "first") = agent("a1",
            more = arrayOf("state" to state, "started_at" to start, "said" to obj("from" to from, "text" to text)))
        val error = agent("a2", "/other", "peer", "state" to "error")
        val task = "Add keyboard navigation"
        panel.show(record("working", "human", task), error)
        fun lastInput() = panel.model.state().groups.last().members.last().task
        fun alert() = panel.model.state().alert
        assertEquals(task, lastInput())
        assertEquals(Alert.NONE, alert())
        val wait = record("waiting_for_you", "facade", "Delivery failed")
        panel.roster.update(wait)
        assertEquals(task, lastInput())
        assertEquals(Alert.ATTENTION, alert())
        assertEquals(Alert.ATTENTION, panel.model.state().groups.single().heading.alert)
        panel.store.pin("peer/a2", true)
        assertEquals(Alert.ERROR, panel.model.state().groups.first().heading.alert)
        assertEquals(Alert.ERROR, alert())
        panel.roster.disconnected("")
        assertEquals(task, lastInput())
        assertEquals(Alert.NONE, alert())
        assertTrue(panel.model.state().groups.all { it.heading.alert == Alert.NONE && it.members.all(AgentRow::offline) })
        panel.show(wait)
        assertEquals(task, lastInput())
        assertEquals(Alert.ATTENTION, alert())
        panel.roster.update(record("starting", "facade", "New run", "second"))
        assertEquals("", lastInput())
        assertFalse(panel.storage.data.orEmpty().contains(task))
    }

    @Test fun `JB-8 JB-54 JB-72 alerts keep the task and put the reason only in the accessible name`() {
        val row = PanelFixture().show(*alerting()).model.state().groups.single().members.first()
        for (state in AgentState.entries) for (detail in listOf("", "Please choose")) {
            val current = row.copy(state = state, detail = detail)
            for (locale in listOf(words, Words(Locale.SIMPLIFIED_CHINESE))) {
                val status = current.status(locale)
                assertEquals("Check the retry logic", current.task)
                assertTrue(current.task in current.label(locale))
                assertTrue(status in current.label(locale))
                val facts = row.copy(state = AgentState.IDLE, detail = "").details(locale)
                assertEquals(facts, current.details(locale))
                assertEquals(facts, current.copy(offline = true).details(locale))
            }
        }
    }

    @Test fun `JB-8 details give the address without a status and the row's label keeps the complete status`() {
        val row = PanelFixture().show(*alerting()).model.state().groups.single().members.first()
        val states = AgentState.entries.flatMap { listOf(row.copy(state = it), row.copy(state = it, detail = "")) }
        for (agent in states + row.copy(offline = true)) {
            val status = agent.status(words)
            assertTrue(agent.label(words).endsWith(" · $status"))
            val details = agent.details(words)
            assertEquals(Detail("tag", "a0@local", "Agent reference: a0@local"), details.single { it.icon == "tag" })
            assertFalse(status in details.single { it.icon == "tag" }.label)
        }
    }

    @Test fun `JB-5 JB-8 JB-9 the folded accessible label retains the highest alert and a row's label the question`() {
        val state = PanelFixture().show(*alerting()).model.state()
        val key = state.groups.single().heading.key
        val folded = state.rows(setOf(key)).single() as Heading
        assertTrue(folded.folded)
        assertEquals("demo · Error", folded.label(words))
        val rows = state.rows(emptySet())
        assertEquals(4, rows.size)
        val agent = rows[1] as AgentRow
        assertEquals("a0", agent.tag)
        assertEquals("Check the retry logic", agent.task)
        assertTrue(agent.label(words).contains("Check <this> and continue?"))
        assertEquals("Review", agent.details(words).first().text)
        assertEquals(listOf("talk", "tag", "folder"), agent.details(words).map { it.icon })
        assertTrue(agent.copy(offline = true).status(words).startsWith("Reconnecting"))
    }

    @Test fun `JB-85 distinguish startup, no agents and filtered agents and retain both instructions`() {
        val zh = Words(Locale.SIMPLIFIED_CHINESE)
        assertNull(PanelState(emptyList(), 0, false).emptyMessage(words))
        assertEquals("没有正在运行的 Agent。请新建 Agent 或恢复之前的会话。", PanelState(emptyList(), 0, true).emptyMessage(zh))
        assertTrue(PanelState(emptyList(), 3, true).emptyMessage(words)!!.contains("all 3 running agents"))
        assertTrue(PanelState(emptyList(), 1, true).emptyMessage(words)!!.contains("only running agent"))
    }

    @Test fun `JB-17 filter resolves a tree search and old checks to one machine and repository`() {
        val repo = Folder("pc", "/data/project")
        val tree = Folder("pc", "/trees/394-agent-list-style")
        val legacy = Folder("pc", "/alias")
        val local = repo.copy(machine = "local")
        val panel = PanelFixture()
        panel.store.saveFilter(FilterMode.PLACES, listOf(legacy, tree))
        panel.catalog.alias(mapOf(legacy to tree))
        panel.catalog.projectCheckouts(listOf(place(MAIN, local)))
        panel.catalog.remember(listOf(place(MAIN, repo, tree.path), place(WORKTREE, tree, tree.path)))
        val draft = FilterDraft(panel.store, panel.catalog)
        // JB-10. A project checkout alone does not make a useful filter choice.
        val used = panel.model.usedFolders()
        assertEquals("pc", filterRows(panel.catalog, used, words).single().group)
        val rows = filterRows(panel.catalog, used + local, words)
        assertEquals(listOf("project", "project"), rows.map { it.label.name })
        assertEquals(setOf(panel.catalog.repository(repo)), draft.repositories)
        val match = rows.single { it.search.contains("394") }
        assertEquals("pc", match.group)
        assertEquals("This machine · Local", rows.first().group)
        assertEquals(LocationLabel("project", "/data", "repo"), match.label)
        assertEquals(listOf(match.repository), rows.map { it.repository }.filter { it in draft.repositories })
        draft.toggle(match.repository)
        assertEquals(FilterMode.ALL, draft.mode)
        assertTrue(draft.repositories.isEmpty())
        assertEquals(listOf(legacy, tree), panel.store.places)
    }

    @Test fun `JB-17 late checkout metadata merges draft checks and indexes inactive siblings`() {
        val repo = Folder("pc", "/data/project")
        val tree = Folder("pc", "/trees/one")
        val catalog = Catalog(null).apply { connected("host") }
        val store = WorkspaceStore(MemoryStorage(), hasProject = false)
        val draft = FilterDraft(store, catalog)
        draft.toggle(catalog.repository(tree))
        draft.toggle(catalog.repository(repo))
        catalog.remember(listOf(place(MAIN, repo), place(WORKTREE, tree), place(WORKTREE, Folder("pc", "/trees/two"))))
        draft.refresh()
        val row = filterRows(catalog, listOf(repo, tree), words, running = listOf(repo, tree, tree)).single()
        assertEquals(3, row.count)
        assertEquals(setOf(row.repository), draft.repositories)
        assertTrue(row.search.contains("/trees/two"))
        draft.toggle(row.repository)
        assertEquals(FilterMode.ALL, draft.mode)
        assertTrue(store.places.isEmpty())
    }

    @Test fun `JB-10 draft checks survive searches and never change the saved filter before acceptance`() {
        val storage = MemoryStorage()
        val store = WorkspaceStore(storage, hasProject = true)
        val catalog = Catalog("/project").apply { connected("local") }
        val here = Folder("local", "/one/dashboard")
        val there = Folder("remote", "/two/dashboard")
        store.saveFilter(FilterMode.PLACES, listOf(here))
        val writes = storage.writes
        val draft = FilterDraft(store, catalog)
        val rows = filterRows(catalog, listOf(here, there), words)
        val match = rows.single { it.search.contains("remote") }
        draft.toggle(match.repository)
        assertEquals(rows.map { it.repository }.toSet(), draft.repositories)
        assertEquals(here, rows.single { it.search.contains("/one/") }.repository.main)
        draft.toggle(FilterMode.ALL)
        assertTrue(draft.repositories.isEmpty())
        assertEquals(FilterMode.ALL, draft.mode)
        draft.toggle(FilterMode.AUTO)
        assertEquals(FilterMode.AUTO, draft.mode)
        draft.toggle(match.repository)
        assertEquals(FilterMode.PLACES, draft.mode)
        draft.toggle(match.repository)
        assertEquals(FilterMode.AUTO, draft.mode)
        assertEquals(writes, storage.writes)
        assertEquals(FilterMode.PLACES to listOf(here), store.mode to store.places)
        repeat(2) { draft.apply() }
        assertEquals(writes + 1, storage.writes)
        assertEquals(FilterMode.AUTO to emptyList<Folder>(), store.mode to store.places)
    }

    @Test fun `JB-15 compact timestamps distinguish minutes and months and leave details unchanged`() {
        val recent = java.time.Instant.now().minusSeconds(740).toString()
        assertEquals("12m", words.ago(recent, compact = true))
        assertEquals("12 minutes ago", words.ago(recent))
        assertEquals("12分钟前", Words(Locale.SIMPLIFIED_CHINESE).ago(recent, compact = true))
        assertEquals("2mo", words.ago(java.time.Instant.now().minusSeconds(5400000).toString(), compact = true))
        assertEquals("", words.ago("unknown", compact = true))
    }

    companion object {
        /** One agent for each alert, all with the same name and task. */
        internal fun alerting() = listOf("waiting_for_you", "error", "working").mapIndexed { index, state ->
            agent("a$index", "/demo", more = arrayOf("name" to "Sage", "state" to state, "started_at" to "",
                "state_detail" to obj("text" to "Check <this> and continue?"), "session_name" to "Review",
                "said" to obj("from" to "human", "text" to "Check the retry logic")))
        }.toTypedArray()
    }
}
