package facade.launch

import facade.framework.Folder
import facade.framework.LocationKind
import facade.framework.LocationRecord
import facade.framework.MachineRecord
import facade.framework.MachineState
import facade.shared.Words
import java.nio.file.Path

/** A place's name with the context that tells it apart. [icon] names its drawing. */
internal data class LocationLabel(val name: String, val context: String, val icon: String, val machine: String = "") {
    override fun toString() = listOf(name, context, machine).filter(String::isNotBlank).joinToString(" · ")
}

/**
 * JB-17. What a heading and a filter check stand for: a main checkout with all its linked worktrees, or a
 * plain folder on its own. An agent never starts in a repository, only in an exact [Folder].
 */
internal data class Repository(val main: Folder) {
    val name get() = main.name
}

// JB-16, JB-17. What is known about machines, folders and checkouts. The panel, the filter and New Agent
// all read the same facts. All changes happen on the event thread.
internal class Catalog(private val project: String?, private val home: String = System.getProperty("user.home")) {
    private val known = linkedMapOf<String, MachineRecord>()
    private val aliases = mutableMapOf<Folder, Folder>()
    private val repositories = mutableMapOf<Folder, Repository>()
    private val kinds = mutableMapOf<Folder, LocationKind>()
    private var checkouts = emptyList<Folder>()
    // JB-10. A nested module is already covered by its parent. Only independent roots
    // add a launch choice. An agent's exact subfolder remains a separate choice.
    var roots = listOfNotNull(project)
        private set

    fun contentRoots(paths: List<String>): Boolean {
        val candidates = (listOfNotNull(project) + paths).distinct().map { Path.of(it).normalize() }.distinct()
        val next = candidates.filter { path ->
            path.toString() == project || candidates.none { it != path && path.startsWith(it) }
        }.map(Path::toString)
        if (roots == next) return false
        roots = next
        checkouts = emptyList()
        return true
    }

    var local = ""
        private set

    /** Known facts stay until they are read again, so that a reconnection never regroups the panel. */
    fun connected(machine: String) {
        local = machine
    }

    val machines: Collection<MachineRecord> get() = known.values
    fun machines(list: List<MachineRecord>) {
        known.clear()
        list.associateByTo(known) { it.id }
    }

    fun machineName(id: String, words: Words) = known[id]?.name?.ifEmpty { null }
        ?: if (id == local) words.t("This machine") else id.take(8)

    // JB-16. The local caption does not depend on the other machines in the list.
    fun machineCaption(id: String, words: Words): String {
        val name = machineName(id, words)
        return if (id == local) words.t("{0} · Local", name) else name
    }

    /** For a heading, which always needs a name. */
    fun knownName(id: String) = known[id]?.name.orEmpty().ifBlank { id }

    /** PICK-34. The other machines that can answer now. */
    val reachable get() = known.values.filter {
        it.id != local && it.state != MachineState.UNREACHABLE && it.state != MachineState.SIGN_IN
    }.map { it.id }

    // location.list can return multiple repositories, each identified by its input folder.
    fun remember(rows: List<LocationRecord>) {
        for (checkout in rows.groupBy { it.folder.machine to it.source }.values) {
            val main = checkout.firstOrNull { it.kind == LocationKind.MAIN }
            for (row in checkout) {
                kinds[row.folder] = row.kind
                if (row.kind == LocationKind.WORKTREE && main != null) repositories[row.folder] = Repository(main.folder)
                else repositories.remove(row.folder)
            }
        }
    }

    /** The project's own folder and its linked checkouts. */
    fun projectCheckouts(rows: List<LocationRecord>) {
        remember(rows)
        checkouts = rows.map { it.folder }
    }

    /** Two spellings can name one directory, for example /tmp and /private/tmp on macOS. */
    fun alias(paths: Map<Folder, Folder>) = aliases.putAll(paths)
    fun resolve(folder: Folder) = aliases[folder] ?: folder

    // JB-17. Use the exact machine and main checkout for both sides of a filter.
    // A nested directory remains separate unless the Framework identifies a linked checkout.
    fun repository(folder: Folder): Repository = resolve(folder).let { repositories[it] ?: Repository(it) }
    fun worktrees(repository: Repository) = repositories.filterValues { it == repository }.keys

    /** JB-4. The folders of the project on this machine. A path counts by its whole components. */
    fun inProject(folder: Folder): Boolean {
        if (folder.machine != local) return false
        val path = Path.of(resolve(folder).path).normalize()
        return (checkouts.filter { it.machine == local }.map { it.path } + roots)
            .any { path.startsWith(Path.of(it).normalize()) }
    }

    /** Every known folder, each checkout next to its repository. The main checkout is offered even if only a worktree is used. */
    fun folders(
        used: Collection<Folder>, order: List<Folder> = emptyList(), includeProject: Boolean = true
    ): List<Folder> {
        val exact = used.mapTo(linkedSetOf(), ::resolve)
        if (includeProject) {
            exact.addAll(checkouts)
            roots.mapTo(exact) { resolve(Folder(local, it)) }
        }
        val ranks = order.map { repository(it).main }.distinct().withIndex().associate { it.value to it.index }
        return (exact + exact.map { repository(it).main }).sortedWith(compareBy(
            { it.machine != local }, { knownName(it.machine).lowercase() }, { it.machine },
            { ranks[repository(it).main] ?: Int.MAX_VALUE }, { repository(it).name.lowercase() },
            { repository(it).main.path }, { it != repository(it).main }, { it.name.lowercase() }, { it.path }))
    }

    // JB-16. A location keeps the same context regardless of its peers and the search query.
    fun label(folder: Folder, machine: String = ""): LocationLabel =
        LocationLabel(folder.name, repositories[folder]?.name ?: parentLabel(folder), icon(folder), machine)

    /** JB-17. A filter check also covers the linked worktrees, so it never draws one of them. */
    fun label(repository: Repository): LocationLabel =
        label(repository.main).let { if (it.icon == "worktree") it.copy(icon = "folder") else it }

    /** JB-8. Where an agent works, for its details. */
    fun place(folder: Folder): LocationLabel {
        val here = folder.machine == local
        val icon = icon(folder)
        val context = when {
            icon == "worktree" -> repositories[folder]?.name.orEmpty()
            here && folder.path == home -> ""
            else -> parentLabel(folder)
        }
        return LocationLabel(if (here && folder.path == home) "~" else folder.name,
            listOf(context, if (here) "" else known[folder.machine]?.name.orEmpty()).filter { it.isNotEmpty() }
                .joinToString(" · "), icon)
    }

    private fun icon(folder: Folder) = when (kinds[folder]) {
        LocationKind.MAIN -> "repo"
        LocationKind.WORKTREE -> "worktree"
        else -> "folder"
    }

    private fun parentLabel(folder: Folder): String {
        val clean = folder.path.trimEnd('/', '\\')
        val end = clean.lastIndexOfAny(charArrayOf('/', '\\'))
        if (end < 0) return ""
        val parent = clean.take(if (end == 0 || (end == 2 && clean[1] == ':')) end + 1 else end)
        return if (folder.machine == local && (parent == home || parent.startsWith("$home/")))
            "~" + parent.removePrefix(home) else parent
    }
}
