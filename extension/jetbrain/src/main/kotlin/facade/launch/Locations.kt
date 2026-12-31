package facade.launch

import facade.framework.AgentRun
import facade.framework.Folder
import facade.framework.LaunchCalls
import facade.framework.Link
import facade.framework.LocationRecord
import facade.framework.MachineRecord
import facade.shared.Log
import facade.shared.Post
import java.nio.file.Path
import java.util.concurrent.Executor

// JB-16, JB-17. Keeps the catalog current. Everything it adds is a hint: labels improve as it arrives,
// so a failed read only goes to the log.
internal class Locations(
    private val catalog: Catalog,
    private val link: Link<LaunchCalls>,
    private val background: Executor,
    private val post: Post,
    private val log: Log,
    private val changed: () -> Unit
) {
    private val asked = mutableSetOf<Folder>()
    private var runs = emptySet<AgentRun>()
    private var reading = false
    private var again = false

    fun rootsChanged(paths: List<String>) {
        if (!catalog.contentRoots(paths)) return
        refreshProject()
        changed()
    }

    fun connected(machine: String) {
        catalog.connected(machine)
        asked.clear()
        refreshProject()
    }

    fun machines(all: List<MachineRecord>) {
        catalog.machines(all)
        changed()
    }

    /** PICK-55. Everything that asks during a read shares the one that follows it. */
    fun refreshProject() {
        val roots = catalog.roots
        if (roots.isEmpty() || catalog.local.isEmpty()) return
        again = reading
        if (reading) return
        reading = true
        read(catalog.local, roots) {
            reading = false
            if (it.isNotEmpty() && roots == catalog.roots) {
                catalog.projectCheckouts(it)
                changed()
            }
            if (again) refreshProject()
        }
    }

    // Read each folder once per connection. Start and resume keep using the original path.
    fun resolve(running: Map<AgentRun, Folder>, saved: Collection<Folder>) {
        // JB-34, PICK-55. A new run outside the project can work in a worktree made since the last read.
        // Its folder can be a known one, because a path can be used again.
        val new = (running - runs).values
        runs = running.keys.toSet()
        if (new.any { it.machine == catalog.local && !catalog.inProject(it) }) refreshProject()
        val fresh = (running.values + saved).filter(asked::add)
        if (fresh.isEmpty()) return
        for ((machine, those) in fresh.groupBy { it.machine }) read(machine, those.map(Folder::path)) {
            if (it.isEmpty()) return@read
            catalog.remember(it)
            changed()
        }
        val here = fresh.filter { it.machine == catalog.local }
        if (here.isEmpty()) return
        background.execute {
            val paths = here.associateWith { folder ->
                runCatching { folder.copy(path = Path.of(folder.path).toRealPath().toString()) }.getOrDefault(folder)
            }
            post.run {
                catalog.alias(paths)
                changed()
            }
        }
    }

    // JB-99. A missing folder can invalidate a batch. On invalid_argument, retry each path separately.
    // Wait for all replies, then pass on once what was found.
    private fun read(machine: String, paths: List<String>, done: (List<LocationRecord>) -> Unit) {
        val found = mutableListOf<LocationRecord>()
        var open = 0
        fun settle() { if (--open == 0) done(found) }
        fun ask(those: List<String>) {
            open++
            link.ask({ it.locations(machine, those) }, { failure ->
                if (failure.code == "invalid_argument" && those.size > 1) those.forEach { ask(listOf(it)) }
                else log.write("The checkouts of ${those.joinToString()} could not be read: ${failure.text}")
                settle()
            }) {
                found += it
                settle()
            }
        }
        ask(paths)
    }
}
