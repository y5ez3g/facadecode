package facade.framework

import com.google.gson.JsonArray
import com.google.gson.JsonObject

// The daemon's answers as the islands above use them. Unknown values keep a neutral meaning,
// so a newer service never breaks an older plugin.

internal data class Size(val columns: Int = 80, val rows: Int = 24)

internal data class AgentRef(val machine: String, val agent: String) {
    /** JB-4. The form saved with Pins and order. */
    val key get() = "$machine/$agent"

    companion object {
        fun parse(key: String): AgentRef? {
            val machine = key.substringBefore('/', "")
            val agent = key.substringAfter('/', "")
            return if (machine.isEmpty() || agent.isEmpty()) null else AgentRef(machine, agent)
        }
    }
}

/** The exact directory an agent runs in or a start uses, on one machine. */
internal data class Folder(val machine: String, val path: String) {
    val name get() = path.trimEnd('/', '\\').substringAfterLast('/').substringAfterLast('\\').ifEmpty { path }
}

internal enum class AgentState { STARTING, WORKING, WAITING, DONE, IDLE, ERROR, UNKNOWN }
internal enum class AgentProcess { RUNNING, ENDED, UNKNOWN }
internal enum class Fault { TOOLS_DISCONNECTED, TOOLS_UNAVAILABLE, NOT_READY, OTHER }

internal data class AgentRecord(
    val ref: AgentRef,
    val address: String,
    val name: String,
    val cli: String,
    val folder: Folder,
    val managed: Boolean,
    val process: AgentProcess,
    val state: AgentState,
    /** Identifies one run. A resumed agent keeps its reference and gets another start. */
    val started: String,
    val session: String,
    val title: String,
    /** The last input from a person or another agent. Null after one of Facade's own notices. */
    val input: String?,
    val message: String,
    val fault: Fault,
    val unreachable: Boolean,
    /** The agent that started this one. */
    val creator: AgentRef? = null,
    /** Set only if the agent ended by itself in a way that nobody asked for. */
    val crash: Crash? = null
) {
    val key get() = ref.key
    val display get() = name.ifBlank { address }
    val run get() = AgentRun(key, started)
}

/** How a crashed agent's program ended, as far as the service knows. */
internal data class Crash(val code: String, val signal: String)

/** One run of an agent. Actions on it stop applying once the agent ends or starts again. */
internal data class AgentRun(val key: String, val started: String)

/** What one machine reports. No list means that its agents did not change. */
internal data class MachineAgents(val machine: String, val synced: Boolean, val agents: List<AgentRecord>?)
internal data class AgentsSnapshot(val agents: List<AgentRecord>, val machines: List<MachineAgents>)

internal sealed interface AgentsChange {
    data class Updated(val agent: AgentRecord) : AgentsChange
    data class Removed(val ref: AgentRef, val forgotten: Boolean) : AgentsChange
    data class Machine(val machine: MachineAgents) : AgentsChange
}

internal enum class LocationKind { FOLDER, MAIN, WORKTREE }

/** [source] is the requested folder that this checkout answers. */
internal data class LocationRecord(val folder: Folder, val kind: LocationKind, val source: String = "")

/** [problem] says what is wrong with the CLI's settings. A CLI that is only not installed has none. */
internal data class CliRecord(val id: String, val name: String, val available: Boolean, val problem: String = "")
/** [problem] concerns the settings file as a whole. */
internal data class CliAnswer(val clis: List<CliRecord>, val problem: String = "")

internal enum class MachineState { ONLINE, CONNECTING, DISCONNECTED, SLEEPING, SIGN_IN, UNREACHABLE }

/** A saved connection. [signIn] holds the arguments after `facade` while SSH waits for the person. */
internal data class SavedConnection(val machine: String, val initiator: String, val signIn: List<String>?,
    val destination: String = "")
internal data class MachineRecord(
    val id: String, val name: String, val state: MachineState, val connections: List<SavedConnection> = emptyList()
)

/** What a resume names: an ended agent's record, or a session that the CLI saved. */
internal sealed interface ResumeTarget {
    val machine: String
    data class Agent(val ref: AgentRef) : ResumeTarget { override val machine get() = ref.machine }
    data class Session(override val machine: String, val cli: String, val session: String, val folder: String) : ResumeTarget
}

