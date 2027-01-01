package facade.launch

import facade.framework.CliAnswer
import facade.framework.CliRecord
import facade.framework.Encode
import facade.framework.FakeLink
import facade.framework.FakeService
import facade.framework.Folder
import facade.framework.Installation
import facade.framework.LaunchCalls
import facade.framework.MachineRecord
import facade.framework.MachineState
import facade.framework.Removal
import facade.framework.RemovalStep
import facade.framework.SavedConnection
import facade.framework.StartRequest
import facade.framework.refusal
import facade.shared.Log
import facade.shared.Notice
import facade.shared.Notices
import facade.shared.Post
import facade.shared.Words
import facade.terminal.CommandTerminal
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.file.Files
import java.nio.file.Path
import java.util.Locale

class LauncherTest {
    private val starts = mutableListOf<StartRequest>()
    private val notices = mutableListOf<Notice>()
    private val told get() = notices.map { it.logText }
    private var edits = 0
    private val service = FakeService()

    private fun launcher(project: String? = null): Launcher {
        val catalog = Catalog(project).apply { connected("local") }
        val link = FakeLink<LaunchCalls>(service.calls)
        val post = Post { it() }
        return Launcher(link, catalog, Locations(catalog, link, { it.run() }, post, Log {}) {}, "/home", { it.run() }, post,
            Words(Locale.ENGLISH), Notices { notices.add(it) }, Log {}, { edits++ }) { request, _ -> starts.add(request) }
    }

    @Test fun `JB-15 use the named checkout or a valid project and fall back to home`() {
        val root = Files.createTempDirectory("facade-project")
        try {
            val folder = Folder("peer", "/code/branch")
            val opened = mutableListOf<Folder>()
            launcher(root.toString()).draft(folder) { opened.add(it.folder) }
            launcher(root.toString()).draft(null) { opened.add(it.folder) }
            launcher(root.resolve("missing").toString()).draft(null) { opened.add(it.folder) }
            launcher(null).draft(null) { opened.add(it.folder) }
            val home = Folder("local", "/home")
            assertEquals(listOf(folder, Folder("local", root.toString()), home, home), opened)
        } finally {
            Files.delete(root)
        }
    }

    @Test fun `JB-15 JB-17 only a current choice can start and it uses the exact worktree once`() {
        val launcher = launcher()
        val worktree = Folder("peer", "/code/branch")
        val draft = LaunchDraft(worktree)
        val cli = CliRecord("sample", "Sample", true)
        val stale = CliList(draft.revision, listOf(cli))
        draft.select(Folder("local", "/code/branch"))
        draft.select(worktree)
        launcher.start(draft, stale, cli, "Alice")
        val latest = CliList(draft.revision, listOf(cli))
        launcher.start(draft, latest, cli.copy(id = "other"), "Alice")
        assertTrue(starts.isEmpty())
        repeat(2) { launcher.start(draft, latest, cli, " Alice ") }
        assertEquals(worktree, starts.single().folder)
        assertEquals("Alice", starts.single().name)
        assertEquals(cli.id, starts.single().cli)
    }

    @Test fun `JB-15 a CLI list for a location that the person left never replaces the current one`() {
        val launcher = launcher()
        val here = Folder("local", "/project")
        val peer = Folder("peer", "/project")
        val draft = LaunchDraft(here)
        val shown = mutableListOf<CliList>()
        fun ask() = launcher.clis(draft, shown::add)
        ask()
        draft.select(peer)
        ask()
        draft.select(here)
        ask()
        val (first, second, third) = service.requests
        assertEquals(listOf(here, peer, here), service.requests.map { it.args.single() })
        val clis = listOf(CliRecord("missing", "Missing", false), CliRecord("codex", "Codex", true), CliRecord("claude", "Claude", true))
        third.reply.complete(CliAnswer(clis))
        first.reply.complete(CliAnswer(emptyList()))
        second.reply.completeExceptionally(IllegalStateException("Too late"))
        assertEquals(listOf("codex", "claude"), shown.single().clis.map { it.id })
        assertEquals("", shown.single().problem)
        launcher.start(draft, shown.single(), clis.first(), "")
        assertTrue(starts.isEmpty())
        launcher.start(draft, shown.single(), clis.last(), "")
        assertEquals(here to "claude", starts.single().let { it.folder to it.cli })
        assertTrue(notices.isEmpty())
    }

    private fun Launcher.list(folder: Folder, answer: (FakeService.Request) -> Unit): CliList {
        lateinit var list: CliList
        clis(LaunchDraft(folder)) { list = it }
        answer(service.last("clis"))
        return list
    }

