package facade.launch

import facade.framework.AgentRun
import facade.framework.FakeLink
import facade.framework.FakeService
import facade.framework.Folder
import facade.framework.LocationKind
import facade.framework.LocationKind.FOLDER
import facade.framework.LocationKind.MAIN
import facade.framework.LocationKind.WORKTREE
import facade.framework.LocationRecord
import facade.framework.MachineRecord
import facade.framework.MachineState
import facade.framework.refusal
import facade.shared.Log
import facade.shared.Post
import facade.shared.Words
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Locale

/** One checkout of a report. The report's [source] is the folder that was asked about. */
internal fun place(kind: LocationKind, folder: Folder, source: String = "") = LocationRecord(folder, kind, source)

class CatalogTest {
    @Test fun `JB-10 Auto and New Agent include independent content roots without listing nested modules`() {
        val c = Catalog("/code").apply { connected("local") }
        assertTrue(c.contentRoots(listOf("/code/test", "/code/src", "/else/lib", "/else", "/code")))
        assertEquals(listOf("/code", "/else"), c.roots)
        assertTrue(c.inProject(Folder("local", "/else/lib")))
        assertTrue(!c.inProject(Folder("pc", "/else/lib")))
        assertTrue(!c.inProject(Folder("local", "/elsewhere")))
        assertEquals(c.roots, c.folders(emptyList()).map { it.path })
        assertTrue(c.folders(emptyList(), includeProject = false).isEmpty())
        assertTrue(!c.contentRoots(listOf("/else", "/code")))
        assertTrue(c.contentRoots(emptyList()))
        assertTrue(!c.inProject(Folder("local", "/else/lib")))
    }

    @Test fun `JB-16 honor panel order within each machine and keep checkouts together`() {
        val c = catalog()
        val a = Folder("host", "/a")
        val z = Folder("host", "/z")
        val tree = Folder("host", "/trees/fix")
        val remote = Folder("other", "/a")
        c.remember(listOf(place(MAIN, z), place(WORKTREE, tree)))
        assertEquals(listOf(z, tree, a, remote), c.folders(listOf(a, remote, tree), listOf(remote, tree, a)))
    }

    private val home = System.getProperty("user.home")
    private fun catalog(local: String = "host") = Catalog(null).apply { connected(local) }

    @Test fun `JB-16 parent context stays visible even when the folder has no peer on its machine`() {
        val here = Folder("local", "/home/projects/team/src")
        val other = Folder("local", "/home/archives/team/src")
        val remote = Folder("remote", here.path)
        val catalog = catalog("local")
        assertEquals("/home/projects/team", catalog.label(here).context)
        assertEquals("/home/archives/team", catalog.label(other).context)
        assertEquals("/home/projects/team", catalog.label(remote).context)
    }

    @Test fun `JB-16 filter groups name the machine while launch labels keep the remote suffix`() {
        val catalog = catalog()
        val local = Folder("host", "/project/site")
        val remote = Folder("peer", "/data/site")
        val other = Folder("peer", "/archive/site")
        val folders = listOf(local, remote, other)
        val filter = folders.associateWith { catalog.label(catalog.repository(it)) }
        val launch = folders.associateWith { catalog.label(it, if (it.machine == catalog.local) "" else "aaron-pc") }
        assertEquals("site · /project", filter.getValue(local).toString())
        assertEquals(filter.getValue(local), launch.getValue(local))
        assertEquals("site · /data", filter.getValue(remote).toString())
        assertEquals("site · /archive · aaron-pc", launch.getValue(other).toString())
        assertEquals("site · /data · aaron-pc", launch.getValue(remote).toString())
        assertEquals(folders, launch.keys.toList())
    }

    @Test fun `JB-16 same-name paths abbreviate only the local home and respect remote path separators`() {
        val catalog = catalog()
        val local = Folder("host", "$home/Code/app")
        assertEquals("app · ~/Code", catalog.label(local).toString())
        assertEquals("app · $home/Code", catalog.label(local.copy(machine = "peer")).toString())
        assertEquals("app · C:\\work", catalog.label(Folder("win", "C:\\work\\app")).toString())
        assertEquals("app · D:\\", catalog.label(Folder("win", "D:\\app")).toString())
    }

    @Test fun `JB-16 worktrees with the same name distinguish repositories without redundant parents`() {
        val catalog = catalog()
        val worktrees = listOf("api", "web").map { name ->
            val tree = Folder("host", "/$name/fix-login")
            catalog.remember(listOf(place(WORKTREE, tree, tree.path), place(MAIN, Folder("host", "/repo/$name"), tree.path)))
            tree
        }
        assertEquals(listOf("fix-login · api", "fix-login · web"), worktrees.map { catalog.label(it).toString() })
        val orphan = Folder("host", "/trees/topic")
        catalog.remember(listOf(place(WORKTREE, orphan)))
        assertEquals(LocationLabel("topic", "/trees", "worktree"), catalog.label(orphan))
    }