internal data class ResumeCandidate(
    val target: ResumeTarget,
    val cli: String,
    val folder: Folder,
    val session: String,
    val agent: AgentRef? = null,
    val name: String = "",
    /** The session's name, or else the title its CLI gave it. */
    val title: String = "",
    val at: String = "",
    /** The CLI's title, which still finds a session that has a name. */
    val summary: String = ""
)

internal data class StopOutcome(val ref: AgentRef, val stopped: Boolean, val problem: String = "")

/** One part of a machine's removal. A blank status means that the service did not try it. */
internal data class RemovalStep(val status: String = "", val reason: String = "") {
    val failed get() = status == "failed"
}

/**
 * What removing a machine did besides deleting the saved connection to it. [there] is how the machine took the
 * request, [key] this machine's SSH key on it, [back] its connection back to this machine, [access] its key here.
 */
internal data class Removal(val there: RemovalStep = RemovalStep(), val key: RemovalStep = RemovalStep(),
    val back: RemovalStep = RemovalStep(), val access: RemovalStep = RemovalStep())

internal data class StartRequest(
    val folder: Folder, val cli: String, val name: String, val branch: String, val id: String, val size: Size = Size()
)

internal data class TerminalColors(val foreground: String, val background: String, val cursor: String)

/** Reads the daemon's JSON. Records without an identity are dropped. */
internal object Decode {
    private fun JsonObject.flag(key: String) = text(key) == "true"

    fun ref(json: JsonObject) = AgentRef(json.text("machine_id"), json.text("agent_id"))
    fun size(json: JsonObject) = Size(json["cols"].asInt, json["rows"].asInt)

    fun agent(json: JsonObject): AgentRecord {
        val ref = ref(json.child("reference"))
        val detail = json.child("state_detail")
        val said = json.child("said")
        return AgentRecord(
            ref = ref,
            address = json.text("address"),
            name = json.text("name"),
            cli = json.text("cli"),
            folder = Folder(ref.machine, json.text("cwd")),
            managed = json.text("type") == "managed",
            process = when (json.text("process")) {
                "running" -> AgentProcess.RUNNING
                "ended" -> AgentProcess.ENDED
                else -> AgentProcess.UNKNOWN
            },
            state = when (json.text("state")) {
                "starting" -> AgentState.STARTING
                "working" -> AgentState.WORKING
                "waiting_for_you" -> AgentState.WAITING
                "just_done" -> AgentState.DONE
                "idle" -> AgentState.IDLE
                "error" -> AgentState.ERROR
                else -> AgentState.UNKNOWN
            },
            started = json.text("started_at"),
            session = json.text("session"),
            title = json.text("session_name").trim().ifBlank { json.text("title").trim() },
            input = said.text("text").takeIf { it.isNotBlank() && said.text("from") != "facade" },
            message = detail.text("text").trim(),
            fault = when {
                json.text("tools_state") == "unavailable" ->
                    if (json.text("tools_reason") == "disconnected") Fault.TOOLS_DISCONNECTED else Fault.TOOLS_UNAVAILABLE
                detail.text("reason") == "not_ready" -> Fault.NOT_READY
                else -> Fault.OTHER
            },
            unreachable = json.flag("unreachable"),
            creator = (json["creator"] as? JsonObject)?.let(::ref),
            crash = json.child("exit").takeIf { json.text("process") == "ended" && detail.text("how") == "crashed" }
                ?.let { Crash(it.text("code"), it.text("signal")) }
        )
    }

    private fun machineAgents(json: JsonObject) = MachineAgents(json.text("machine_id"), json.text("state") == "synced",
        if (json.has("agents")) json.rows("agents").map(::agent) else null)

    fun snapshot(json: JsonObject) =
        AgentsSnapshot(json.rows("agents").map(::agent), json.rows("machines").map(::machineAgents))

    fun change(json: JsonObject): AgentsChange? = when (json.text("kind")) {
        "updated" -> AgentsChange.Updated(agent(json.child("agent")))
        "removed" -> AgentsChange.Removed(ref(json), json.text("cause") == "removed")
        "machine_state" -> AgentsChange.Machine(machineAgents(json.child("machine")))
        else -> null
    }

    fun location(machine: String, json: JsonObject) = LocationRecord(Folder(machine, json.text("path")),
        when (json.text("kind")) {
            "main" -> LocationKind.MAIN
            "worktree" -> LocationKind.WORKTREE
            else -> LocationKind.FOLDER
        }, json.text("source_folder"))

