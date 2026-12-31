package facade.workspace

import facade.framework.AgentCalls
import facade.framework.AgentRecord
import facade.framework.AgentRef
import facade.framework.AgentRun
import facade.framework.AgentsSnapshot
import facade.framework.Failure
import facade.framework.FakeLink
import facade.framework.FakeService
import facade.framework.Folder
import facade.framework.Link
import facade.framework.ResumeTarget
import facade.framework.StartRequest
import facade.framework.StopOutcome
import facade.framework.agent
import facade.framework.obj
import facade.framework.refusal
import facade.shared.Notice
import facade.shared.Notices
import facade.shared.Words
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.EOFException
import java.util.Locale
import java.util.concurrent.CompletableFuture

class WorkspaceTest {
    private val service = FakeService()
    private val link = FakeLink<AgentCalls>(service.calls)
    private val storage = MemoryStorage()
    private val notices = mutableListOf<Notice>()
    private val told get() = notices.map { it.logText }
    private val opened = mutableListOf<String>()
    private var changes = 0
    private val terminals = object : AgentTerminals {
        override fun claim(): (AgentRecord) -> Unit = { opened.add("asked for " + it.key) }
        override fun reopen(agent: AgentRecord) { opened.add("behind " + agent.key) }
    }
    private val window = object : FakeWindow() {
        override fun changed() { changes++ }
        override fun launched() { opened.add("launched") }
        override fun showText(title: String, text: String) { opened.add("$title: $text") }
        override fun editSettings() { opened.add("settings") }
    }
    private val store by lazy { WorkspaceStore(storage, hasProject = true) }
    private val roster by lazy { Roster(store).apply { connected("local") } }
    private val workspace by lazy {
        Workspace(link, roster, store, Words(Locale.ENGLISH), Notices { notices.add(it) }, terminals, window)
    }
    private val ended = arrayOf("process" to "ended", "session" to "s1")

    private fun show(vararg agents: AgentRecord) = roster.snapshot(AgentsSnapshot(agents.toList(), emptyList()))
    private fun press(title: String) = notices.last().actions.single { it.title == title }.run()

    @Test fun `JB-11 a Pin refreshes the views only after the save succeeds`() {
        show(agent("a1"), agent("a2"))
        val run = AgentRun("local/a2", "first")
        workspace.pin(run, true)
        assertEquals(listOf("local/a2"), roster.pins)
        storage.broken = true
        workspace.pin(run, false)
        assertEquals(listOf("local/a2"), roster.pins)
        assertEquals(listOf("Facade Code could not unpin Nova: Read-only project. Fix the reported problem and try again."), told)
        assertEquals(1, changes)
        storage.broken = false
        workspace.pin(run.copy(started = "earlier"), false)
        assertEquals(listOf("local/a2"), roster.pins)
        assertTrue(service.requests.isEmpty())
        assertTrue(opened.isEmpty())
    }

    @Test fun `JB-6 a partly failed stop reports the rest once and only a confirmed stop clears a Pin`() {
        show(agent("a1"), agent("a2"), agent("a3", machine = "peer"))
        val runs = roster.all.map { it.run }
        workspace.pin(runs.first(), true)
        workspace.stopShown(runs, runs)
        val group = service.last("stop")
        assertEquals(listOf(AgentRef("local", "a2"), AgentRef("peer", "a3")), group.args.single())
        group.reply.complete(listOf(StopOutcome(AgentRef("local", "a2"), true), StopOutcome(AgentRef("peer", "a3"), false, "Asleep")))
        assertEquals("Could not stop Nova", notices.single().title)
        assertEquals("Asleep.", notices.single().text)
        assertEquals(listOf("Facade Code could not stop Nova: Asleep. Fix the reported problem and try again."), told)
        val unconfirmed = "Facade Code could not confirm whether Nova stopped. Check whether the agent is still running before trying again."
        workspace.stop(runs.first())
        service.last("stop").reply.complete(emptyList<StopOutcome>())
        workspace.stop(runs.first())
        service.last("stop").reply.completeExceptionally(EOFException("Gone"))
        assertEquals(listOf(unconfirmed, unconfirmed), told.drop(1))
        assertTrue(notices.drop(1).all { it.title == "Could not confirm whether Nova stopped" })
        assertEquals("Check whether the agent is still running before trying again.", notices[1].text)
        assertEquals("Gone. " + notices[1].text, notices[2].text)
        assertEquals(listOf("local/a1"), roster.pins)
        workspace.stop(runs.first())
        service.last("stop").reply.complete(listOf(StopOutcome(AgentRef("local", "a1"), true)))
        assertEquals(emptyList<String>(), roster.pins)
        assertEquals(3, notices.size)
    }

