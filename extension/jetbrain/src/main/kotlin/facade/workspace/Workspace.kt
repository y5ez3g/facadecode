package facade.workspace

import facade.framework.AgentCalls
import facade.framework.AgentProcess
import facade.framework.AgentRecord
import facade.framework.AgentRef
import facade.framework.AgentRun
import facade.framework.Failure
import facade.framework.Folder
import facade.framework.Link
import facade.framework.ResumeTarget
import facade.framework.StartRequest
import facade.framework.failure
import facade.shared.Notice
import facade.shared.Notices
import facade.shared.Words
import java.util.UUID
import java.util.concurrent.CompletableFuture

/** Shows agents' terminals. */
internal interface AgentTerminals {
    /**
     * Notes what the person has in front of them. The returned function shows the agent they asked for
     * there, or behind the current file if they have moved on by the time the service answers.
     */
    fun claim(): (AgentRecord) -> Unit

    /** Opens the terminal behind the current file. */
    fun reopen(agent: AgentRecord)
}

/** The window that a workspace belongs to. */
internal interface WorkspaceWindow {
    /** Rows, native Pins and tab titles follow the roster. This can never open a tab. */
    fun changed()
    /** A start can create a worktree. */
    fun launched()
    /** Whether a folder belongs to the project, as the Auto filter sees it. */
    fun inProject(folder: Folder): Boolean
    /** Opens read-only text in an editor tab. */
    fun showText(title: String, text: String)
    fun editSettings()
}

/** JB-31. Which agents stop as the project closes. The saved names are those of VS Code's setting. */
internal enum class StopOnClose(val saved: String) {
    DESCENDANTS("workspaceanddescendants"), MEMBERS("workspace"), AUTO("auto"), NONE("none")
}

