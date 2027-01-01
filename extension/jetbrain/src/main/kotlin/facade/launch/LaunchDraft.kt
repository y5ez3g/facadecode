package facade.launch

import facade.framework.Folder
import facade.framework.StartRequest
import java.util.UUID

// JB-15. Changing location invalidates the previous CLI list, even on a round trip to the same folder.
internal class LaunchDraft(initial: Folder) {
    var folder = initial
        private set
    var branch = ""
        private set
    var revision = 0
        private set
    private var submitted = false

    fun select(next: Folder, worktree: String = "") {
        folder = next
        branch = worktree
        revision++
    }

    // JB-16. A draft worktree keeps its full branch in the request even if its label is clipped.
    fun label(place: Folder, base: LocationLabel): LocationLabel {
        if (place != folder || branch.isBlank()) return base
        val repository = if (base.icon == "worktree") base.context else base.name
        return LocationLabel(branch, repository.ifBlank { base.name }, "worktree", base.machine)
    }

    /** The request for a CLI listed at [revision]. A list for an earlier location or a second choice starts nothing. */
    fun submit(revision: Int, cli: String, name: String): StartRequest? {
        if (submitted || revision != this.revision) return null
        submitted = true
        return StartRequest(folder, cli, name.trim(), branch, UUID.randomUUID().toString())
    }
}

// JB-19. A worktree's parent repository is a display label, not the checkout's path.
// For a proposed branch only the source directory is known until the start succeeds.
internal data class LaunchPlace(val folder: Folder?, val label: LocationLabel, val branch: String = "") {
    override fun toString() = label.toString()
}

// JB-17, JB-18. The launch dropdown always identifies the exact checkout on its machine.
internal fun Catalog.launchPlaces(draft: LaunchDraft, used: Collection<Folder>, order: List<Folder> = emptyList(), machineName: (String) -> String) =
    folders(used + draft.folder, order).flatMap { folder ->
        val label = label(folder, if (folder.machine == local) "" else machineName(folder.machine))
        val current = LaunchPlace(folder, label)
        // JB-18. A proposed branch keeps its source selectable so it can be abandoned.
        if (folder == resolve(draft.folder) && draft.branch.isNotBlank())
            listOf(current, LaunchPlace(folder, draft.label(draft.folder, label), draft.branch))
        else listOf(current)
    }

// A Windows machine has drives and shared folders.
internal fun isAbsolutePath(path: String) =
    path.startsWith('/') || path.matches(Regex("""[a-zA-Z]:[\\/].*|[\\/]{2}[^\\/]+[\\/][^\\/].*"""))