    @Test fun `JB-6 a stop with nothing left to stop asks for nothing`() {
        show(agent("a1"))
        val runs = roster.all.map { it.run }
        workspace.stopShown(runs, emptyList())
        workspace.stopShown(emptyList(), runs)
        roster.update(agent("a1", more = arrayOf("started_at" to "second")))
        workspace.stopShown(runs, runs)
        workspace.stop(runs.single())
        assertTrue(service.requests.isEmpty())
    }

    @Test fun `JB-6 JB-30 a stop that waited for the connection spares a newer run`() {
        show(agent("a1"), agent("a2"), agent("a3"))
        for (id in listOf("a1", "a2", "a3")) store.pin("local/$id", true)
        val runs = roster.all.map { it.run }
        val waiting = mutableListOf<() -> Unit>()
        val slow = object : Link<AgentCalls> {
            override val current get() = link.current
            override fun <T> ask(request: (AgentCalls) -> CompletableFuture<T>, failed: (Failure) -> Unit, repeat: Boolean, done: (T) -> Unit) {
                waiting.add { link.ask(request, failed, repeat, done) }
            }
        }
        val workspace = Workspace(slow, roster, store, Words(Locale.ENGLISH), Notices { notices.add(it) }, terminals, window)
        workspace.stopShown(runs, runs, pinned = true)
        workspace.stop(runs.first())
        show(agent("a1", more = arrayOf("started_at" to "second")), agent("a3"))
        waiting.forEach { it() }
        assertEquals(listOf(AgentRef("local", "a3")), service.requests.single().args.single())
        service.last("stop").reply.complete(listOf(StopOutcome(AgentRef("local", "a3"), true)))
        // The run that ended by itself is stopped too. The agent that somebody resumed keeps its Pin.
        assertEquals(listOf("local/a1"), roster.pins)
        assertTrue(notices.isEmpty())
    }

    @Test fun `JB-31 closing stops what the setting names and keeps the Pins`() {
        fun started(id: String, by: String, machine: String = "local") =
            agent(id, "/tmp", machine, "creator" to obj("machine_id" to "local", "agent_id" to by))
        show(agent("mine", "/tmp"), started("child", "mine"), started("grandchild", "child", "peer"), agent("pinned", "/tmp"),
            agent("here", "/src/app"), agent("other", "/tmp"))
        store.join("local/mine")
        workspace.pin(AgentRun("local/pinned", "first"), true)
        fun stopped(choice: StopOnClose): Set<String> {
            val before = service.requests.size
            val closing = workspace.close(choice)
            val request = service.requests.drop(before).singleOrNull()
            assertEquals(request == null, closing.isDone)
            return (request?.args?.single() as List<*>?).orEmpty().map { (it as AgentRef).agent }.toSet()
        }
        assertEquals(setOf("mine", "child", "grandchild", "pinned"), stopped(StopOnClose.DESCENDANTS))
        assertEquals("dismiss", service.requests.last().name)
        assertEquals(setOf("mine", "pinned"), stopped(StopOnClose.MEMBERS))
        assertEquals(setOf("here", "pinned"), stopped(StopOnClose.AUTO))
        assertEquals(emptySet<String>(), stopped(StopOnClose.NONE))
        roster.update(agent("child", more = arrayOf("process" to "ended")))
        assertEquals(setOf("mine", "grandchild", "pinned"), stopped(StopOnClose.DESCENDANTS))
        assertEquals(listOf("local/pinned"), store.pins)
        link.current = null
        assertEquals(emptySet<String>(), stopped(StopOnClose.DESCENDANTS))
        assertTrue(workspace.close(StopOnClose.DESCENDANTS).isCompletedExceptionally)
        assertFalse(workspace.close(StopOnClose.NONE).isCompletedExceptionally)
    }