    @Test fun `JB-15 no usable CLI names the machine and offers the settings file only on this one`() {
        val launcher = launcher()
        val here = launcher.list(Folder("local", "/project")) { it.reply.complete(CliAnswer(emptyList())) }
        assertTrue(here.offerSettings && here.problem.contains("this machine"))
        val peer = launcher.list(Folder("office-pc", "/project")) { it.reply.complete(CliAnswer(emptyList())) }
        assertFalse(peer.offerSettings)
        assertTrue(peer.problem.contains("office-p"))
    }

    @Test fun `JB-34 a CLI that this machine's settings disable says why, once, where they can be corrected`() {
        val launcher = launcher()
        val answer = CliAnswer(listOf(CliRecord("claude", "Claude", true), CliRecord("mine", "Mine", false, "mine: unknown type 'x'."),
            CliRecord("codex", "Codex", false)), "Unknown key 'cli'.")
        for (machine in listOf("peer", "local", "local")) {
            val list = launcher.list(Folder(machine, "/project")) { it.reply.complete(answer) }
            assertEquals(listOf("claude"), list.clis.map { it.id })
            assertEquals("", list.problem)
        }
        assertEquals(listOf("mine: unknown type 'x'.", "Unknown key 'cli'."), told)
        assertTrue(notices.all { it.level == Notice.Level.WARNING && it.title == "Invalid CLI settings in facade.json" })
        assertEquals(told, notices.map { it.text })
        notices.first().actions.single().run()
        assertEquals(1, edits)
    }

    @Test fun `JB-34 a list that fails to load names the folder only if this machine cannot read it`() {
        val launcher = launcher()
        fun problem(folder: Folder) = launcher.list(folder) { it.reply.completeExceptionally(refusal("Broken")) }.problem
        assertEquals("Facade Code could not load the CLI list on this machine. Run New Agent to try again.", problem(Folder("local", "/")))
        assertEquals("Facade Code could not read the selected folder. Select Location to choose another folder.",
            problem(Folder("local", "/no/such/folder")))
        assertEquals("Facade Code could not load the CLI list on peer. Run New Agent to try again.", problem(Folder("peer", "/no/such/folder")))
        assertTrue(notices.isEmpty())
    }

    @Test fun `JB-15 a location round trip invalidates earlier launches and resets worktree options`() {
        val local = Folder("host", "/project")
        val remote = Folder("remote", "/data/project")
        fun visited() = LaunchDraft(local).apply { select(remote, "work") }
        val request = Encode.start(requireNotNull(visited().run { submit(revision, "test", "  Sage  ") }), "host")
        assertEquals("Sage", request["name"].asString)
        assertEquals("work", request["worktree"].asString)
        assertEquals("remote", request["scope"].asJsonObject["machine"].asString)
        assertEquals(remote.path, request["folder"].asString)
        val draft = visited()
        val revision = draft.revision
        draft.select(local)
        assertNotEquals(revision, draft.revision)
        assertNull(draft.submit(revision, "test", ""))
        val next = Encode.start(requireNotNull(draft.submit(draft.revision, "test", " ")), "host")
        assertEquals("local", next["scope"].asJsonObject["kind"].asString)
        assertFalse(next.has("name"))
        assertFalse(next.has("worktree"))
        assertNotEquals(next["request_id"], request["request_id"])
    }

    @Test fun `SET-2 the settings file is written once when missing and a wrong path is reported`() {
        val tried = mutableListOf<String>()
        var exists = false
        val settings = SettingsFile(FakeLink(service.calls), { path, done -> tried.add(path.toString()); done(exists) },
            Words(Locale.ENGLISH), Notices { notices.add(it) })
        fun open(path: String) {
            settings.open()
            service.last("settingsFile").reply.complete(path)
        }
        open("/home/facade.json")
        exists = true
        service.last("writeSettings").reply.complete(Unit)
        assertEquals(listOf("/home/facade.json", "/home/facade.json"), tried)
        assertTrue(notices.isEmpty())
        open("facade.json")
        assertEquals(2, tried.size)
        assertEquals(1, notices.size)
        assertEquals("Could not find facade.json", notices.single().title)
        assertEquals("Open the file manually from your Facade Code data folder.", notices.single().text)
        settings.open()
        service.last("settingsFile").reply.completeExceptionally(refusal("Unavailable"))
        assertEquals("Could not open facade.json", notices.last().title)
        assertEquals("Unavailable.", notices.last().text)
        assertEquals(1, service.requests.count { it.name == "writeSettings" })
    }

