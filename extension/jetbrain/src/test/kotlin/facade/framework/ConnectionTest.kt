package facade.framework

import com.google.gson.JsonParser
import facade.shared.Log
import facade.shared.Post
import facade.shared.Words
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.EOFException
import java.io.IOException
import java.net.StandardProtocolFamily.UNIX
import java.net.UnixDomainSocketAddress
import java.nio.ByteBuffer
import java.nio.channels.Channels
import java.nio.channels.ServerSocketChannel
import java.nio.channels.SocketChannel
import java.nio.file.Files
import java.nio.file.Path
import java.util.Locale
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ExecutionException
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit.SECONDS

class ConnectionTest {
    @Test fun `JB-28 only a saved SSH connection has a display destination`() {
        val machine = Decode.machine(JsonParser.parseString("""{"connections":[
            {"kind":"saved","transport":{"kind":"ssh","ssh_destination":"dev@studio","args":["-p","2222"]}},
            {"kind":"saved","transport":{"kind":"other","ssh_destination":"ignore"}},
            {"kind":"saved"},
            {"kind":"transient","transport":{"kind":"ssh","ssh_destination":"other"}}
        ]}""").asJsonObject)
        assertEquals(listOf("dev@studio", "", ""), machine.connections.map { it.destination })
    }

    private fun exchange(block: (Framework, SocketChannel) -> Unit) {
        // Keep the path below the Unix socket limit, even in a long checkout.
        val dir = Files.createTempDirectory(Path.of("/tmp"), "facade-link-")
        val socket = dir.resolve("test.sock")
        try {
            val address = UnixDomainSocketAddress.of(socket)
            ServerSocketChannel.open(UNIX).use { server ->
                server.bind(address)
                Framework(SocketChannel.open(address), Words(Locale.SIMPLIFIED_CHINESE)).use { link ->
                    server.accept().use { peer -> block(link, peer) }
                }
            }
        } finally {
            Files.deleteIfExists(socket)
            Files.deleteIfExists(dir)
        }
    }

    @Test(timeout = 10000)
    fun `JB-2 JB-15 Resume keeps local saved sessions separate from a machine's ended agents`() {
        exchange { link, peer ->
            val frames = Channels.newInputStream(peer).bufferedReader()
            val calls = DaemonCalls(link, "here")
            fun args(query: ResumeQuery): com.google.gson.JsonObject {
                calls.resumable(query)
                val request = JsonParser.parseString(frames.readLine()).asJsonObject.child("params")
                assertEquals("agent.resume_list", request.text("op"))
                return request.child("args")
            }
            assertEquals(obj("scope" to obj("kind" to "machine", "machine" to "here")),
                args(ResumeQuery.Agents("here")))
            assertEquals(obj("scope" to obj("kind" to "local"), "folder_scope" to "cwd"),
                args(ResumeQuery.Sessions(null)))
            assertEquals(obj("scope" to obj("kind" to "machine", "machine" to "peer"),
                "folder" to "/work/tree", "folder_scope" to "cwd"), args(ResumeQuery.Here(Folder("peer", "/work/tree"))))
        }
    }

    @Test(timeout = 10000)
    fun `JB-1 DEV-18 a snapshot and change in the same read stay ordered and a lost connection ends pending calls`() {
        exchange { link, peer ->
            val frames = Channels.newInputStream(peer).bufferedReader()
            val events = LinkedBlockingQueue<String>()
            link.watch("agents", obj(), Framework.Watch(
                { _, view -> events.add(view.child("snapshot").text("name")) },
                { events.add(it.text("name")) },
                { events.add("ended") }
            ))
            val request = JsonParser.parseString(frames.readLine()).asJsonObject
            assertEquals("watch", request.text("method"))
            val reply = obj("jsonrpc" to "2.0", "id" to request["id"],
                "result" to obj("watch" to 42, "snapshot" to obj("name" to "snapshot")))
            val change = obj("jsonrpc" to "2.0", "method" to "changed",
                "params" to obj("watch" to 42, "change" to obj("name" to "update")))
            val bytes = ByteBuffer.wrap("$reply\n$change\n".toByteArray())
            while (bytes.hasRemaining()) peer.write(bytes)
            assertEquals("snapshot", events.poll(2, SECONDS))
            assertEquals("update", events.poll(2, SECONDS))
            val pending = link.call("daemon.status")
            assertEquals("call", JsonParser.parseString(frames.readLine()).asJsonObject.text("method"))
            peer.close()
            val failure = runCatching { pending.get(2, SECONDS) }.exceptionOrNull()
            assertTrue(failure is ExecutionException && failure.cause is EOFException)
            assertEquals("Facade Framework 连接已断开", failure?.cause?.message)
            assertEquals("ended", events.poll(2, SECONDS))
            link.close()
            assertTrue(events.isEmpty())
        }
    }

