package facade.workspace

import com.google.gson.Gson
import com.google.gson.JsonArray
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import facade.framework.AgentRecord
import facade.framework.Folder

/** Where a project's preferences are kept. */
internal interface Storage {
    fun read(): String?
    fun write(value: String)
}

internal enum class FilterMode(val saved: String) { AUTO("auto"), ALL("all"), PLACES("places") }

/** What the panel shows and in which order. Nothing here can change an agent or a Pin. */
internal interface ViewPreferences {
    /** The scope that clearing the last check restores. */
    val defaultMode: FilterMode
    val mode: FilterMode
    val places: List<Folder>
    val folderOrder: List<Folder>
    /** The keys of the groups that the person folded. */
    val folded: Set<String>
    fun saveFilter(mode: FilterMode, places: List<Folder>)
    fun saveFolderOrder(order: List<Folder>)
    fun saveFolded(keys: Set<String>)
}

/** What a Pin needs to come back once the service no longer has its agent's record. */
internal data class PinnedAgent(val cli: String, val session: String, val path: String, val name: String)

// JB-4. The only writer of a project's preferences. It writes each change once and keeps the old state
// if that fails, so the panel never shows something that was not saved. The JSON keeps its field names
// across versions. The last CLI and folder that earlier versions saved are ignored (JB-15).
internal class WorkspaceStore(private val storage: Storage, hasProject: Boolean) : ViewPreferences {
    private data class State(val mode: FilterMode, val places: List<Folder>, val order: List<String>,
                             val pins: List<String>, val pinned: Map<String, PinnedAgent>, val members: List<String>,
                             val folderOrder: List<Folder>, val folded: Set<String>)

    override val defaultMode = if (hasProject) FilterMode.AUTO else FilterMode.ALL
    private val gson = Gson()
    private var state = load()

    override val mode get() = state.mode
    override val places get() = state.places
    override val folderOrder get() = state.folderOrder
    override val folded get() = state.folded
    val order get() = state.order
    val pins get() = state.pins
    /** JB-31. The agents that were started, resumed or pinned in this project. */
    val members get() = state.members
    fun pinned(key: String) = state.pinned[key]

    private fun load(): State {
        val saved = runCatching { storage.read()?.let { JsonParser.parseString(it).asJsonObject } }
            .getOrNull() ?: JsonObject()
        fun JsonObject.text(key: String) = get(key)?.takeIf { it.isJsonPrimitive }?.asString.orEmpty()
        fun keys(name: String) = (saved[name] as? JsonArray)?.filter { it.isJsonPrimitive }
            ?.map { it.asString }?.distinct().orEmpty()
        fun folders(name: String) = (saved[name] as? JsonArray)?.filterIsInstance<JsonObject>()
            ?.map { Folder(it.text("machine"), it.text("path")) }?.filter { it.path.isNotEmpty() }?.distinct().orEmpty()
        val pinned = (saved["pinned"] as? JsonObject)?.entrySet().orEmpty().mapNotNull { (key, value) ->
            (value as? JsonObject)?.let {
                key to PinnedAgent(it.text("cli"), it.text("session"), it.text("path"), it.text("name"))
            }
        }.toMap()
        return State(FilterMode.entries.find { it.saved == saved.text("mode") } ?: defaultMode,
            folders("places"), keys("order"), keys("pins"), pinned, keys("members"), folders("projects"), keys("folded").toSet())
    }

    private fun save(next: State) {
        if (next == state) return
        storage.write(gson.toJson(mapOf("mode" to next.mode.saved, "places" to next.places, "order" to next.order,
            "pins" to next.pins, "pinned" to next.pinned, "members" to next.members, "projects" to next.folderOrder,
            "folded" to next.folded)))
        state = next
    }

    override fun saveFilter(mode: FilterMode, places: List<Folder>) = save(state.copy(mode = mode, places = places.toList()))
    override fun saveFolderOrder(order: List<Folder>) = save(state.copy(folderOrder = order.toList()))
    override fun saveFolded(keys: Set<String>) = save(state.copy(folded = keys.toSet()))

    // A resumed CLI can take a moment to report its session again. Until then, keep the one of its Pin [key].
    private fun facts(agent: AgentRecord, key: String = agent.key) = PinnedAgent(agent.cli,
        agent.session.ifEmpty { state.pinned[key]?.session.orEmpty() }, agent.folder.path, agent.name)

    /** JB-11. The agent keeps its slot in the order, so that unpinning returns it to the same place. */
    fun pin(agent: AgentRecord, pinned: Boolean) {
        val key = agent.key
        if (!pinned) unpin(key)
        else if (key !in state.pins) save(state.copy(pins = state.pins + key, pinned = state.pinned + (key to facts(agent)),
            members = (state.members + key).distinct()))
    }

    fun unpin(key: String) {
        if (key in state.pins) save(state.copy(pins = state.pins - key, pinned = state.pinned - key))
    }

    /** JB-32. The Pin [key] came back as [agent], which can have another reference. Its place stays the same. */
    fun repin(key: String, agent: AgentRecord) {
        fun List<String>.moved() = map { if (it == key) agent.key else it }.distinct()
        save(state.copy(pins = state.pins.moved(), pinned = state.pinned - key + (agent.key to facts(agent, key)),
            order = state.order.moved(), members = (state.members.moved() + agent.key).distinct()))
    }

    fun join(key: String) = save(state.copy(members = (state.members + key).distinct()))

    /** Gives new agents a place, and keeps what a Pin needs up to date, such as a session that is reported later. */
    fun remember(agents: List<AgentRecord>) {
        val fresh = agents.map { it.key }.distinct() - state.order.toSet()
        val pinned = agents.filter { it.key in state.pins }.associate { it.key to facts(it) }
        save(state.copy(order = state.order + fresh, pinned = state.pinned + pinned))
    }

    /** The record is gone for good. */
    fun forget(key: String, unpin: Boolean) {
        val kept = !unpin && key in state.pins
        save(state.copy(order = state.order - key, pins = if (unpin) state.pins - key else state.pins,
            pinned = if (unpin) state.pinned - key else state.pinned, members = if (kept) state.members else state.members - key))
    }

    /** AGENT-3. Drops the unpinned agents of [machine] that its complete list no longer holds. */
    fun retain(machine: String, listed: Set<String>) {
        fun List<String>.kept() = filter { !it.startsWith("$machine/") || it in listed || it in state.pins }
        save(state.copy(order = state.order.kept(), members = state.members.kept()))
    }
}