// JB-2. Everything that changes an agent or a Pin. A view names what the person chose, and this class
// checks it against the running agents before it asks the service.
internal class Workspace(
    private val link: Link<AgentCalls>,
    private val roster: Roster,
    private val store: WorkspaceStore,
    private val words: Words,
    private val notices: Notices,
    private val terminals: AgentTerminals,
    private val window: WorkspaceWindow
) {
    // JB-11. Panel and editor Pins use the same save. Only a successful write updates the views.
    fun pin(run: AgentRun, pinned: Boolean) {
        val agent = roster.find(run) ?: return
        if (savePin(agent, pinned)) window.changed()
    }

    private fun savePin(agent: AgentRecord, pinned: Boolean): Boolean = try {
        store.pin(agent, pinned)
        true
    } catch (failure: Exception) {
        val action = if (pinned) Failure.Action.PIN else Failure.Action.UNPIN
        notices.show(failure.failure(words).told(words, action, agent.display))
        false
    }

    /** A blank name lets the service choose one. */
    fun rename(run: AgentRun, name: String) {
        val agent = roster.find(run) ?: return
        if (name != agent.display) link.ask({ it.rename(agent.ref, name) }, {
            notices.show(it.told(words, Failure.Action.RENAME, agent.display))
        }, repeat = true) {}
    }

    fun stop(run: AgentRun) = stop(listOfNotNull(roster.find(run)))

    // JB-64. Recheck both the run and its Pin before sending the explicit targets.
    fun stopShown(opened: List<AgentRun>, shown: List<AgentRun>, pinned: Boolean = false) {
        val current = shown.toSet()
        val pins = store.pins.toSet()
        stop(opened.filter { it in current && (it.key in pins) == pinned }.mapNotNull(roster::find))
    }

    // One explicit batch, with no fallback to a path. Only a confirmed stop clears a Pin.
    private fun stop(agents: List<AgentRecord>) {
        if (agents.isEmpty()) return
        fun tell(those: List<AgentRecord>, failure: Failure) {
            val names = those.joinToString { it.display }
            if (!failure.lost) return notices.show(failure.told(words, Failure.Action.STOP, names))
            val check = words.t("Check whether the agent is still running before trying again.")
            notices.show(Notice(words.t("Could not confirm whether {0} stopped", names),
                if (failure.text.isBlank()) check else words.reason(failure.text, check),
                words.t("Facade Code could not confirm whether {0} stopped. Check whether the agent is still running before trying again.", names)))
        }
        // JB-30. A request can wait for the connection, and another client can have resumed an agent by then. Its
        // new run is not the one that the person chose. A run that is gone is as stopped as they want it.
        var sent = agents
        link.ask({ calls ->
            sent = agents.filter { roster.find(it.run) != null }
            if (sent.isEmpty()) CompletableFuture.completedFuture(emptyList()) else calls.stop(sent.map(AgentRecord::ref))
        }, { tell(sent, it) }) { outcomes ->
            val results = outcomes.associateBy { it.ref }
            val (stopped, others) = agents.partition { it !in sent || results[it.ref]?.stopped == true }
            // DAPI-13. The watch can drop the run before its reply. A replacement keeps its own Pin.
            for (agent in stopped) {
                val current = roster.find(agent.key)
                if (current == null || current.run == agent.run) savePin(agent, false)
            }
            for ((problem, those) in others.groupBy { results[it.ref]?.problem.orEmpty() })
                tell(those, Failure(problem, if (problem.isEmpty()) "" else "failed"))
            window.changed()
        }
    }

    /** The starts and resumes that the service has not answered yet, and whether each brings a Pin back. */
    private val launching = mutableMapOf<CompletableFuture<AgentRecord>, Boolean>()
    private var closing = false

    private fun launch(request: (AgentCalls) -> CompletableFuture<AgentRecord>, failed: (Failure) -> Unit,
                       pinned: Boolean, repeat: Boolean, done: (AgentRecord) -> Unit) {
        if (closing) return
        var answer: CompletableFuture<AgentRecord>? = null
        link.ask({ calls ->
            launching.remove(answer)
            request(calls).also {
                answer = it
                launching[it] = pinned
            }
        }, {
            launching.remove(answer)
            failed(it)
        }, repeat) {
            launching.remove(answer)
            done(it)
        }
    }

    /**
     * JB-31, WIN-21. Answers once the service has taken on the stops. Apply the close setting to each pending
     * start or resume as soon as the service returns the agent. Pins stay for the next opening.
     */
    fun close(choice: StopOnClose): CompletableFuture<Unit> {
        closing = true
        val keys = when (choice) {
            StopOnClose.DESCENDANTS -> roster.withDescendants(store.members)
            StopOnClose.MEMBERS -> store.members.toSet()
            StopOnClose.AUTO -> roster.all.filter { it.key in store.pins || window.inProject(it.folder) }.map { it.key }.toSet()
            StopOnClose.NONE -> emptySet()
        }
        val targets = roster.all.filter { it.key in keys }.map { it.ref }
        val coming = if (choice == StopOnClose.NONE) emptyMap() else launching.toMap()
        if (targets.isEmpty() && coming.isEmpty()) return CompletableFuture.completedFuture(Unit)
        val calls = link.current ?: return CompletableFuture.failedFuture(IllegalStateException("not connected"))
        val stops = coming.map { (answer, pinned) ->
            answer.handle { agent, _ -> agent?.takeIf { choice != StopOnClose.AUTO || pinned || window.inProject(it.folder) } }
                .thenCompose { if (it == null) CompletableFuture.completedFuture(Unit) else calls.dismiss(listOf(it.ref)) }
        } + if (targets.isEmpty()) emptyList() else listOf(calls.dismiss(targets))
        return CompletableFuture.allOf(*stops.toTypedArray()).thenApply { }
    }

    /** DAPI-28. The request's ID makes it safe to repeat when a connection closes before the answer. */
    fun start(request: StartRequest, cli: String) {
        val show = terminals.claim()
        launch({ it.start(request) }, { refused(Failure.Action.START, cli, request.folder.machine, it) },
            pinned = false, repeat = true) { launched(it, show) }
    }

    fun resume(target: ResumeTarget, name: String) {
        val show = terminals.claim()
        resume(target, { refused(Failure.Action.RESUME, name, target.machine, it) }, pinned = false) {
            launched(it, show)
        }
    }

    // AGENT-5, AGENT-7. Only this machine's settings file can be opened here.
    private fun refused(action: Failure.Action, name: String, machine: String, failure: Failure) {
        if (failure.code != "configuration_invalid" || machine != roster.local)
            return notices.show(failure.told(words, action, name))
        notices.show(failure.told(words, action, name, "Select Edit in facade.json to correct the configuration.",
            actions = listOf(Notice.Action(words.t("Edit in facade.json"), window::editSettings))))
    }

    private fun launched(agent: AgentRecord, show: (AgentRecord) -> Unit) {
        store.join(agent.key)
        roster.update(agent)
        window.launched()
        window.changed()
        show(agent)
    }

    // AGENT-25. If the answer is lost, the agent may be running already. The next snapshot tells, and only
    // if it does not is the resume sent once more. An agent that somebody else has resumed is unavailable here,
    // and the refusal can arrive before its machine's list does.
    private fun resume(target: ResumeTarget, failed: (Failure) -> Unit, pinned: Boolean, first: Failure? = null,
                       done: (AgentRecord) -> Unit) {
        fun settle(failure: Failure) {
            val unavailable = failure.code == "unavailable"
            val agent = if (first != null || failure.lost || unavailable) running(target) else null
            // That the second attempt did not run says nothing about the first one.
            val told = first?.takeIf { unavailable } ?: failure
            when {
                agent != null -> done(agent)
                first == null && (failure.lost || failure.unknown) -> resume(target, failed, pinned, failure, done)
                unavailable && target is ResumeTarget.Agent -> link.ask({ it.inspect(target.ref) }, { failed(told) },
                    repeat = true) { if (it.process == AgentProcess.RUNNING) done(it) else failed(told) }
                else -> failed(told)
            }
        }
        launch({ it.resume(target) }, { failure ->
            if (failure.lost) link.ask({ CompletableFuture.completedFuture(Unit) }, failed, repeat = true) { settle(failure) }
            else settle(failure)
        }, pinned, repeat = false, done)
    }

    private fun running(target: ResumeTarget) = when (target) {
        is ResumeTarget.Agent -> roster.find(target.ref.key)
        is ResumeTarget.Session -> roster.all.find {
            it.ref.machine == target.machine && it.cli == target.cli && it.session == target.session
        }
    }

    // JB-4, JB-32. Every saved Pin comes back once per opening. The Pins of one machine follow each other,
    // so that their tabs open in the Pins' order. A machine that answers slowly delays only its own.
    fun restorePins() = store.pins.groupBy { it.substringBefore('/') }.values.forEach { restoreNext(it.iterator()) }

    private fun restoreNext(keys: Iterator<String>) {
        if (!keys.hasNext()) return
        val key = keys.next()
        restore(key) { agent ->
            if (agent != null) returned(key, agent)
            restoreNext(keys)
        }
    }

    private fun returned(key: String, agent: AgentRecord) {
        val pinned = key in store.pins
        if (pinned) store.repin(key, agent)
        roster.update(agent)
        window.changed()
        if (pinned) terminals.reopen(agent)
    }

    // AGENT-24. The service knows best: a running agent is taken as it is.
    private fun restore(key: String, settle: (AgentRecord?) -> Unit) {
        val ref = AgentRef.parse(key)
        if (ref == null || key !in store.pins) return settle(null)
        roster.find(key)?.let { return settle(it) }
        link.ask({ it.inspect(ref) }, { failure ->
            when {
                // AGENT-30. Somebody removed the record on purpose.
                failure.removal == "removed" -> {
                    store.forget(key, unpin = true)
                    settle(null)
                }
                failure.code == "not_found" -> revive(key, ref, null, settle)
                else -> {
                    notRestored(key, failure)
                    settle(null)
                }
            }
        }, repeat = true) {
            // When a project reopens, an agent may still be stopping. Framework waits for the stop to finish before
            // resuming the agent (LIFE-24).
            if (it.process == AgentProcess.RUNNING && !roster.stopping(it)) settle(it) else revive(key, ref, it, settle)
        }
    }

    // AGENT-24. An ended agent resumes by its record, and without one by its saved session. An agent that
    // had no session yet starts again, with the same CLI, folder and name. Only a trusted project gets here.
    private fun revive(key: String, ref: AgentRef, record: AgentRecord?, settle: (AgentRecord?) -> Unit) {
        val pin = store.pinned(key) ?: record?.let { PinnedAgent(it.cli, it.session, it.folder.path, it.name) }
        if (key !in store.pins || pin == null) {
            store.unpin(key)
            return settle(null)
        }
        val failed = { failure: Failure ->
            if (failure.code == "session_not_found") {
                store.forget(key, unpin = true)
                val name = pinName(key, pin)
                notices.show(Notice(words.t("{0} was unpinned", name),
                    words.t("The saved session is no longer available. Start a new agent."),
                    words.t("Facade Code unpinned {0} because its saved session is no longer available. Start a new agent.", name),
                    Notice.Level.INFORMATION))
            } else notRestored(key, failure)
            settle(null)
        }
        val target = when {
            record?.session.orEmpty().isNotEmpty() -> ResumeTarget.Agent(ref)
            pin.session.isNotEmpty() -> ResumeTarget.Session(ref.machine, pin.cli, pin.session, pin.path)
            else -> {
                val request = StartRequest(Folder(ref.machine, pin.path), pin.cli, pin.name, "", UUID.randomUUID().toString())
                return launch({ it.start(request) }, failed, pinned = true, repeat = true, done = settle)
            }
        }
        running(target)?.let { return settle(it) }
        resume(target, failed, pinned = true, done = settle)
    }

    private fun pinName(key: String, pin: PinnedAgent?) =
        pin?.run { name.ifBlank { cli } }.orEmpty().ifBlank { key.substringAfter('/') }

    // AGENT-28. The Pin has no row while its agent is away, so the notice is where it can be removed.
    private fun notRestored(key: String, failure: Failure) = notices.show(failure.told(
        words, Failure.Action.RESTORE, pinName(key, store.pinned(key)),
        "Fix the reported problem or select Unpin to stop this agent from resuming automatically.",
        actions = listOf(Notice.Action(words.t("Unpin")) {
            store.unpin(key)
            window.changed()
        })))

    /** JB-35, AGENT-15. Tells of a crash in this project. Call it while the roster still has the run. */
    fun ended(agent: AgentRecord) {
        val crash = agent.crash ?: return
        if (roster.find(agent.run) == null || agent.key !in store.members && !window.inProject(agent.folder)) return
        val name = agent.display
        val (reason, clause) = when {
            crash.code.isNotEmpty() -> words.t("Exit code {0}", crash.code) to words.t("exit code {0}", crash.code)
            crash.signal.isNotEmpty() -> words.t("Stopped by signal {0}", crash.signal) to words.t("stopped by signal {0}", crash.signal)
            else -> "" to ""
        }
        val sentence = if (clause.isEmpty()) words.t("{0} ended unexpectedly.", name)
            else words.t("{0} ended unexpectedly: {1}.", name, clause)
        val advice = if (agent.session.isEmpty()) words.t("Select View Output for details.")
            else words.t("Select Resume to continue, or View Output for details.")
        val actions = buildList {
            if (agent.session.isNotEmpty())
                add(Notice.Action(words.t("Resume")) { resume(ResumeTarget.Agent(agent.ref), name) })
            add(Notice.Action(words.t("View Output")) { showOutput(agent) })
        }
        notices.show(Notice(words.t("{0} ended unexpectedly", name), reason, words.t("{0} {1}", sentence, advice),
            actions = actions))
    }

    private fun showOutput(agent: AgentRecord) {
        val title = words.t("{0} · Output", agent.display)
        link.ask({ it.screen(agent.ref) }, { notices.show(it.told(words, Failure.Action.OPEN, title)) },
            repeat = true) { window.showText(title, it) }
    }
}