    @Test(timeout = 10000)
    fun `JB-1 a list that the service refuses closes the connection with the reason`() {
        exchange { link, peer ->
            FrameworkPeer(link, "here").watchAgents({}, {})
            val request = JsonParser.parseString(Channels.newInputStream(peer).bufferedReader().readLine()).asJsonObject
            peer.send("id" to request["id"], "error" to obj("message" to "The store is damaged", "data" to obj("reason" to "internal")))
            assertEquals("The store is damaged", link.closed.get(2, SECONDS).message)
        }
    }

    @Test(timeout = 10000)
    fun `JB-30 the machine list follows every change`() {
        exchange { link, peer ->
            val frames = Channels.newInputStream(peer).bufferedReader()
            val lists = LinkedBlockingQueue<List<String>>()
            FrameworkPeer(link, "here").watchMachines { all -> lists.add(all.map { it.id + " " + it.state }) }
            val request = JsonParser.parseString(frames.readLine()).asJsonObject
            assertEquals("machines", request.child("params").text("topic"))
            fun machine(id: String, state: String) = obj("machine_id" to id, "state" to state)
            fun change(vararg data: Pair<String, Any?>) = peer.send("method" to "changed", "params" to obj("watch" to 7, "change" to obj(*data)))
            peer.send("id" to request["id"], "result" to obj("watch" to 7, "snapshot" to listOf(machine("here", "online"), machine("pc", "online"))))
            change("kind" to "updated", "machine" to machine("pc", "sleeping"))
            change("kind" to "removed", "machine_id" to "pc")
            assertEquals(listOf(listOf("here ONLINE", "pc ONLINE"), listOf("here ONLINE", "pc SLEEPING"), listOf("here ONLINE")),
                List(3) { lists.poll(2, SECONDS) })
        }
    }

    @Test(timeout = 10000)
    fun `JB-31 a stop is answered once the service takes it on, and a handover lets the service go`() {
        exchange { link, peer ->
            val frames = Channels.newInputStream(peer).bufferedReader()
            val stop = DaemonCalls(link, "here").dismiss(listOf(AgentRef("here", "a1")))
            val request = JsonParser.parseString(frames.readLine()).asJsonObject
            assertEquals("agent.stop", request.child("params").text("op"))
            peer.send("method" to "stop_accepted", "params" to obj("id" to request["id"], "result" to obj("items" to emptyList<String>())))
            stop.get(2, SECONDS)
            peer.send("method" to "closing", "params" to obj("build" to "next"))
            val answer = JsonParser.parseString(frames.readLine()).asJsonObject
            assertEquals("closing", answer.text("method"))
            assertFalse(answer.has("id"))
            assertNull(frames.readLine())
            assertTrue(link.closed.get(2, SECONDS) is EOFException)
        }
    }

    @Test(timeout = 10000)
    fun `JB-33 only the agents of this machine start in the IDE's environment`() {
        exchange { link, peer ->
            val frames = Channels.newInputStream(peer).bufferedReader()
            val calls = DaemonCalls(link, "here") { mapOf("PATH" to "/tools") }
            fun environment(ask: () -> Unit): String? {
                ask()
                return JsonParser.parseString(frames.readLine()).asJsonObject.child("params").child("args")["env"]?.toString()
            }
            for ((machine, expected) in listOf("here" to """{"PATH":"/tools"}""", "pc" to null)) {
                val folder = Folder(machine, "/project")
                assertEquals(expected, environment { calls.start(StartRequest(folder, "claude", "", "", "1")) })
                assertEquals(expected, environment { calls.resume(ResumeTarget.Agent(AgentRef(machine, "a1"))) })
                assertEquals(expected, environment { calls.resume(ResumeTarget.Session(machine, "claude", "s1", "/project")) })
                assertEquals(expected, environment { calls.clis(folder) })
            }
        }
    }

    private fun SocketChannel.send(vararg frame: Pair<String, Any?>) {
        val bytes = ByteBuffer.wrap((obj("jsonrpc" to "2.0", *frame).toString() + "\n").toByteArray())
        while (bytes.hasRemaining()) write(bytes)
    }

