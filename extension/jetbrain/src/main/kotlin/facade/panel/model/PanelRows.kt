package facade.panel.model

import facade.framework.AgentRun
import facade.framework.AgentState
import facade.framework.Fault
import facade.launch.LocationLabel
import facade.shared.Words
import java.time.Instant

// JB-9. The declaration order also defines priority for a folded group and the stripe.
internal enum class Alert { NONE, ATTENTION, ERROR }

// JB-5, JB-9. The folded heading's accessible name and the stripe use the same snapshot.
internal sealed interface PanelRow {
    val key: String
    val group: String
    /** Whether the panel would draw [other] the same. */
    fun looksLike(other: PanelRow) = this == other
    fun label(words: Words, cliName: (String) -> String = words::cliName): String
}

internal data class Heading(
    override val key: String, val name: String, val alert: Alert, val folded: Boolean = false
) : PanelRow {
    override val group get() = key
    fun title(words: Words) = if (key == PINNED) words.t("Pinned") else name
    override fun label(words: Words, cliName: (String) -> String) = title(words) + when {
        !folded || alert == Alert.NONE -> ""
        alert == Alert.ERROR -> " · " + words.t("Error")
        else -> " · " + words.t("Action required")
    }

    companion object {
        const val PINNED = "pinned"
    }
}

internal data class AgentRow(
    val run: AgentRun, override val group: String, val name: String, val tag: String,
    val cli: String, val icon: String, val address: String, val path: String, val session: String,
    val task: String, val state: AgentState, val detail: String, val fault: Fault, val offline: Boolean,
    val location: LocationLabel, val marker: Marker? = null
) : PanelRow {
    // JB-53. Only Pins sharing a short ID and a name need a shorter form of the address.
    data class Marker(val text: String, val minimum: String)

    override val key get() = run.key

    // JB-5, JB-8. A title is visible only when it supplies the fallback task.
    override fun looksLike(other: PanelRow) = other is AgentRow && this == other.copy(session = session)

    // JB-9. One source for the row's dot, the folded label and the tool window button's summary.
    val alert = when {
        offline -> Alert.NONE
        state == AgentState.ERROR -> Alert.ERROR
        state == AgentState.WAITING -> Alert.ATTENTION
        else -> Alert.NONE
    }

    // JB-8. Status can change independently of the last human or agent input.
    fun status(words: Words): String = when {
        offline -> words.t("Reconnecting…")
        state == AgentState.WAITING -> if (detail.isBlank()) words.t("Action required: Check the terminal")
            else words.t("Action required: {0}", detail)
        state == AgentState.ERROR -> if (detail.isNotBlank()) words.t("Error: {0}", detail) else words.t(when (fault) {
            Fault.TOOLS_DISCONNECTED -> "Error: Facade tools disconnected"
            Fault.TOOLS_UNAVAILABLE -> "Error: Facade tools unavailable"
            Fault.NOT_READY -> "Error: Startup timed out"
            Fault.OTHER -> "Error: Check the terminal"
        })
        state == AgentState.STARTING -> words.t("Starting")
        state == AgentState.WORKING -> words.t("Working")
        state == AgentState.IDLE -> words.t("Idle")
        state == AgentState.DONE -> words.t("New response")
        else -> words.t("Unknown")
    }

    // JB-54. The action menu and CLI artwork may both be hidden or customized.
    override fun label(words: Words, cliName: (String) -> String) = listOf(
        name, address, if (group == Heading.PINNED) words.t("Pinned") else "", cliName(cli), task, status(words)
    ).filter(String::isNotBlank).distinct().joinToString(" · ")

    fun details(words: Words): List<Detail> = buildList {
        if (session.isNotBlank()) add(Detail("talk", session, words.t("Session: {0}", session)))
        if (address.isNotBlank()) add(Detail("tag", address, words.t("Agent reference: {0}", address)))
        words.ago(run.started).takeIf { it.isNotBlank() }?.let {
            val text = words.t("Started {0}", it)
            add(Detail("clock", text, text))
        }
        if (path.isNotBlank()) add(Detail(location.icon, location.name, words.t("Path: {0}", path), location.context, path))
    }
}

internal data class Detail(
    val icon: String, val text: String, val label: String, val context: String = "", val path: String = ""
)

internal data class Section(val heading: Heading, val members: List<AgentRow>)
internal data class PanelState(
    val groups: List<Section>, val hidden: Int, val online: Boolean,
    val problem: String = "", val folded: Set<String> = emptySet()
) {
    // JB-9, VIEW-5. Groups already include each Pin once. Folding only changes rows().
    val alert = groups.maxOfOrNull { it.heading.alert } ?: Alert.NONE
    val alertCount = groups.sumOf { group -> group.members.count { it.alert != Alert.NONE } }

    fun rows(folded: Set<String> = this.folded): List<PanelRow> = buildList {
        for ((head, members) in groups) {
            val closed = head.key in folded
            add(head.copy(folded = closed))
            if (!closed) addAll(members)
        }
    }

    // JB-37. A connection state is independent of how many agents the last snapshot contained.
    fun connectionMessage(words: Words, reconnecting: Boolean, request: String = "", timeout: String = ""): String? {
        if (online) return null
        val progress = if (reconnecting) words.t("Reconnecting…") else words.t("Connecting…")
        val reason = problem.trim().takeIf(String::isNotEmpty)?.let { words.t("Error: {0}", it) }
        val action = when {
            timeout.isNotEmpty() -> words.t("Facade Code did not respond within {0} seconds", timeout)
            request.isNotEmpty() -> words.command(request).removeSuffix("...").removeSuffix("…") + " · " + progress
            else -> return reason ?: progress
        }
        return listOfNotNull(action, reason).joinToString("\n")
    }

    // JB-85. A filter can hide every running agent. Never suggest that these runs ended.
    fun emptyMessage(words: Words): String? = when {
        groups.isNotEmpty() || !online -> null
        hidden == 0 -> words.t("No agents are running. Start a new agent or resume a previous session.")
        hidden == 1 -> words.t("Your current filter hides the only running agent. Select Show All Agents to see it.")
        else -> words.t("Your current filter hides all {0} running agents. Select Show All Agents to see them.", hidden.toString())
    }
}

// PICK-35. Keep relative times in the same language as the card's details.
internal fun Words.ago(value: String, compact: Boolean = false): String {
    val at = runCatching { Instant.parse(value) }.getOrNull() ?: return ""
    val elapsed = (Instant.now().epochSecond - at.epochSecond).coerceAtLeast(0)
    if (elapsed < 30) return t("just now")
    val (seconds, unit) = when {
        elapsed < 60 -> 1 to "second"
        elapsed < 3600 -> 60 to "minute"
        elapsed < 86400 -> 3600 to "hour"
        elapsed < 604800 -> 86400 to "day"
        elapsed < 2592000 -> 604800 to "week"
        elapsed < 31536000 -> 2592000 to "month"
        else -> 31536000 to "year"
    }
    val count = elapsed / seconds
    // JB-15. Keep the task readable in a single line. Details retain the full phrase.
    if (compact) {
        val suffix = if (unit == "month") "mo" else unit.take(1)
        return t("{0}$suffix", count.toString())
    }
    val plural = if (count == 1L) unit else unit + "s"
    return t("{0} $plural ago", count.toString())
}
