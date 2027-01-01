package facade.framework

import facade.shared.Log
import facade.shared.Notice
import facade.shared.Post
import facade.shared.Words
import java.util.concurrent.CompletableFuture
import java.util.concurrent.Executor

/** One open connection. It never comes back after it closes. The next one replaces it. */
internal interface Peer : AutoCloseable {
    val machine: String
    val daemon: Daemon
    val closed: CompletableFuture<Throwable>
    fun watchAgents(snapshot: (AgentsSnapshot) -> Unit, change: (AgentsChange) -> Unit)
    /** Reports every known machine, at once and after each change. */
    fun watchMachines(report: (List<MachineRecord>) -> Unit)
}

internal class FrameworkPeer(private val framework: Framework, override val machine: String,
                             environment: () -> Map<String, String> = { emptyMap() }) : Peer {
    override val daemon = DaemonCalls(framework, machine, environment)
    override val closed get() = framework.closed
    override fun watchAgents(snapshot: (AgentsSnapshot) -> Unit, change: (AgentsChange) -> Unit) =
        framework.watch("agents", obj(), Framework.Watch({ _, data -> snapshot(Decode.snapshot(data.child("snapshot"))) },
            { data -> Decode.change(data)?.let(change) }, framework::disconnect))
    override fun watchMachines(report: (List<MachineRecord>) -> Unit) {
        // Only the reader thread touches this map.
        val machines = linkedMapOf<String, MachineRecord>()
        framework.watch("machines", obj(), Framework.Watch({ _, data ->
            data.rows("snapshot").map(Decode::machine).associateByTo(machines) { it.id }
            report(machines.values.toList())
        }, { change ->
            if (change.text("kind") == "removed") machines.remove(change.text("machine_id"))
            else Decode.machine(change.child("machine")).let { machines[it.id] = it }
            report(machines.values.toList())
        }, framework::disconnect))
    }
    override fun close() = framework.close()
}

/**
 * Why a call failed. A blank [code] means that no answer came, so the service may have done it or not.
 * [unknown] says the same of another machine, whose connection ended before its answer (DAPI-40).
 */
internal data class Failure(val text: String, val code: String = "", val next: String = "", val removal: String = "",
                            val unknown: Boolean = false) {
    val lost get() = code.isEmpty()

    // JB-34. Keep the heading and the full diagnostic together so they always name the same action.
    enum class Action(val heading: String, val sentence: String) {
        START("Could not start {0}", "Facade Code could not start {0}: {1}."),
        OPEN("Could not open {0}", "Facade Code could not open {0}: {1}."),
        RENAME("Could not rename {0}", "Facade Code could not rename {0}: {1}."),
        STOP("Could not stop {0}", "Facade Code could not stop {0}: {1}."),
        PIN("Could not pin {0}", "Facade Code could not pin {0}: {1}."),
        UNPIN("Could not unpin {0}", "Facade Code could not unpin {0}: {1}."),
        RESUME("Could not resume {0}", "Facade Code could not resume {0}: {1}."),
        RESTORE("Could not resume pinned agent {0}", "Facade Code could not resume pinned agent {0}: {1}."),
        REMOVE("Could not remove the connection to {0}", "Facade Code could not remove the connection to {0}: {1}.")
    }

    fun told(
        words: Words, action: Action, target: String,
        advice: String = "Fix the reported problem and try again.",
        actions: List<Notice.Action> = emptyList()
    ): Notice {
        if (code == "ended") return Notice(words.t("{0} has ended", target), words.t("Use Resume Agent to continue."),
            words.t("{0} has ended. Use Resume Agent to continue.", target), actions = actions)
        val log = words.t("{0} {1}", words.t(action.sentence, target, clause), next.ifEmpty { words.t(advice) })
        return Notice(words.t(action.heading, target), words.reason(text, next), log, actions = actions)
    }

    /** The reason without its full stop, to stand inside a sentence. */
    val clause get() = text.trimEnd().trimEnd('.', '。')
}

internal fun Throwable.failure(words: Words): Failure {
    val cause = generateSequence(this) { it.cause }.last()
    val text = cause.message?.ifBlank { null } ?: words.t("no error details were provided")
    if (cause !is Refusal) return Failure(text)
    val command = cause.command.joinToString(" ") { if (it.any { c -> c.isWhitespace() || c in "'\"" }) gson.toJson(it) else it }
    return Failure(text, cause.reason.ifEmpty { "internal" },
        if (command.isEmpty()) "" else words.t("Run '{0}' in a terminal.", command), cause.removal, cause.unknown)
}

/** Lends the service for one call at a time, so that nothing above keeps a connection that can close. */
internal interface Link<out C> {
    /** The open connection's calls. Null while reconnecting. */
    val current: C?