    @Test fun `JB-31 closing also stops an agent that is still being started or resumed`() {
        storage.data = """{"pins":["peer/pinned","peer/next"]}"""
        show()
        workspace.restorePins()
        service.last("inspect").reply.complete(agent("pinned", "/tmp", "peer", *ended))
        val pinned = service.last("resume")
        workspace.start(StartRequest(Folder("local", "/tmp"), "claude", "", "", "1"), "Claude Code")
        workspace.resume(ResumeTarget.Agent(AgentRef("local", "gone")), "Sage")
        val closings = listOf(StopOnClose.MEMBERS, StopOnClose.AUTO).map(workspace::close)
        assertTrue(workspace.close(StopOnClose.NONE).isDone)
        fun stops() = service.requests.filter { it.name == "dismiss" }
        service.last("start").reply.complete(agent("new", "/tmp"))
        // Auto leaves an agent alone that runs outside the project.
        assertEquals(listOf(listOf(AgentRef("local", "new"))), stops().map { it.args.single() })
        service.last("resume").reply.completeExceptionally(refusal("No such agent", "not_found"))
        pinned.reply.complete(agent("pinned", "/tmp", "peer"))
        assertEquals(List(2) { listOf(AgentRef("peer", "pinned")) }, stops().drop(1).map { it.args.single() })
        assertTrue(closings.none { it.isDone })
        stops().forEach { it.reply.complete(Unit) }
        assertTrue(closings.all { it.isDone && !it.isCompletedExceptionally })
        service.last("inspect").reply.complete(agent("next", machine = "peer", more = ended))
        assertEquals(2, service.requests.count { it.name == "resume" })
    }

    @Test fun `JB-4 JB-32 Pins return in order behind the editor, as they run, by their record or as a new start`() {
        storage.data = """{"pins":["local/live","peer/live","peer/ended","peer/blank","peer/unpinned","not a reference"]}"""
        show(agent("live"))
        workspace.restorePins()
        assertEquals(listOf("behind local/live"), opened)
        fun lookup(id: String, vararg more: Pair<String, Any?>) {
            val request = service.last("inspect")
            assertEquals(AgentRef("peer", id), request.args.single())
            request.reply.complete(agent(id, "/tree", "peer", *more))
        }
        lookup("live")
        lookup("ended", *ended)
        val resume = service.last("resume")
        assertEquals(ResumeTarget.Agent(AgentRef("peer", "ended")), resume.args.single())
        assertEquals("behind peer/live", opened.last())
        resume.reply.complete(agent("ended", machine = "peer", more = arrayOf("started_at" to "second")))
        lookup("blank", "process" to "ended")
        val start = service.last("start").args.single() as StartRequest
        assertEquals(StartRequest(Folder("peer", "/tree"), "claude", "Nova", "", start.id), start)
        service.last("start").reply.complete(agent("fresh", machine = "peer"))
        store.unpin("peer/unpinned")
        lookup("unpinned", *ended)
        assertEquals(listOf("local/live", "peer/live", "peer/ended", "peer/fresh").map { "behind $it" }, opened)
        assertEquals(listOf("local/live", "peer/live", "peer/ended", "peer/fresh"), store.pins - "not a reference")
        assertTrue(notices.isEmpty())
    }

    @Test fun `JB-32 a Pin whose agent is still stopping resumes instead of showing the run that ends`() {
        storage.data = """{"pins":["local/a1","peer/a2"]}"""
        show()
        workspace.restorePins()
        // Both still run. This machine's list no longer has its agent, and peer has not sent a list yet.
        val (here, there) = service.requests.toList()
        here.reply.complete(agent("a1", more = arrayOf("session" to "s1")))
        there.reply.complete(agent("a2", machine = "peer"))
        assertEquals(ResumeTarget.Agent(AgentRef("local", "a1")), service.last("resume").args.single())
        assertEquals(listOf("behind peer/a2"), opened)
    }

    @Test fun `JB-32 a Pin whose record expired returns by what was saved with it`() {
        fun saved(cli: String, session: String) = """{"cli":"$cli","session":"$session","path":"/src","name":"Nova"}"""
        storage.data = """{"pins":["local/a1","local/a2","local/a3","local/a4"],"pinned":{
            "local/a1":${saved("claude", "s1")},"local/a2":${saved("codex", "")},"local/a3":${saved("claude", "s3")}}}"""
        show()
        workspace.restorePins()
        fun gone() = service.last("inspect").reply.completeExceptionally(
            refusal("No record", "not_found", obj("record_removal" to "expired")))
        gone()
        assertEquals(ResumeTarget.Session("local", "claude", "s1", "/src"), service.last("resume").args.single())
        service.last("resume").reply.complete(agent("b1"))
        gone()
        assertEquals("codex", (service.last("start").args.single() as StartRequest).cli)
        roster.update(agent("b3", more = arrayOf("session" to "s3")))
        service.last("start").reply.complete(agent("b2"))
        gone()
        gone()
        assertEquals(listOf("local/b1", "local/b2", "local/b3"), store.pins)
        assertEquals(store.pins.map { "behind $it" }, opened)
        assertEquals(1, service.requests.count { it.name == "resume" })
        assertTrue(notices.isEmpty())
    }