    @Test fun `JB-16 JB-17 repository and linked worktree labels never change launch identity`() {
        val catalog = catalog()
        val root = Folder("peer", "/data/site")
        val tree = Folder("peer", "/data/fix-login")
        val plain = Folder("peer", "/data/docs")
        catalog.remember(listOf(place(MAIN, root, tree.path), place(WORKTREE, tree, tree.path)))
        val folders = listOf(plain, root, tree)
        assertEquals(listOf("folder", "repo", "worktree"), folders.map { catalog.label(it).icon })
        assertEquals("fix-login · site", catalog.label(tree).toString())
        val launch = folders.associateWith { catalog.label(it, "pc") }
        val draft = LaunchDraft(tree)
        assertEquals("fix-login · site · pc", draft.label(tree, launch.getValue(tree)).toString())
        draft.select(root, "feature/search")
        val label = draft.label(root, launch.getValue(root))
        assertEquals("feature/search · site · pc", label.toString())
        assertEquals("worktree", label.icon)
        assertEquals(launch.getValue(plain), draft.label(plain, launch.getValue(plain)))
        val request = requireNotNull(draft.submit(draft.revision, "test", "Sage"))
        assertEquals(root, request.folder)
        assertEquals("feature/search", request.branch)
    }

    @Test fun `JB-18 location selection keeps each checkout next to its repository and starts at the chosen path`() {
        val repo = Folder("pc", "/data/project")
        val tree = Folder("pc", "/trees/394")
        val docs = Folder("pc", "/data/docs")
        val catalog = catalog("local").apply { projectCheckouts(listOf(place(MAIN, repo), place(WORKTREE, tree))) }
        val draft = LaunchDraft(repo)
        val rows = catalog.launchPlaces(draft, listOf(docs)) { it }
        assertEquals(listOf("docs", "project", "394"), rows.map { it.label.name })
        assertEquals("project · /data · pc", rows.single { it.folder == draft.folder }.toString())
        assertEquals(listOf("folder", "repo", "worktree"), rows.map { it.label.icon })
        draft.select(repo, "new-branch")
        val proposed = catalog.launchPlaces(draft, listOf(docs)) { it }
        assertEquals(listOf("docs", "project", "new-branch", "394"), proposed.map { it.label.name })
        assertEquals(listOf("", "new-branch"), proposed.filter { it.folder == repo }.map { it.branch })
        draft.select(requireNotNull(rows.last().folder))
        val request = requireNotNull(draft.submit(draft.revision, "opencode", "Orbit"))
        assertEquals(tree, request.folder)
        assertEquals("Orbit", request.name)
        assertEquals("", request.branch)
    }

    @Test fun `JB-4 PICK-6 two spellings of one directory share a single location`() {
        val path = Folder("host", "/private/tmp/example")
        val alias = Folder("host", "/tmp/example")
        val catalog = Catalog(path.path).apply {
            connected("host")
            projectCheckouts(listOf(place(FOLDER, path)))
            alias(mapOf(alias to path))
        }
        assertEquals(listOf(path), catalog.folders(listOf(alias, path)))
        assertTrue(catalog.inProject(alias))
    }

    @Test fun `JB-17 a reconnection keeps groups and names until they are read again`() {
        val repo = Folder("peer", "/data/site")
        val tree = Folder("peer", "/trees/fix")
        val catalog = catalog().apply {
            remember(listOf(place(MAIN, repo), place(WORKTREE, tree)))
            machines(listOf(MachineRecord("peer", "Laptop", MachineState.ONLINE)))
            connected("host")
        }
        assertEquals(Repository(repo), catalog.repository(tree))
        assertEquals("Laptop", catalog.machineName("peer", Words(Locale.ENGLISH)))
        catalog.remember(listOf(place(FOLDER, tree)))
        assertEquals(Repository(tree), catalog.repository(tree))
    }

