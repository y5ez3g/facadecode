package facade.framework

import java.util.Base64
import java.util.concurrent.CompletableFuture

// JB-1, JB-2. What the islands above can ask the service. Each one takes only the slice it needs.

internal interface LocationCalls {
    /** The checkouts of [folders] on [machine]. A linked worktree also reports its main checkout. */
    fun locations(machine: String, folders: List<String>): CompletableFuture<List<LocationRecord>>
}

internal sealed interface ResumeQuery {
    /** The agents a machine recorded, in any folder. */
    data class Agents(val machine: String) : ResumeQuery
    /** The sessions that the CLIs of this machine saved for a folder. */
    data class Sessions(val folder: String?) : ResumeQuery
    /** Both, for one exact folder. */
    data class Here(val folder: Folder) : ResumeQuery
}

internal interface AgentCalls : LocationCalls {
    fun inspect(ref: AgentRef): CompletableFuture<AgentRecord>
    fun start(request: StartRequest): CompletableFuture<AgentRecord>
    fun resume(target: ResumeTarget): CompletableFuture<AgentRecord>
    fun resumable(query: ResumeQuery): CompletableFuture<List<ResumeCandidate>>
    fun stop(refs: List<AgentRef>): CompletableFuture<List<StopOutcome>>
    /** Answers once the service has taken on the stops, without waiting for them. */
    fun dismiss(refs: List<AgentRef>): CompletableFuture<Unit>
    /** The last lines of an agent's screen, also after it ended. */
    fun screen(ref: AgentRef): CompletableFuture<String>
    fun rename(ref: AgentRef, name: String): CompletableFuture<Unit>
}

internal interface MachineCalls {
    fun renameMachine(machine: String, name: String): CompletableFuture<Unit>
    /** [both] also asks to remove the connection from that machine to this one and its SSH access here. */
    fun removeMachine(machine: String, both: Boolean): CompletableFuture<Removal>
}

internal interface LaunchCalls : LocationCalls, MachineCalls {
    fun clis(folder: Folder): CompletableFuture<CliAnswer>
    /** The path of facade.json, which can be missing until the service first reads its settings. */
    fun settingsFile(): CompletableFuture<String>
    fun writeSettings(): CompletableFuture<Unit>
}

internal interface TerminalCalls {
    /** Whether the connection still works. A viewer that ended before it did lost only its agent. */
    val active: Boolean
    fun attach(ref: AgentRef, viewer: String, size: Size, view: TerminalView)
    fun detach(watch: Long)
    fun type(ref: AgentRef, bytes: ByteArray)
    fun resize(watch: Long, size: Size, colors: TerminalColors?)
}

/**
 * Receives one attached terminal, on the connection's thread. All views of an agent share the smallest width
 * and the smallest height among them, so each complete screen comes with the size it was drawn for (TERM-20).
 */
internal interface TerminalView {
    fun attached(watch: Long, size: Size, screen: ByteArray)
    fun redrawn(size: Size, screen: ByteArray)
    fun output(bytes: ByteArray)
    fun ended()
    /** The view is over, but not necessarily the agent. */
    fun failed()
}

internal interface Daemon : AgentCalls, LaunchCalls, TerminalCalls