    @Test fun `JB-32 a Pin that cannot return offers Unpin, and leaves only with its session or its record`() {
        storage.data = """{"pins":["local/a1","local/a2","local/a3"]}"""
        show()
        workspace.restorePins()
        service.last("inspect").reply.completeExceptionally(refusal("Asleep."))
        assertEquals("Facade Code could not resume pinned agent a1: Asleep. " +
            "Fix the reported problem or select Unpin to stop this agent from resuming automatically.", told.single())
        assertEquals(listOf("local/a1", "local/a2", "local/a3"), store.pins)
        assertEquals("Could not resume pinned agent a1", notices.single().title)
        assertEquals("Asleep.", notices.single().text)
        press("Unpin")
        service.last("inspect").reply.complete(agent("a2", more = ended))
        service.last("resume").reply.completeExceptionally(refusal("No such session", "session_not_found"))
        assertEquals("Facade Code unpinned Nova because its saved session is no longer available. Start a new agent.", told.last())
        assertEquals("Nova was unpinned", notices.last().title)
        assertEquals("The saved session is no longer available. Start a new agent.", notices.last().text)
        assertEquals(Notice.Level.INFORMATION, notices.last().level)
        service.last("inspect").reply.completeExceptionally(
            refusal("No record", "not_found", obj("record_removal" to "removed")))
        assertEquals(emptyList<String>(), store.pins)
        assertEquals(2, notices.size)
    }

    @Test fun `JB-30 a resume whose answer is lost takes the agent that runs, or asks once more`() {
        show(agent("a1"))
        fun lose() = service.last("resume").reply.completeExceptionally(EOFException("Gone"))
        workspace.resume(ResumeTarget.Session("local", "claude", "s1", "/src"), "Fix login")
        roster.update(agent("a2", more = arrayOf("session" to "s1")))
        lose()
        assertEquals(listOf("launched", "asked for local/a2"), opened)
        assertEquals(1, service.requests.size)
        workspace.resume(ResumeTarget.Agent(AgentRef("local", "a3")), "Sage")
        lose()
        assertEquals(3, service.requests.size)
        lose()
        assertEquals(3, service.requests.size)
        assertEquals("Facade Code could not resume Sage: Gone. Fix the reported problem and try again.", told.single())
    }

    private fun refuse(problem: String, execution: String = "not_executed", reason: String = "unavailable") =
        service.last("resume").reply.completeExceptionally(refusal(problem, reason, obj("execution" to execution)))

    @Test fun `JB-30 AGENT-25 a resume whose outcome on another machine is unknown is asked once more`() {
        val target = ResumeTarget.Agent(AgentRef("peer", "a1"))
        show()
        fun lose() {
            roster.update(agent("a1", machine = "peer", more = ended))
            workspace.resume(target, "Juno")
            refuse("gpu: Lost. The result is unknown.", "outcome_unknown")
            assertEquals(target, service.last("resume").args.single())
        }
        lose()
        service.last("resume").reply.complete(agent("a1", machine = "peer"))
        // The first attempt worked. The list of agents tells, or the machine itself if its list is not here yet.
        lose()
        roster.update(agent("a1", machine = "peer"))
        refuse("Juno is already running.")
        lose()
        refuse("Juno is already running.")
        service.last("inspect").reply.complete(agent("a1", machine = "peer"))
        assertEquals(3, opened.count { it == "asked for peer/a1" })
        assertTrue(told.isEmpty())
        lose()
        refuse("gpu: Away. The request did not run.")
        service.last("inspect").reply.completeExceptionally(refusal("gpu: Away.", "unavailable"))
        lose()
        refuse("gpu: Away. The request did not run.")
        service.last("inspect").reply.complete(agent("a1", machine = "peer", more = ended))
        assertEquals(List(2) { "gpu: Lost. The result is unknown." }, notices.map { it.text })
        assertEquals(10 to 3, service.requests.count { it.name == "resume" } to service.requests.count { it.name == "inspect" })
    }

