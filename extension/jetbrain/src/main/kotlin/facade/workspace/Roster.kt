package facade.workspace

import facade.framework.AgentProcess
import facade.framework.AgentRecord
import facade.framework.AgentRun
import facade.framework.AgentState
import facade.framework.AgentsChange
import facade.framework.AgentsSnapshot
import facade.framework.MachineAgents

/** The running managed agents, for views. */
internal interface AgentsView {
    val online: Boolean
    /** Why the service cannot be reached. Empty while connected or connecting. */
    val problem: String
    /** Pins first, then the saved order. */
    val all: List<AgentRecord>
    val pins: List<String>
    fun find(key: String): AgentRecord?
    /** The agent, only while this same run continues. */
    fun find(run: AgentRun): AgentRecord?
    fun offline(agent: AgentRecord): Boolean
    /** JB-8. The last input from a person or another agent in this run. */
    fun task(agent: AgentRecord): String
    /** The agent finished a turn that the person has not opened yet. */
    fun unread(agent: AgentRecord): Boolean
}

// JB-1, JB-4. What the watch reported last. All changes happen on the event thread.
internal class Roster(private val store: WorkspaceStore) : AgentsView {
    private data class Task(val started: String, val text: String)

    private val agents = linkedMapOf<String, AgentRecord>()
    private val unreachable = mutableSetOf<String>()
    /** The machines whose running agents are all known here. */
    private val listed = mutableSetOf<String>()
    private val done = mutableSetOf<String>()
    private val tasks = mutableMapOf<String, Task>()
    /** Which agent started which, also after either has ended. */
    private val creators = mutableMapOf<String, String>()
    var local = ""
        private set
    var selected: String? = null
        private set
    override var online = false
        private set
    override var problem = ""
        private set

    override val all get() = (store.pins + store.order).distinct().mapNotNull(agents::get)
    override val pins get() = store.pins
    override fun find(key: String) = agents[key]
    override fun find(run: AgentRun) = agents[run.key]?.takeIf { it.started == run.started }
    override fun offline(agent: AgentRecord) = !online || agent.ref.machine in unreachable || agent.unreachable
    override fun task(agent: AgentRecord) = tasks[agent.key]?.text.orEmpty()
    override fun unread(agent: AgentRecord) = agent.key in done

    fun connected(machine: String) {
        local = machine
    }

    fun disconnected(problem: String) {
        online = false
        this.problem = problem
    }

    /** DAPI-13. The watch shows an agent as ended once its stop is accepted, although the agent itself still runs. */
    fun stopping(agent: AgentRecord) = agent.ref.machine in listed && agent.key !in agents

    /** JB-31. These agents and every agent that they started, directly or through others. */
    fun withDescendants(keys: Collection<String>): Set<String> {
        val family = keys.toMutableSet()
        while (creators.count { (child, parent) -> parent in family && family.add(child) } > 0) Unit
        return family
    }

    // The service knows its own machine's agents at once. Other machines report theirs when they sync.
    fun snapshot(data: AgentsSnapshot) {
        unreachable.addAll(agents.values.map { it.ref.machine })
        unreachable.remove(local)
        listed.clear()
        listed.add(local)
        data.agents.forEach { unreachable.remove(it.ref.machine) }
        replace(local, data.agents)
        data.machines.forEach(::sync)
        online = true
        problem = ""
    }

    private fun sync(machine: MachineAgents) {
        if (!machine.synced) {
            unreachable.add(machine.machine)
            listed.remove(machine.machine)
            return
        }
        unreachable.remove(machine.machine)
        listed.add(machine.machine)
        machine.agents?.let { replace(machine.machine, it) }
    }

    /** Takes the complete list of a machine. What is known about the runs that it still holds stays. */
    private fun replace(machine: String, records: List<AgentRecord>) {
        val keys = records.mapTo(hashSetOf()) { it.key }
        agents.values.filter { it.ref.machine == machine && it.key !in keys }.forEach { drop(it.key) }
        put(records)
        store.retain(machine, keys)
    }

    fun change(change: AgentsChange) {
        when (change) {
            is AgentsChange.Machine -> sync(change.machine)
            is AgentsChange.Updated -> update(change.agent)
            is AgentsChange.Removed -> {
                drop(change.ref.key)
                store.forget(change.ref.key, unpin = change.forgotten)
            }
        }
    }

    fun update(agent: AgentRecord) = put(listOf(agent))

    private fun put(records: List<AgentRecord>) {
        for (agent in records) {
            val key = agent.key
            agent.creator?.let { creators[key] = it.key }
            if (!agent.managed || agent.process == AgentProcess.ENDED) {
                drop(key)
                continue
            }
            val old = agents.put(key, agent)?.takeIf { it.run == agent.run }
            // JB-8. A Framework notice can replace the input while a task is still in progress.
            // Retain only the last input for this run, in memory, across filters and reconnections.
            if (agent.input != null) tasks[key] = Task(agent.started, agent.input)
            else if (tasks[key]?.started != agent.started) tasks.remove(key)
            if (agent.state != AgentState.IDLE || key == selected || old == null) done.remove(key)
            else if (old.state == AgentState.WORKING || old.state == AgentState.DONE) done.add(key)
        }
        store.remember(records.filter { it.key in agents })
    }

    private fun drop(key: String) {
        agents.remove(key)
        done.remove(key)
        tasks.remove(key)
    }

    fun select(key: String?) {
        selected = key
        if (key != null) done.remove(key)
    }
}
