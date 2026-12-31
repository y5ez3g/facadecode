package facade.panel.model

import facade.framework.AgentRecord
import facade.framework.AgentRun
import facade.framework.AgentState
import facade.framework.Folder
import facade.framework.digest
import facade.launch.Catalog
import facade.launch.Repository
import facade.workspace.AgentsView
import facade.workspace.FilterMode
import facade.workspace.ViewPreferences

internal class AgentGroup(val repository: Repository?, val name: String, val members: List<AgentRecord>) {
    // JB-6. A folder key stays stable across renames of machine labels and changes to other groups.
    val key = if (repository == null) Heading.PINNED
        else digest(repository.main.machine + "\u0000" + repository.main.path)
}

// JB-4, JB-5, PICK-11, VIEW-41. Which agents the panel shows, in which groups and in which order.
internal class PanelModel(
    private val agents: AgentsView,
    private val view: ViewPreferences,
    private val catalog: Catalog,
    private val icon: (cli: String) -> String
) {
    private data class Place(val group: String, val started: String)

    private var painted = emptyMap<String, Place>()

    fun visible(mode: FilterMode = view.mode): List<AgentRecord> {
        val chosen = if (mode == FilterMode.PLACES) view.places.mapTo(hashSetOf(), catalog::repository) else emptySet()
        val pins = agents.pins.toSet()
        return agents.all.filter { agent ->
            agent.key in pins || when (mode) {
                FilterMode.ALL -> true
                FilterMode.PLACES -> catalog.repository(agent.folder) in chosen
                FilterMode.AUTO -> catalog.inProject(agent.folder)
            }
        }
    }

    /** JB-10. Counts the agents running now that Auto shows, and can count them again once more worktrees are known. */
    fun openingAuto(): () -> Int {
        val opening = agents.all
        val pins = agents.pins.toSet()
        return { opening.count { it.key in pins || catalog.inProject(it.folder) } }
    }

    // JB-10, JB-18. Every run contributes once. A saved check may add a choice, never a run.
    fun runningFolders(): List<Folder> = agents.all.map { it.folder }
    fun usedFolders(running: List<Folder> = runningFolders()): List<Folder> = running + view.places

    // JB-17, JB-18. Only path aliases merge for launch. Filter instead combines all linked checkouts.
    fun launchCounts(running: List<Folder>): Map<Folder, Int> = running.groupingBy(catalog::resolve).eachCount()

    // A folder keeps its slot while its agents are hidden or gone. New ones follow in alphabetical order.
    private fun order(): List<Folder> {
        val present = agents.all.map { catalog.repository(it.folder).main }.distinct()
            .sortedWith(compareBy({ it.name.lowercase() }, { it.path }, { it.machine }))
        return view.folderOrder + (present - view.folderOrder.toSet())
    }

    // JB-5, VIEW-41, VIEW-42. Generate headings and collision labels only for groups with visible members.
    fun groups(): List<AgentGroup> {
        val pins = agents.pins.toSet()
        val (fixed, others) = visible().partition { it.key in pins }
        val byFolder = others.groupBy { catalog.repository(it.folder) }
        val sameName = byFolder.keys.groupBy { it.main.machine to it.name }
        return buildList {
            if (fixed.isNotEmpty()) add(AgentGroup(null, "", fixed))
            for (folder in order()) {
                val repository = Repository(folder)
                val members = byFolder[repository] ?: continue
                val peers = sameName.getValue(folder.machine to folder.name).map { it.main }
                val suffix = if (peers.size == 1) "" else " · " + parentSuffix(folder, peers)
                val machine = if (folder.machine == catalog.local) "" else " · " + catalog.knownName(folder.machine)
                add(AgentGroup(repository, folder.name + suffix + machine, members))
            }
        }
    }

    // JB-5. Only panel headings abbreviate duplicate paths to the shortest distinct suffix.
    private fun parentSuffix(folder: Folder, peers: List<Folder>): String {
        fun parts(of: Folder) = of.path.trimEnd('/', '\\').split('/', '\\').dropLast(1)
        val parent = parts(folder)
        val others = peers.filter { it != folder }.map(::parts)
        val length = (1..parent.size).firstOrNull { n -> others.none { it.takeLast(n) == parent.takeLast(n) } }
        return parent.takeLast(length ?: parent.size).joinToString("/").ifEmpty { "/" }
    }

    // JB-6. The group as the panel last painted it, less what has left since. Ignore a stale menu once none remain.
    fun currentGroup(key: String): AgentGroup? {
        val group = groups().find { it.key == key } ?: return null
        val members = group.members.filter { painted[it.key] == Place(key, it.started) }
        return if (members.isEmpty()) null else AgentGroup(group.repository, group.name, members)
    }

    /** JB-64. Folding hides the rows without changing which runs belong to the heading. */
    fun shownRuns(key: String): List<AgentRun> = currentGroup(key)?.members.orEmpty().map { it.run }

    /** Which way a folder can move among the groups on screen. */
    fun moves(key: String): Pair<Boolean, Boolean> {
        val folders = groups().filter { it.repository != null }
        return (folders.firstOrNull()?.key != key) to (folders.lastOrNull()?.key != key)
    }

    fun moveGroup(key: String, delta: Int) {
        val folders = groups().mapNotNull { group -> group.repository?.let { group.key to it.main } }
        val index = folders.indexOfFirst { it.first == key }
        if (index < 0 || index + delta !in folders.indices) return
        val order = order().toMutableList()
        val from = order.indexOf(folders[index].second)
        val to = order.indexOf(folders[index + delta].second)
        order[from] = order[to].also { order[to] = order[from] }
        view.saveFolderOrder(order)
    }

    /** What to paint next. Folder actions stay limited to what it shows. */
    fun state(): PanelState {
        // Once the person has moved a folder, one that appears later also keeps its place.
        if (view.folderOrder.isNotEmpty()) view.saveFolderOrder(order())
        val names = agents.all.groupingBy { it.display.trim() }.eachCount()
        val groups = groups()
        painted = buildMap {
            for (group in groups) for (member in group.members) put(member.key, Place(group.key, member.started))
        }
        val sections = groups.map { group ->
            val markers = if (group.repository == null) machineMarkers(group.members) else emptyMap()
            val members = group.members.map { agent ->
                val compact = markers[agent.key]
                val tag = when {
                    names.getValue(agent.display.trim()) < 2 -> ""
                    compact != null -> agent.fullAddress
                    else -> agent.ref.agent
                }
                row(agent, group.key, tag, compact)
            }
            Section(Heading(group.key, group.name, members.maxOf { it.alert }), members)
        }
        return PanelState(sections, agents.all.size - painted.size, agents.online, agents.problem, view.folded)
    }

    // JB-38. The active tab can belong to a folded or filtered-out agent.
    fun detailRow(run: AgentRun): AgentRow? = agents.find(run)?.let { row(it, "", "") }

    private val AgentRecord.fullAddress get() = address.ifBlank { ref.agent + "@" + ref.machine }

    // JB-53. Keep the first different character at every split. For example, east and west
    // may each have a long run of identical characters followed by the same two numbers.
    private fun machineMarkers(pins: List<AgentRecord>): Map<String, AgentRow.Marker> = buildMap {
        data class Host(val agent: AgentRecord, val letters: List<String>)
        fun distinguish(peers: List<Host>, from: Int, prefix: String) {
            val first = peers.first().letters
            var at = from
            while (at < first.size && peers.all { it.letters.getOrNull(at) == first[at] }) at++
            val shared = when (at - from) {
                0 -> ""
                1 -> first[from]
                else -> "…"
            }
            for ((letter, group) in peers.groupBy { it.letters.getOrNull(at) }) {
                val lead = prefix + shared + letter.orEmpty()
                if (letter != null && group.size > 1) {
                    distinguish(group, at + 1, lead)
                    continue
                }
                for ((agent, letters) in group) {
                    val rest = letters.drop(at + 1).joinToString("")
                    val text = if (letter == null) agent.fullAddress else lead + rest
                    val minimum = if (rest.isEmpty()) text else lead + "…"
                    put(agent.key, AgentRow.Marker(text, minimum))
                }
            }
        }
        for (group in pins.groupBy { it.display.trim() to it.ref.agent }.values) {
            if (group.size < 2) continue
            val hosts = group.map { agent ->
                Host(agent, GRAPHEME.findAll(agent.fullAddress.substringAfter('@')).map { it.value }.toList())
            }
            distinguish(hosts, 0, group.first().ref.agent + "@")
        }
    }

    private fun row(agent: AgentRecord, group: String, tag: String, compact: AgentRow.Marker? = null): AgentRow {
        val error = agent.state == AgentState.ERROR
        return AgentRow(agent.run, group, agent.display.trim(), tag, agent.cli, icon(agent.cli), agent.fullAddress, agent.folder.path,
            agent.title, agents.task(agent).trim().ifBlank { agent.title },
            if (agents.unread(agent)) AgentState.DONE else agent.state,
            if (error) agent.message.replaceFirst(ERROR_PREFIX, "") else agent.message,
            agent.fault, agents.offline(agent), catalog.place(catalog.resolve(agent.folder)), compact)
    }

    private companion object {
        val GRAPHEME = Regex("\\X")
        val ERROR_PREFIX = Regex("^error:\\s*", RegexOption.IGNORE_CASE)
    }
}
