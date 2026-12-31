package facade.panel.model

import facade.framework.Folder
import facade.launch.Catalog
import facade.launch.LocationLabel
import facade.launch.Repository
import facade.shared.Words
import facade.workspace.FilterMode
import facade.workspace.ViewPreferences

// JB-10. The choices in an open filter. They are independent of the current search and of the saved
// filter, which changes once, when the person confirms.
internal class FilterDraft(private val view: ViewPreferences, private val catalog: Catalog) {
    var mode = view.mode
        private set
    var repositories: Set<Repository> = view.places.mapTo(linkedSetOf(), catalog::repository)
        private set
    private var applied = false

    /** JB-17. A checked worktree becomes its repository once the checkout is known. No check is ever lost. */
    fun refresh() {
        repositories = repositories.mapTo(linkedSetOf()) { catalog.repository(it.main) }
    }

    fun toggle(scope: FilterMode) {
        mode = if (mode == scope) view.defaultMode else scope
        repositories = emptySet()
    }

    fun toggle(repository: Repository) {
        repositories = if (repository in repositories) repositories - repository else repositories + repository
        mode = if (repositories.isEmpty()) view.defaultMode else FilterMode.PLACES
    }

    fun apply() {
        if (applied) return
        applied = true
        view.saveFilter(mode, repositories.map { it.main })
    }
}

/** One location of the filter. The path of a linked worktree finds its repository too. */
internal data class FilterRow(
    val repository: Repository, val label: LocationLabel, val group: String, val search: String, val count: Int
)

// JB-10, JB-17, PICK-6. Regroup the same opening runs when the catalog learns a worktree's owner.
internal fun filterRows(
    catalog: Catalog, used: Collection<Folder>, words: Words, order: List<Folder> = emptyList(),
    running: List<Folder> = emptyList()
): List<FilterRow> {
    val counts = running.groupingBy(catalog::repository).eachCount()
    val rows = catalog.folders(used, order, includeProject = false).map(catalog::repository).distinct()
    return rows.map { repository ->
        val machine = catalog.machineName(repository.main.machine, words)
        FilterRow(repository, catalog.label(repository),
            group = catalog.machineCaption(repository.main.machine, words),
            count = counts[repository] ?: 0,
            search = (listOf(machine, repository.main.path) + catalog.worktrees(repository).map { it.path }).joinToString(" "))
    }
}