    private val catalog = Catalog(null).apply { connected("local") }
    private val commands = mutableListOf<List<String>>()
    private val environments = mutableListOf<Map<String, String>>()
    private val machines by lazy {
        val terminal = object : CommandTerminal {
            override fun run(title: String, command: List<String>, environment: () -> Map<String, String>,
                             ended: () -> Unit, failed: (Throwable) -> Unit) {
                commands.add(command)
                environments.add(environment())
                ended()
            }
        }
        val installation = Installation(Path.of("/plugin/bin"), "/home/facade", Words(Locale.ENGLISH)) {
            mapOf("PATH" to "/usr/bin", "FACADE_AGENT" to "a1")
        }
        Machines(FakeLink(service.calls), catalog, installation, terminal, Words(Locale.ENGLISH), Notices { notices.add(it) })
    }

    @Test fun `PICK-53 adding and signing in run the packaged program with separate arguments`() {
        val add = listOf("/plugin/bin/facade", "machine", "add")
        machines.add(listOf("me@host; reboot", "--bidirectional"))
        assertEquals(add + listOf("--bidirectional", "me@host; reboot"), commands.single())
        assertEquals(mapOf("PATH" to "/usr/bin", "FACADE_HOME" to "/home/facade"), environments.single())
        catalog.machines(listOf(
            MachineRecord("local", "Mac", MachineState.ONLINE, listOf(
                SavedConnection("office", "local", listOf("machine", "add", "me@office"), "me@office"), SavedConnection("lab", "office", null))),
            MachineRecord("office", "", MachineState.SIGN_IN), MachineRecord("lab", "Lab", MachineState.SLEEPING)))
        lateinit var rows: List<MachineRow>
        machines.list { rows = it }
        assertEquals(listOf("Mac", "Lab", "office"), rows.map { it.name })
        assertEquals(listOf("Online", "Sleeping", "Sign-in required"), rows.map { it.status })
        assertEquals(listOf("Local", "", "me@office"), rows.map { it.detail })
        assertEquals(listOf(false, false, true), rows.map { it.saved })
        rows.forEach(machines::signIn)
        assertEquals(add + "me@office", commands.last())
        assertEquals(2, commands.size)
        assertTrue(service.requests.isEmpty() && notices.isEmpty())
    }

    @Test fun `PICK-52 removing a machine tells what may still give access`() {
        val lab = MachineRow("lab-id", "Lab", local = false, detail = "", status = "", signIn = null, saved = true)
        fun remove(both: Boolean, removal: Removal): List<String> {
            notices.clear()
            machines.remove(lab, both)
            assertEquals(listOf("lab-id", both), service.last("removeMachine").args)
            service.last("removeMachine").reply.complete(removal)
            return told
        }
        val answered = RemovalStep("answered")
        val done = RemovalStep("removed")
        val failed = RemovalStep("failed", "Read-only file.")
        assertEquals(emptyList<String>(), remove(true, Removal(answered, done, done, done)))
        assertEquals(listOf("Removed the connection to Lab. The remote machine rejected this machine’s SSH key, " +
            "so Facade Code could not verify the remote settings."), remove(true, Removal(RemovalStep("refused"), access = done)))
        assertEquals(listOf("Removed the connection to Lab. Facade Code could not remove this machine’s SSH key from Lab: " +
            "Read-only file. The key may still work."), remove(false, Removal(answered, failed)))
        val silent = remove(true, Removal(RemovalStep("no_answer", "Timed out."), access = failed))
        assertEquals(listOf("SSH key from Lab: Timed out", "connection from Lab to this machine: Timed out",
            "SSH access from Lab to this machine: Read-only file"), silent.map { it.substringAfter("remove this machine’s ")
                .substringAfter("remove the ").substringAfter("revoke ").substringBefore(". ").trimEnd('.') })
        assertTrue(silent.last().endsWith("Run 'facade machine remove --bidirectional lab-id' in a terminal."))
        assertEquals(listOf(Notice.Level.WARNING, Notice.Level.WARNING, Notice.Level.ERROR), notices.map { it.level })
        assertEquals(listOf("Could not remove the SSH key from Lab", "Could not confirm removal of the connection from Lab",
            "Could not revoke SSH access from Lab"), notices.map { it.title })
        assertEquals("The saved connection was removed. Timed out. The key may still work.", notices.first().text)
        assertTrue(notices.last().text.endsWith("Run 'facade machine remove --bidirectional lab-id' in a terminal."))
        service.last("removeMachine")
        notices.clear()
        machines.remove(lab, false)
        service.last("removeMachine").reply.completeExceptionally(refusal("Busy"))
        assertEquals("Could not remove the connection to Lab", notices.single().title)
        assertEquals("Busy.", notices.single().text)
        assertEquals(listOf("Facade Code could not remove the connection to Lab: Busy. Fix the reported problem and try again."), told)
    }
}