    @Test fun `JB-32 AGENT-25 a Pin takes the agent that its first resume started, although the second is refused`() {
        storage.data = """{"pins":["peer/a1"],"pinned":{"peer/a1":{"cli":"claude","session":"s1","path":"/src","name":"Nova"}}}"""
        show()
        workspace.restorePins()
        service.last("inspect").reply.completeExceptionally(refusal("No record", "not_found"))
        refuse("gpu: Lost. The result is unknown.", "outcome_unknown")
        roster.update(agent("a2", machine = "peer", more = arrayOf("session" to "s1")))
        refuse("This session is already open in another agent.", reason = "refused")
        assertEquals(listOf("behind peer/a2"), opened)
        assertEquals(listOf("peer/a2"), store.pins)
        assertTrue(notices.isEmpty())
    }

    @Test fun `JB-34 a start that the settings prevent opens them, but only those of this machine`() {
        val invalid = refusal("Unknown key 'progam'", "configuration_invalid")
        fun start(machine: String) {
            workspace.start(StartRequest(Folder(machine, "/src"), "claude", "", "", "1"), "Claude Code")
            service.last("start").reply.completeExceptionally(invalid)
        }
        show()
        start("local")
        assertEquals("Facade Code could not start Claude Code: Unknown key 'progam'. " +
            "Select Edit in facade.json to correct the configuration.", told.single())
        assertEquals("Could not start Claude Code", notices.single().title)
        assertEquals("Unknown key 'progam'.", notices.single().text)
        press("Edit in facade.json")
        assertEquals(listOf("settings"), opened)
        start("peer")
        assertTrue(notices.last().actions.isEmpty())
        workspace.start(StartRequest(Folder("local", "/src"), "claude", "", "", "2"), "Claude Code")
        service.last("start").reply.complete(agent("a1"))
        assertEquals(listOf("local/a1"), store.members)
        assertEquals(listOf("launched", "asked for local/a1"), opened.drop(1))
    }

    @Test fun `JB-35 only a crash in this project is told, once, with what can be done about it`() {
        fun crashed(id: String, path: String = "/src", vararg more: Pair<String, Any?>) = agent(id, path, "local",
            "process" to "ended", "state_detail" to obj("how" to "crashed"), *more)
        fun report(agent: AgentRecord) {
            workspace.ended(agent)
            roster.update(agent)
        }
        show(agent("a1"), agent("a2"), agent("a3", "/tmp"), agent("a4"), agent("a5", "/tmp"))
        store.join("local/a5")
        val first = crashed("a1", more = arrayOf("session" to "s1", "exit" to obj("code" to 137)))
        repeat(2) { report(first) }
        assertEquals("Nova ended unexpectedly", notices.single().title)
        assertEquals("Exit code 137", notices.single().text)
        assertEquals("Nova ended unexpectedly: exit code 137. Select Resume to continue, or View Output for details.", told.single())
        press("Resume")
        assertEquals(ResumeTarget.Agent(AgentRef("local", "a1")), service.last("resume").args.single())
        press("View Output")
        service.last("screen").reply.complete("Out of memory")
        assertEquals("Nova · Output: Out of memory", opened.last())
        report(crashed("a2", more = arrayOf("exit" to obj("signal" to "SIGKILL"))))
        assertEquals("Nova ended unexpectedly: stopped by signal SIGKILL. Select View Output for details.", told.last())
        assertEquals("Stopped by signal SIGKILL", notices.last().text)
        assertEquals(listOf("View Output"), notices.last().actions.map { it.title })
        report(crashed("a3", "/tmp"))
        report(agent("a4", more = ended))
        assertEquals(2, notices.size)
        report(crashed("a5", "/tmp"))
        assertEquals("Nova ended unexpectedly. Select View Output for details.", told.last())
        assertEquals("Nova ended unexpectedly", notices.last().title)
        assertEquals("", notices.last().text)
    }

    @Test fun `JB-2 rename skips an unchanged name and a run that has been replaced`() {
        show(agent("a1"))
        val run = roster.all.single().run
        workspace.rename(run, "Nova")
        workspace.rename(run.copy(started = "earlier"), "Sage")
        assertTrue(service.requests.isEmpty())
        workspace.rename(run, "")
        assertEquals(listOf(AgentRef("local", "a1"), ""), service.last("rename").args)
    }
}