/** Translates the calls to JSON for the service on [local]. Only that machine gets the IDE's [environment]. */
internal class DaemonCalls(private val framework: Framework, private val local: String,
                           private val environment: () -> Map<String, String> = { emptyMap() }) : Daemon {
    private fun environment(machine: String) = if (machine == local) environment().ifEmpty { null } else null

    override fun locations(machine: String, folders: List<String>): CompletableFuture<List<LocationRecord>> =
        framework.call("location.list", obj("scope" to Encode.scope(machine, local), "folders" to folders))
            .thenApply { data -> data.rows("locations").map { Decode.location(machine, it) } }

    private fun agent(op: String, vararg args: Pair<String, Any?>) =
        framework.call(op, obj(*args)).thenApply { Decode.agent(it.child("agent")) }

    override fun inspect(ref: AgentRef) = agent("agent.inspect", "target" to Encode.ref(ref))
    override fun resume(target: ResumeTarget) = agent("agent.resume", "target" to Encode.target(target),
        "size" to Encode.size(Size()), "env" to environment(target.machine))
    override fun start(request: StartRequest): CompletableFuture<AgentRecord> =
        framework.call("agent.start", Encode.start(request, local, environment(request.folder.machine)))
            .thenApply { Decode.agent(it.child("agent")) }

    override fun resumable(query: ResumeQuery): CompletableFuture<List<ResumeCandidate>> {
        val args = when (query) {
            is ResumeQuery.Agents -> obj("scope" to obj("kind" to "machine", "machine" to query.machine))
            is ResumeQuery.Sessions -> obj("scope" to obj("kind" to "local"), "folder" to query.folder, "folder_scope" to "cwd")
            is ResumeQuery.Here -> obj("scope" to Encode.scope(query.folder.machine, local),
                "folder" to query.folder.path, "folder_scope" to "cwd")
        }
        return framework.call("agent.resume_list", args).thenApply { it.rows("items").mapNotNull(Decode::candidate) }
    }

    override fun stop(refs: List<AgentRef>): CompletableFuture<List<StopOutcome>> =
        framework.call("agent.stop", Encode.stop(refs)).thenApply { it.rows("items").mapNotNull(Decode::stopped) }
    override fun dismiss(refs: List<AgentRef>) = framework.admit("agent.stop", Encode.stop(refs))
    override fun screen(ref: AgentRef): CompletableFuture<String> =
        framework.call("agent.screen", obj("target" to Encode.ref(ref))).thenApply { it.text("text") }

    private fun send(op: String, vararg args: Pair<String, Any?>): CompletableFuture<Unit> =
        framework.call(op, obj(*args)).thenApply { }

    override fun rename(ref: AgentRef, name: String) = send("agent.rename", "target" to Encode.ref(ref), "name" to name)

    override fun clis(folder: Folder): CompletableFuture<CliAnswer> =
        framework.call("cli.list", obj("scope" to Encode.scope(folder.machine, local), "folder" to folder.path,
            "env" to environment(folder.machine)))
            .thenApply { CliAnswer(it.rows("clis").map(Decode::cli), it.text("settings_problem").trim()) }
    override fun settingsFile(): CompletableFuture<String> =
        framework.call("daemon.status").thenApply { it.text("settings_file") }
    override fun writeSettings() = send("cli.list")

    override fun renameMachine(machine: String, name: String) = send("machine.rename", "machine" to machine, "name" to name)
    override fun removeMachine(machine: String, both: Boolean): CompletableFuture<Removal> =
        framework.call("machine.remove", obj("machine" to machine, "expected_machine_id" to machine,
            "scope" to if (both) "bidirectional" else "plain")).thenApply(Decode::removal)

    override val active get() = framework.active
    override fun attach(ref: AgentRef, viewer: String, size: Size, view: TerminalView) {
        val args = obj("target" to Encode.ref(ref), "viewer" to viewer, "keep_scrollback" to true, "size" to Encode.size(size))
        fun bytes(data: String) = Base64.getDecoder().decode(data)
        framework.watch("attach", args, Framework.Watch(
            { watch, data -> data.child("snapshot").let { view.attached(watch, Decode.size(it.child("size")), bytes(it.text("redraw"))) } },
            { change ->
                when (change.text("kind")) {
                    "output" -> view.output(bytes(change.text("data")))
                    "redraw" -> view.redrawn(Decode.size(change.child("size")), bytes(change.text("data")))
                    "removed", "exit" -> view.ended()
                }
            },
            { view.failed() }))
    }
    override fun detach(watch: Long) = framework.unwatch(watch)
    override fun type(ref: AgentRef, bytes: ByteArray) {
        val input = obj("kind" to "raw", "raw" to Base64.getEncoder().encodeToString(bytes))
        framework.notify("agent.type", obj("target" to Encode.ref(ref), "input" to input))
    }
    override fun resize(watch: Long, size: Size, colors: TerminalColors?) {
        framework.notify("attach.resize", obj("watch" to watch, "size" to Encode.size(size), "colors" to colors?.let(Encode::colors)))
    }
}
