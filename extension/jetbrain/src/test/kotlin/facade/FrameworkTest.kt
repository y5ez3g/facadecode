package facade

import com.google.gson.JsonParser
import com.jediterm.core.util.TermSize
import facade.framework.AgentProcess
import facade.framework.AgentRecord
import facade.framework.AgentRef
import facade.framework.AgentsChange
import facade.framework.AgentsSnapshot
import facade.framework.Encode
import facade.framework.FakeLink
import facade.framework.Folder
import facade.framework.FrameworkPeer
import facade.framework.Installation
import facade.framework.ResumeTarget
import facade.framework.StartRequest
import facade.framework.nativeTarget
import facade.framework.obj
import facade.shared.Log
import facade.shared.Notices
import facade.shared.Words
import facade.terminal.Attach
import facade.workspace.AgentTerminals
import facade.workspace.FakeWindow
import facade.workspace.MemoryStorage
import facade.workspace.ResumeResults
import facade.workspace.ResumeSearch
import facade.workspace.Roster
import facade.workspace.Workspace
import facade.workspace.WorkspaceStore
import facade.workspace.resumableHere
import org.junit.After
import org.junit.Assert.*
import org.junit.Test
import java.nio.file.Files
import java.nio.file.Path
import java.util.Locale
import java.util.UUID
import java.util.concurrent.CompletableFuture
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

// JB-22, DEV-30. Use the CLI IDs of the shared icon catalog in both the fixture and its artwork tests.
internal val builtInClis: Set<String> by lazy {
    val manifest = JsonParser.parseString(Files.readString(Path.of("../vscode/package.json"))).asJsonObject
    manifest.getAsJsonObject("contributes").getAsJsonObject("icons").keySet()
        .filter { it.startsWith("facade-cli-") }.map { it.removePrefix("facade-cli-") }.toSet()
        .also { require("claude" in it && "kimi" in it) }
}

class FrameworkTest {
    @Test(timeout = 5000)
    fun `JB-3 cancelling a blocked terminal reader signals EOF and detaches exactly once`() {
        var closes = 0
        val terminal = Attach(AgentRef("local", "a1"), "Test") { closes++ }
        val result = CompletableFuture<Int>()
        val reader = Thread.ofPlatform().daemon().start {
            try { result.complete(terminal.read(CharArray(4), 0, 4)) }
            catch (failure: Exception) { result.completeExceptionally(failure) }
        }
        reader.interrupt()
        assertEquals(-1, result.get(3, TimeUnit.SECONDS))
        terminal.close()
        assertEquals(1, closes)
        assertFalse(terminal.isConnected)
    }

    @Test(timeout = 20000)
    fun `JB-30 the bundled build is offered once and a refusal does not stop the connection`() {
        val bin = Files.createTempDirectory("facade-bin-")
        try {
            for (name in listOf("facade", "facade-mcp")) {
                Files.writeString(bin.resolve(name), "#!/bin/sh\necho \"\$@\" >> \"\$0.log\"\necho 'A newer build is selected' >&2\nexit 1\n")
                check(bin.resolve(name).toFile().setExecutable(true))
            }
            Files.writeString(bin.resolve("VERSION"), "0.0.1\n")
            val log = mutableListOf<String>()
            val setup = Installation(bin, bin.resolve("home").toString(), Words(Locale.ENGLISH), Log { log.add(it) })
            repeat(2) { assertThrows(IllegalStateException::class.java) { setup.connect() } }
            assertEquals(listOf("daemon --takeover", "daemon --detach", "daemon --detach"), Files.readAllLines(bin.resolve("facade.log")))
            assertEquals("Facade Framework 0.0.1 was not selected: A newer build is selected", log.single())
        } finally {
            for (name in listOf("facade", "facade-mcp", "facade.log", "VERSION")) Files.deleteIfExists(bin.resolve(name))
            Files.delete(bin)
        }
    }