    @Test fun `JB-17 each folder is read once per connection and one that is gone cannot fail the others`() {
        val service = FakeService()
        var changes = 0
        val log = mutableListOf<String>()
        val catalog = Catalog("/project")
        val locations = Locations(catalog, FakeLink(service.calls), { it.run() }, Post { it() }, Log { log.add(it) }) { changes++ }
        locations.connected("host")
        assertEquals(listOf("locations"), service.requests.map { it.name })
        service.requests.clear()
        val live = Folder("peer", "/data/site")
        val gone = Folder("peer", "/data/deleted")
        repeat(2) { locations.resolve(emptyMap(), listOf(live, live, gone)) }
        assertEquals(listOf("peer", listOf(live.path, gone.path)), service.requests.single().args)
        service.requests.single().reply.completeExceptionally(refusal("No such folder.", "invalid_argument"))
        val (site, deleted) = service.requests.drop(1)
        assertEquals(listOf(listOf("peer", listOf(live.path)), listOf("peer", listOf(gone.path))), listOf(site.args, deleted.args))
        deleted.reply.completeExceptionally(refusal("No such folder.", "invalid_argument"))
        assertEquals("The checkouts of /data/deleted could not be read: No such folder.", log.single())
        assertEquals(0, changes)
        site.reply.complete(listOf(place(MAIN, live)))
        assertEquals("repo", catalog.label(live).icon)
        assertEquals(1, changes)
        locations.connected("host")
        service.requests.clear()
        locations.resolve(emptyMap(), listOf(live, gone))
        service.requests.single().reply.completeExceptionally(refusal("Asleep.", "unavailable"))
        assertEquals(1, service.requests.size)
    }

    @Test fun `JB-34 PICK-55 new runs outside the project have its worktrees read again and share one read`() {
        val service = FakeService()
        val catalog = Catalog("/project")
        val locations = Locations(catalog, FakeLink(service.calls), { it.run() }, Post { it() }, {}) {}
        fun reads() = service.requests.filter { it.args == listOf("host", listOf("/project")) }
        val running = mutableMapOf(AgentRun("host/a1", "first") to Folder("host", "/project/src"),
            AgentRun("peer/a1", "first") to Folder("peer", "/fix"))
        fun starts(id: String, path: String) {
            running[AgentRun("host/$id", "first")] = Folder("host", path)
            locations.resolve(running.toMap(), emptyList())
        }
        val (main, fix, later) = listOf("/project", "/fix", "/one").map { Folder("host", it) }
        val rows = listOf(place(MAIN, main, main.path), place(WORKTREE, fix, main.path))
        locations.refreshProject()
        assertTrue(service.requests.isEmpty())
        locations.connected("host")
        reads().single().reply.complete(rows.take(1))
        locations.resolve(running, listOf(Folder("host", "/saved")))
        assertEquals(1, reads().size)
        starts("a2", "/one")
        assertEquals(2, reads().size)
        starts("a3", "/two")
        starts("a4", fix.path)
        assertEquals(2, reads().size)
        reads().last().reply.completeExceptionally(refusal("Asleep.", "unavailable"))
        assertEquals(3, reads().size)
        reads().last().reply.complete(rows)
        assertTrue(catalog.inProject(Folder("host", "/fix/src")))
        // A worktree can take a path where another agent has worked before.
        starts("a5", later.path)
        assertEquals(4, reads().size)
        reads().last().reply.complete(rows + place(WORKTREE, later, main.path))
        assertTrue(catalog.inProject(later))
        locations.resolve(running, emptyList())
        assertEquals(4, reads().size)
    }

    @Test fun `JB-99 a project folder that is gone cannot hide the worktrees of the others`() {
        val service = FakeService()
        var changes = 0
        val log = mutableListOf<String>()
        val catalog = Catalog("/project")
        val locations = Locations(catalog, FakeLink(service.calls), { it.run() }, Post { it() }, Log { log.add(it) }) { changes++ }
        locations.connected("host")
        service.requests.single().reply.complete(listOf(place(MAIN, Folder("host", "/project"))))
        service.requests.clear()
        locations.rootsChanged(listOf("/deleted", "/other"))
        changes = 0
        val batch = service.requests.single()
        assertEquals(listOf("host", listOf("/project", "/deleted", "/other")), batch.args)
        batch.reply.completeExceptionally(refusal("No such folder.", "invalid_argument"))
        val (project, deleted, other) = service.requests.drop(1)
        val (main, lib) = listOf(Folder("host", "/project"), Folder("host", "/other"))
        val (fix, libFix) = listOf(Folder("host", "/trees/fix"), Folder("host", "/trees/other-fix"))
        other.reply.complete(listOf(place(MAIN, lib, lib.path), place(WORKTREE, libFix, lib.path)))
        deleted.reply.completeExceptionally(refusal("No such folder.", "invalid_argument"))
        assertEquals("The checkouts of /deleted could not be read: No such folder.", log.single())
        // Half an answer would take the other folder's worktrees off the list for a moment.
        assertEquals(0, changes)
        project.reply.complete(listOf(place(MAIN, main, main.path), place(WORKTREE, fix, main.path)))
        assertEquals(1, changes)
        assertTrue(catalog.inProject(fix) && catalog.inProject(libFix))
        assertEquals(listOf(Repository(main), Repository(lib)), listOf(fix, libFix).map(catalog::repository))
        locations.refreshProject()
        service.requests.last().reply.completeExceptionally(refusal("Asleep.", "unavailable"))
        assertTrue(catalog.inProject(fix))
        assertEquals(1, changes)
    }
}