    @Test fun `JB-34 a failure names the target, the reason and the next step`() {
        val words = Words(Locale.ENGLISH)
        fun notice(error: Throwable) = error.failure(words).told(words, Failure.Action.STOP, "Nova")
        fun told(error: Throwable) = notice(error).logText
        assertEquals("Could not stop Nova", notice(IOException("Disk full.")).title)
        assertEquals("Disk full.", notice(IOException("Disk full.")).text)
        assertEquals("No error details were provided.", notice(IOException()).text)
        val long = "Path " + "a".repeat(400)
        assertTrue(long in told(IOException(long)))
        assertEquals("Facade Code could not stop Nova: Disk full. Fix the reported problem and try again.", told(IOException("Disk full.")))
        assertEquals("Facade Code could not stop Nova: no error details were provided. Fix the reported problem and try again.", told(IOException()))
        val command = JsonParser.parseString("""{"command":["facade","machine","add","me@my pc"]}""").asJsonObject
        assertEquals("Facade Code could not stop Nova: Sign in first. Run 'facade machine add \"me@my pc\"' in a terminal.",
            told(refusal("Sign in first.", "ssh_interaction_required", command)))
        assertEquals("Sign in first. Run 'facade machine add \"me@my pc\"' in a terminal.",
            notice(refusal("Sign in first.", "ssh_interaction_required", command)).text)
        val ended = notice(refusal("Gone", "ended"))
        assertEquals("Nova has ended", ended.title)
        assertEquals("Use Resume Agent to continue.", ended.text)
        assertEquals("Nova has ended. Use Resume Agent to continue.", ended.logText)
        assertEquals("expired", refusal("Gone", "not_found", obj("record_removal" to "expired")).failure(words).removal)
        assertTrue(IOException("Cut off").failure(words).lost)
        assertFalse(refusal("No").failure(words).lost)
    }

    private class Opened(override val machine: String = "local") : Peer {
        val service = FakeService()
        override val daemon = service.calls
        override val closed = CompletableFuture<Throwable>()
        private lateinit var snapshot: (AgentsSnapshot) -> Unit
        var released = false
        override fun watchAgents(snapshot: (AgentsSnapshot) -> Unit, change: (AgentsChange) -> Unit) { this.snapshot = snapshot }
        override fun watchMachines(report: (List<MachineRecord>) -> Unit) = Unit
        fun report() = snapshot(AgentsSnapshot(emptyList(), emptyList()))
        override fun close() { released = true }
    }

    /** Runs a connection by hand. What waits for the background, the event thread or a delay stays here. */
    private class Harness(var open: () -> Peer = { throw IOException("No service") }) : Connection.Events {
        val news = mutableListOf<String>()
        val answers = mutableListOf<String>()
        private val background = ArrayDeque<Runnable>()
        private val posted = ArrayDeque<() -> Unit>()
        private val timers = mutableListOf<Pair<Long, () -> Unit>>()
        val delays get() = timers.map { it.first }
        val connection = Connection({ open() }, { background.add(it) }, { seconds, job -> timers.add(seconds to job) },
            Post { posted.add(it) }, Words(Locale.ENGLISH), Log {}, this)

        override fun connected(machine: String) { news.add("connected $machine") }
        override fun snapshot(data: AgentsSnapshot) { news.add("snapshot") }
        override fun changed(change: AgentsChange) { news.add("changed") }
        override fun machines(all: List<MachineRecord>) { news.add("machines") }
        override fun lost(problem: String) { news.add("lost $problem") }

        fun ask(id: String, repeat: Boolean = false) = connection.ask({ it.inspect(AgentRef("local", id)) },
            { answers.add("$id ${it.code}: ${it.text}") }, repeat) { answers.add("$id done") }

        fun settle() {
            while (background.isNotEmpty() || posted.isNotEmpty()) {
                background.removeFirstOrNull()?.run()
                posted.removeFirstOrNull()?.invoke()
            }
        }

        fun start() {
            connection.start()
            settle()
        }

        /** Lets the last delay pass. */
        fun fire() {
            timers.last().second()
            settle()
        }

        fun close(peer: Opened) {
            peer.closed.complete(EOFException("Gone"))
            settle()
        }

        fun open(peer: Opened) {
            open = { peer }
            fire()
            peer.report()
            settle()
        }
    }

