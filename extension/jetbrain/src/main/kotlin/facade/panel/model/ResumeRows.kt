package facade.panel.model

import facade.framework.ResumeCandidate
import facade.framework.ResumeTarget
import facade.launch.Catalog
import facade.shared.Words

/** A record that can be resumed. No two rows read the same (JB-15). */
internal data class ResumeRow(
    val candidate: ResumeCandidate, val title: String, val detail: String, val time: String,
    val search: String, val group: String
)

internal fun resumeRows(
    items: List<ResumeCandidate>, catalog: Catalog, words: Words, cliName: (String) -> String = words::cliName
): List<ResumeRow> {
    fun group(item: ResumeCandidate) = if (item.target is ResumeTarget.Session) null else item.folder.machine
    val names = items.groupingBy { group(it) to it.name }.eachCount()
    val whitespace = Regex("\\s+")
    val rows = items.map { item ->
        val machine = catalog.machineName(item.folder.machine, words)
        val session = item.title.replace(whitespace, " ")
        // JB-57. A saved session may have no Facade reference. Never invent one.
        val ref = item.agent ?: (item.target as? ResumeTarget.Agent)?.ref
        val id = ref?.agent.orEmpty()
        val address = ref?.let { "$id@${catalog.machineName(it.machine, words)}" }.orEmpty()
        val title = when {
            item.name.isBlank() -> session.ifBlank { item.cli }
            names[group(item) to item.name] == 1 -> item.name
            else -> listOf(item.name, id).filter { it.isNotBlank() }.joinToString(" · ")
        }
        val heading = if (item.target is ResumeTarget.Session) words.t("Saved CLI Sessions")
            else catalog.machineCaption(item.folder.machine, words)
        ResumeRow(item, title, when {
            item.target is ResumeTarget.Session -> ""
            session.isNotBlank() && session != title -> session
            else -> item.folder.name
        },
            words.ago(item.at, compact = true),
            listOf(item.folder.path, machine, item.session, session, item.summary, item.cli, cliName(item.cli),
                address, ref?.key.orEmpty()).joinToString(" "), heading)
    }

    // Two sessions can share their title, folder name and even their age. Add the first fact that tells
    // them apart, so that a person who cannot hover can still choose.
    val facts = listOf<(ResumeRow) -> String>(
        { it.candidate.folder.name.takeUnless { name -> name in it.detail }.orEmpty() },
        { catalog.place(it.candidate.folder).context },
        { it.candidate.session.take(8) },
        { it.candidate.session },
        { it.candidate.cli }
    )
    var current = rows
    for (fact in facts) {
        // Compare each group once. Large imports can have hundreds of sessions with the same title.
        val alike = current.groupBy { Triple(it.group, it.title, it.detail) }.filterValues { it.size > 1 }
        if (alike.isEmpty()) break
        val distinct = alike.filterValues { peers -> peers.mapTo(hashSetOf(), fact).size > 1 }
        if (distinct.isEmpty()) continue
        current = current.map { row ->
            if (Triple(row.group, row.title, row.detail) !in distinct) return@map row
            val value = fact(row)
            if (value.isBlank()) row else row.copy(detail = listOf(row.detail, value).filter(String::isNotBlank).joinToString(" · "))
        }
    }
    // JB-15. The input is newest first. A stable sort preserves that order within each source.
    return current.sortedWith(compareBy({ it.candidate.target is ResumeTarget.Session },
        { it.candidate.folder.machine != catalog.local }, { it.group.lowercase() }, { it.candidate.folder.machine }))
}