    fun cli(json: JsonObject) = json.text("cli").let {
        CliRecord(it, json.text("display_name").ifBlank { it }, json.flag("available"),
            if (json.flag("available") || json.flag("not_installed")) "" else json.text("problem").trim())
    }

    fun machine(json: JsonObject) = MachineRecord(json.text("machine_id"), json.text("name"),
        when (json.text("state")) {
            "online" -> MachineState.ONLINE
            "connecting" -> MachineState.CONNECTING
            "disconnected" -> MachineState.DISCONNECTED
            "sleeping" -> MachineState.SLEEPING
            "ssh_interaction_required" -> MachineState.SIGN_IN
            else -> MachineState.UNREACHABLE
        },
        json.rows("connections").filter { it.text("kind") == "saved" }.map { connection ->
            val words = (connection.child("ssh_interaction")["command"] as? JsonArray)?.map { it.asString }
            SavedConnection(connection.text("machine_id"), connection.text("initiator_machine_id"),
                words?.takeIf { it.take(3) == listOf("facade", "machine", "add") }?.drop(1),
                // JB-28. Only a saved SSH destination is display text. Never display command or transport arguments.
                connection.child("transport").takeIf { it.text("kind") == "ssh" }?.text("ssh_destination").orEmpty())
        })

    fun candidate(json: JsonObject): ResumeCandidate? {
        val target = json.child("target")
        val machine = json.text("machine_id")
        return ResumeCandidate(
            target = when (target.text("kind")) {
                "agent" -> ResumeTarget.Agent(ref(target.child("reference")))
                "session" -> ResumeTarget.Session(target.text("machine_id"), target.text("cli"), target.text("session"),
                    target.text("folder"))
                else -> return null
            },
            cli = json.text("cli"),
            folder = Folder(machine, json.text("folder")),
            session = json.text("session"),
            agent = (json["agent"] as? JsonObject)?.let(::ref),
            name = json.text("name").trim(),
            title = json.text("session_name").ifBlank { json.text("title") }.trim(),
            at = json.text("at"),
            summary = json.text("title")
        )
    }

    // AGENT-13. An agent that ended on its own just before is as stopped as the person wants it.
    fun stopped(json: JsonObject): StopOutcome? = (json["target"] as? JsonObject)?.let {
        val error = json.child("error")
        StopOutcome(ref(it), json.text("status") == "stopped" || error.child("data").text("reason") == "ended",
            error.text("message"))
    }

    fun removal(json: JsonObject): Removal {
        fun step(json: JsonObject) = RemovalStep(json.text("status"), json.text("reason").trim())
        val there = json.child("there")
        return Removal(step(there), step(there.child("key")), step(there.child("return_connection")), step(json.child("authorization")))
    }
}

/** Writes the arguments the daemon expects. */
internal object Encode {
    fun ref(ref: AgentRef) = obj("machine_id" to ref.machine, "agent_id" to ref.agent)
    fun size(size: Size) = obj("cols" to size.columns, "rows" to size.rows)
    fun scope(machine: String, local: String) =
        if (machine == local) obj("kind" to "local") else obj("kind" to "machine", "machine" to machine)

    fun target(target: ResumeTarget) = when (target) {
        is ResumeTarget.Agent -> obj("kind" to "agent", "reference" to ref(target.ref))
        is ResumeTarget.Session -> obj("kind" to "session", "machine_id" to target.machine, "cli" to target.cli,
            "session" to target.session, "folder" to target.folder)
    }

    // JB-6. Always send exact machine and agent references, including for a single row.
    fun stop(refs: List<AgentRef>): JsonObject {
        require(refs.isNotEmpty())
        return obj("selection" to obj("kind" to "targets", "targets" to refs.map(::ref)))
    }

    fun start(request: StartRequest, local: String, environment: Map<String, String>? = null) = obj(
        "scope" to scope(request.folder.machine, local), "folder" to request.folder.path, "cli" to request.cli,
        "size" to size(request.size), "name" to request.name.ifBlank { null },
        "worktree" to request.branch.ifBlank { null }, "request_id" to request.id, "env" to environment)

    fun colors(colors: TerminalColors) =
        obj("foreground" to colors.foreground, "background" to colors.background, "cursor" to colors.cursor)
}