    /**
     * Asks on the open connection, or on the next one if it opens soon, and answers on the event thread.
     * [repeat] says that doing it twice is the same as doing it once. Such a call is asked again if its
     * connection closes first. Any other call then fails as lost.
     */
    fun <T> ask(request: (C) -> CompletableFuture<T>, failed: (Failure) -> Unit, repeat: Boolean = false, done: (T) -> Unit)
}

// JB-1, JB-30. Connects, watches the agents and reconnects with a growing delay. Everything except the
// blocking open runs on the event thread, so a replaced connection cannot interleave with its successor.
internal class Connection(
    private val open: () -> Peer,
    private val background: Executor,
    private val after: (seconds: Long, job: () -> Unit) -> Unit,
    private val post: Post,
    private val words: Words,
    private val log: Log,
    private val events: Events
) : Link<Daemon>, AutoCloseable {
    interface Events {
        fun connected(machine: String)
        fun snapshot(data: AgentsSnapshot)
        fun changed(change: AgentsChange)
        fun machines(all: List<MachineRecord>)
        /** [problem] says why the service cannot be reached. It is empty while a reconnection is likely to succeed. */
        fun lost(problem: String)
    }

    private class Waiting(val run: () -> Unit)

    private var peer: Peer? = null
    private var opening: CompletableFuture<Peer>? = null
    private var closed = false
    private var delay = 1L
    private val waiting = mutableListOf<Waiting>()

    override val current: Daemon? get() = peer?.daemon

    fun start() {
        if (closed) return
        opening = CompletableFuture.supplyAsync(open, background).apply {
            whenComplete { next, failure ->
                post.run { if (!closed) if (failure == null) connected(next) else lost(failure) }
            }
        }
    }

    private fun connected(next: Peer) {
        peer = next
        fun whileOpen(job: () -> Unit) = post.run { if (peer === next) job() }
        events.connected(next.machine)
        next.closed.thenAccept { whileOpen { lost(it) } }
        next.watchMachines { all -> whileOpen { events.machines(all) } }
        next.watchAgents({ data ->
            whileOpen {
                delay = 1
                events.snapshot(data)
                // What waited for the connection sees the agents as they are now.
                waiting.toList().also { waiting.clear() }.forEach { it.run() }
            }
        }, { change -> whileOpen { events.changed(change) } })
    }

    // A restarted service is back within a second. Only a second failure in a row is worth a notice.
    private fun lost(failure: Throwable) {
        val reason = failure.failure(words).clause
        log.write("Facade Framework is not connected: $reason. Trying again in $delay s.")
        peer = null
        events.lost(if (delay > 1) reason else "")
        after(delay) { post.run(::start) }
        delay = (delay * 2).coerceAtMost(30)
    }

    override fun <T> ask(request: (Daemon) -> CompletableFuture<T>, failed: (Failure) -> Unit, repeat: Boolean, done: (T) -> Unit) {
        if (closed) return
        val asked = peer ?: return wait(failed) { ask(request, failed, repeat, done) }
        request(asked.daemon).whenComplete { data, error ->
            post.run {
                val failure = error?.failure(words)
                // CALL-11. A service that hands over to a newer build has not begun the call.
                val again = if (failure == null) repeat && peer !== asked else failure.code == "upgrading" || failure.lost && repeat
                when {
                    again && peer != null && peer !== asked -> ask(request, failed, repeat, done)
                    again -> wait(failed) { ask(request, failed, repeat, done) }
                    // Ask the other machine once more. If that fails too, its first answer is still all that is known.
                    failure != null && failure.unknown && repeat -> ask(request, { failed(failure) }, repeat = false, done)
                    failure != null -> failed(failure)
                    peer === asked -> done(data)
                    // This answer is older than the agents that are shown now. Treat it like one that was lost.
                    else -> failed(Failure(words.t("Facade Framework disconnected")))
                }
            }
        }
    }

    private fun wait(failed: (Failure) -> Unit, job: () -> Unit) {
        if (closed) return
        val entry = Waiting(job)
        waiting.add(entry)
        after(WAIT) {
            post.run {
                // This attempt was never sent. An earlier one that lost its connection may have taken effect.
                if (waiting.remove(entry)) failed(Failure(
                    words.t("Facade Code did not respond within {0} seconds", WAIT.toString()), "not_sent"))
            }
        }
    }

    /** Also closes a connection that is still opening. */
    override fun close() {
        closed = true
        peer = null
        waiting.clear()
        opening?.thenAccept { it.close() }
    }

    private companion object {
        /** How many seconds a call waits for the connection to come back. */
        const val WAIT = 30L
    }
}