    @Test fun `JB-1 only a second failure in a row names the problem, until the service answers again`() {
        val run = Harness()
        run.start()
        repeat(6) { run.fire() }
        assertEquals(listOf("lost ") + List(6) { "lost No service" }, run.news)
        assertEquals(listOf(1L, 2, 4, 8, 16, 30, 30), run.delays)
        val peer = Opened()
        run.open(peer)
        run.close(peer)
        assertEquals(listOf("connected local", "snapshot", "lost "), run.news.takeLast(3))
        assertEquals(1L, run.delays.last())
        run.open = { throw IOException("Still away.") }
        run.fire()
        assertEquals("lost Still away", run.news.last())
    }

    @Test fun `JB-1 JB-14 a success from a replaced connection counts as a lost answer`() {
        val first = Opened()
        val second = Opened()
        val run = Harness { first }
        run.start()
        run.ask("late")
        run.ask("cut")
        run.close(first)
        run.open(second)
        val (late, cut) = first.service.requests
        late.reply.complete(agent("late"))
        cut.reply.completeExceptionally(IOException("Cut off"))
        first.report()
        run.settle()
        assertEquals(listOf("late : Facade Framework disconnected", "cut : Cut off"), run.answers)
        assertEquals("snapshot", run.news.last())
        run.ask("now")
        second.service.requests.single().reply.complete(agent("now"))
        run.settle()
        assertEquals("now done", run.answers.last())
    }

    @Test fun `JB-30 DAPI-40 a call whose outcome on another machine is unknown is repeated once if that is safe`() {
        val peer = Opened()
        val run = Harness()
        run.start()
        run.open(peer)
        fun answer(problem: String, execution: String) {
            peer.service.requests.last().reply.completeExceptionally(
                refusal(problem, "unavailable", obj("execution" to execution)))
            run.settle()
        }
        run.ask("risky")
        answer("gpu: Lost. The result is unknown.", "outcome_unknown")
        run.ask("safe", repeat = true)
        answer("gpu: Lost. The result is unknown.", "outcome_unknown")
        assertEquals(3, peer.service.requests.size)
        answer("gpu: Away. The request did not run.", "not_executed")
        assertEquals(listOf("risky", "safe").map { "$it unavailable: gpu: Lost. The result is unknown." }, run.answers)
        run.ask("safe", repeat = true)
        answer("gpu: Lost. The result is unknown.", "outcome_unknown")
        peer.service.requests.last().reply.complete(agent("safe"))
        run.settle()
        assertEquals("safe done", run.answers.last())
        assertEquals(5, peer.service.requests.size)
    }

    @Test fun `JB-30 a call made while disconnected runs once the agents are known, or fails after half a minute`() {
        val run = Harness()
        val peer = Opened()
        run.ask("early")
        assertEquals(listOf(30L), run.delays)
        run.start()
        run.open = { peer }
        run.fire()
        assertTrue(peer.service.requests.isEmpty())
        peer.report()
        run.settle()
        peer.service.requests.single().reply.complete(agent("early"))
        run.settle()
        run.close(peer)
        run.ask("never")
        run.fire()
        assertEquals(listOf("early done", "never not_sent: Facade Code did not respond within 30 seconds"), run.answers)
    }

    @Test fun `JB-30 a closed connection repeats only the calls that are safe to repeat`() {
        val first = Opened()
        val second = Opened()
        val run = Harness { first }
        run.start()
        run.ask("once")
        run.ask("safe", repeat = true)
        run.ask("refused", repeat = true)
        run.ask("handover")
        val (once, safe, refused, handover) = first.service.requests
        once.reply.completeExceptionally(EOFException("Gone"))
        safe.reply.completeExceptionally(EOFException("Gone"))
        refused.reply.completeExceptionally(refusal("No", "denied"))
        handover.reply.completeExceptionally(refusal("Try the next build", "upgrading"))
        run.close(first)
        assertEquals(listOf("once : Gone", "refused denied: No"), run.answers)
        run.open(second)
        assertEquals(listOf("safe", "handover").map { listOf(AgentRef("local", it)) }, second.service.requests.map { it.args })
        second.service.requests.forEach { it.reply.complete(agent("a1")) }
        run.settle()
        assertEquals(listOf("safe done", "handover done"), run.answers.drop(2))
    }

    @Test fun `JB-1 closing the window while the service starts also closes the connection that arrives later`() {
        val peer = Opened()
        val run = Harness { peer }
        run.connection.start()
        run.connection.close()
        run.settle()
        assertTrue(peer.released)
        assertEquals(emptyList<String>(), run.news)
        run.start()
        assertEquals(emptyList<String>(), run.news)
    }
}