    @Test fun `JB-42 each supported OS and CPU finds its own programs`() {
        assertEquals("darwin-arm64", nativeTarget("Mac OS X", "aarch64"))
        assertEquals("darwin-x64", nativeTarget("Mac OS X", "x86_64"))
        assertEquals("linux-arm64", nativeTarget("Linux", "aarch64"))
        assertEquals("linux-x64", nativeTarget("Linux", "amd64"))
    }

    @Test fun `JB-33 TAB-40 agents get the environment of the IDE without what started it`() {
        fun environment(vararg own: Pair<String, String>) =
            Installation(Path.of("/plugin/bin"), "/home/facade", Words(Locale.ENGLISH)) { mapOf(*own) }.agentEnvironment()
        assertEquals(mapOf("PATH" to "/tools", "FACADE_HOME" to "/home/facade", "CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL" to "1"),
            environment("PATH" to "/tools", "TERM_PROGRAM" to "Apple_Terminal", "TERM_PROGRAM_VERSION" to "470",
                "FACADE_AGENT" to "a1", "FACADE_RUN" to "r1", "FACADE_RUN_TOKEN" to "secret"))
        assertEquals("0", environment("CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL" to "0")["CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL"])
    }

    @Test(timeout = 60000)
    fun `JB-1 JB-2 JB-3 JB-6 a watched agent accepts input, detaches, stops and resumes by exact reference`() {
        val home = Files.createTempDirectory(Path.of(requireNotNull(System.getenv("FACADE_HOME"))), "jb-")
        started = home
        val setup = Installation(Path.of("../bin").toAbsolutePath().normalize(), home.toString(), Words(Locale.ENGLISH))
        val fixture = Path.of("../test/fakeCli.ts").toAbsolutePath().normalize()
        require(Files.isRegularFile(fixture)) { "Missing shared fixture $fixture" }
        val fake = home.resolve("fake-cli")
        Files.writeString(fake, "#!/bin/sh\nexec node \"\$FIXTURE\" \"\$@\"\n")
        check(fake.toFile().setExecutable(true))
        val clis = builtInClis.associateWith { obj("enabled" to false) }.toMutableMap()
        clis["claude"] = obj("program" to fake.toString(), "env" to obj(
            "FIXTURE" to fixture.toString(), "HOME" to home.toString(), "FACADE_IT_AS" to "claude",
            "FACADE_IT_RECORD" to home.resolve("events").toString(),
            "CLAUDE_CONFIG_DIR" to home.resolve("claude").toString()))
        Files.writeString(home.resolve("facade.json"), obj("clis" to clis).toString())
        setup.connect().use { link ->
            val local = link.hello(setup.build).get()
            val peer = FrameworkPeer(link, local)
            val service = peer.daemon
            fun <T> CompletableFuture<T>.now(): T = get(15, TimeUnit.SECONDS)
            val folder = Folder(local, home.toString())
            assertEquals("claude", service.clis(folder).now().clis.single().id)
            val events = LinkedBlockingQueue<Any>()
            peer.watchAgents(events::add, events::add)
            assertTrue((events.poll(5, TimeUnit.SECONDS) as AgentsSnapshot).agents.isEmpty())
            fun start(name: String) =
                service.start(StartRequest(folder, "claude", name, "", UUID.randomUUID().toString())).now()
            val agent = start("Nova")
            val ref = agent.ref
            fun inspect() = service.inspect(ref).now()
            fun stop(refs: List<AgentRef>) = service.stop(refs).now()
            val terminal = Attach(ref, "Test") {}
            try {
                assertEquals(ref, (events.poll(5, TimeUnit.SECONDS) as AgentsChange.Updated).agent.ref)
                service.rename(ref, "Sage").now()
                assertEquals("Sage", inspect().display)
                terminal.resize(TermSize(94, 30))
                terminal.bind(service)
                val output = StringBuilder()
                val chunk = CharArray(2048)
                while ("fake agent ready" !in output) {
                    val count = terminal.read(chunk, 0, chunk.size)
                    check(count > 0)
                    output.append(chunk, 0, count)
                }
                terminal.write("Hello, 世界\r")
                val received = home.resolve("events.received.#" + ref.agent)
                val session = waitFor {
                    val id = inspect().session
                    id.takeIf { it.isNotEmpty() && Files.exists(received) && Files.readString(received).contains("Hello, 世界") }
                }
                val target = obj("target" to Encode.ref(ref))
                fun viewers() = link.call("agent.inspect", target).now()["viewers"].asJsonArray.map { it.asString }
                assertEquals(listOf("Test"), viewers())
                terminal.close()
                waitFor { viewers().takeIf { it.isEmpty() } }
                assertEquals(AgentProcess.RUNNING, inspect().process)
                val others = mutableListOf<AgentRecord>()
                try {
                    for (name in listOf("First", "Second")) others.add(start(name))
                    val store = WorkspaceStore(MemoryStorage(), hasProject = false)
                    val roster = Roster(store).apply { connected(local) }
                    roster.snapshot(AgentsSnapshot(others + agent, emptyList()))
                    store.pin(agent, true)
                    val listed = roster.all.map { it.run }
                    val stopped = CompletableFuture<Unit>()
                    val idle = object : AgentTerminals {
                        override fun claim(): (AgentRecord) -> Unit = {}
                        override fun reopen(agent: AgentRecord) = Unit
                    }
                    val window = object : FakeWindow() {
                        override fun changed() { stopped.complete(Unit) }
                    }
                    Workspace(FakeLink(service), roster, store, Words(Locale.ENGLISH),
                        Notices { stopped.completeExceptionally(AssertionError(it.text)) }, idle, window)
                        .stopShown(listed, listed)
                    stopped.now()
                    for (other in others) assertEquals(AgentProcess.ENDED, service.inspect(other.ref).now().process)
                    assertEquals(AgentProcess.RUNNING, inspect().process)
                } finally {
                    if (others.isNotEmpty()) stop(others.map { it.ref })
                }
                assertEquals(ref, stop(listOf(ref)).single().ref)
                val here = Folder(local, home.toRealPath().toString())
                val elsewhere = Folder(local, Files.createDirectory(home.resolve("other")).toRealPath().toString())
                assertTrue(service.resumableHere(elsewhere).now().isEmpty())
                assertTrue(service.resumableHere(here).now().any { it.target == ResumeTarget.Agent(ref) })
                val found = CompletableFuture<ResumeResults>()
                ResumeSearch(FakeLink(service), home.toString()).everywhere(local, listOf("missing-test-machine")) {
                    if (!it.waiting) found.complete(it)
                }
                val candidate = found.now().items.single { it.target == ResumeTarget.Agent(ref) }
                val resumed = service.resume(candidate.target).now()
                assertEquals(ref, resumed.ref)
                assertEquals(session, waitFor { inspect().session.ifEmpty { null } })
                waitFor { service.screen(ref).now().takeIf { "fake agent ready" in it } }
                service.dismiss(listOf(ref)).now()
                waitFor { inspect().takeIf { it.process == AgentProcess.ENDED } }
                assertNull(inspect().crash)
                assertTrue(stop(listOf(ref)).single().stopped)
            } finally {
                terminal.close()
                stop(listOf(ref))
            }
        }
    }

    private var started: Path? = null

    // DEV-29. A service outlives its last client for a while. End this one before its home goes.
    @After fun endService() {
        val home = started ?: return
        waitFor {
            ProcessHandle.allProcesses().filter { it.info().command().orElse("").startsWith("$home/") }.toList()
                .onEach(ProcessHandle::destroy).isEmpty().takeIf { it }
        }
    }

    private fun <T> waitFor(check: () -> T?): T {
        repeat(200) { check()?.let { return it }; Thread.sleep(50) }
        error("Timed out waiting for the isolated agent")
    }
}
