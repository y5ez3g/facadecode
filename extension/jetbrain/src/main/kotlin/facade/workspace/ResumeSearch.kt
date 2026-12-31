package facade.workspace

import facade.framework.AgentCalls
import facade.framework.Folder
import facade.framework.Link
import facade.framework.LocationKind
import facade.framework.ResumeCandidate
import facade.framework.ResumeQuery
import facade.framework.ResumeTarget
import java.time.Instant
import java.util.concurrent.CompletableFuture

/** What there is to resume so far. [problem] is set once nothing could be read at all. */
internal data class ResumeResults(val items: List<ResumeCandidate>, val waiting: Boolean, val problem: String? = null)

// JB-15. Sort after deduplication so a newer saved session can precede an older ended agent.
internal fun newestFirst(items: List<ResumeCandidate>) = items.sortedByDescending {
    runCatching { Instant.parse(it.at) }.getOrNull()
}

// PICK-31, PICK-34, PICK-38. Answers on the event thread, once or as each machine reports.
internal class ResumeSearch(private val link: Link<AgentCalls>, private val project: String?,
    private val roots: () -> List<String> = { listOfNotNull(project) }) {
    private class Answer(val items: List<ResumeCandidate>, val problem: String? = null)

    // JB-15, PICK-34. Start the agent lookups together. Publish this machine before scanning
    // CLI history, then merge late replies by target. A recorded agent wins over its saved session.
    fun everywhere(local: String, others: List<String>, show: (ResumeResults) -> Unit) {
        val machines = (listOf(local) + others).distinct()
        val folders = roots().distinct().ifEmpty { listOf(null) }
        val answers = arrayOfNulls<Answer>(machines.size + folders.size)
        var next = 0
        fun publish() {
            if (answers[0] == null) return
            val waiting = answers.any { it == null }
            val items = answers.flatMap { it?.items.orEmpty() }
                .distinctBy { Triple(it.folder.machine, it.cli, it.session.ifBlank { it.target.toString() }) }
            if (waiting && items.isEmpty()) return
            val failed = answers.all { it?.problem != null }
            show(ResumeResults(newestFirst(items), waiting, if (failed) answers[0]?.problem else null))
        }
        fun history() {
            if (next == folders.size) return
            val index = next++
            fun settle(answer: Answer) {
                answers[machines.size + index] = answer
                publish()
                history()
            }
            link.ask({ it.resumable(ResumeQuery.Sessions(folders[index])) }, { settle(Answer(emptyList(), it.clause)) }) {
                settle(Answer(newestFirst(it.filter { row -> row.target is ResumeTarget.Session })))
            }
        }
        machines.forEachIndexed { slot, machine ->
            fun settle(answer: Answer) {
                answers[slot] = answer
                publish()
                if (slot == 0) repeat(minOf(8, folders.size)) { history() }
            }
            link.ask({ it.resumable(ResumeQuery.Agents(machine)) }, { settle(Answer(emptyList(), it.clause)) }) {
                settle(Answer(newestFirst(it.filter { row -> row.target is ResumeTarget.Agent })))
            }
        }
    }

    fun here(folder: Folder, show: (ResumeResults) -> Unit) =
        link.ask({ it.resumableHere(folder) }, { show(ResumeResults(emptyList(), false, it.clause)) }) {
            show(ResumeResults(newestFirst(it), false))
        }
}

// JB-6, PICK-59. Refresh checkouts before querying. Never fall back to an unscoped
// resume request when a folder is missing or inaccessible.
internal fun AgentCalls.resumableHere(here: Folder): CompletableFuture<List<ResumeCandidate>> =
    locations(here.machine, listOf(here.path)).thenCompose { locations ->
        val folders = buildSet {
            add(here)
            // The peer may resolve a path alias to an unrelated checkout.
            val checkouts = locations.filter { it.folder.machine == here.machine && it.kind != LocationKind.FOLDER }
            if (checkouts.any { it.folder == here }) checkouts.map { it.folder }.filterTo(this) { it.path.isNotBlank() }
        }.toList()
        val items = mutableListOf<ResumeCandidate>()
        fun batch(offset: Int): CompletableFuture<List<ResumeCandidate>> {
            if (offset >= folders.size) return CompletableFuture.completedFuture(
                newestFirst(items).sortedBy { it.target !is ResumeTarget.Agent }
                    .distinctBy { it.cli to it.session.ifBlank { it.target.toString() } })
            val replies = folders.drop(offset).take(8).map { folder ->
                resumable(ResumeQuery.Here(folder)).thenApply { found -> found.filter { it.folder == folder } }
            }
            return CompletableFuture.allOf(*replies.toTypedArray()).thenCompose {
                replies.forEach { items.addAll(it.join()) }
                batch(offset + replies.size)
            }
        }
        batch(0)
    }
