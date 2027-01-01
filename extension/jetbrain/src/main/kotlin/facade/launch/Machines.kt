package facade.launch

import facade.framework.Failure
import facade.framework.Installation
import facade.framework.Link
import facade.framework.MachineCalls
import facade.framework.MachineState
import facade.framework.Removal
import facade.framework.failure
import facade.shared.Notice
import facade.shared.Notices
import facade.shared.Words
import facade.terminal.CommandTerminal

/** A machine in the list. [signIn] is there while its SSH connection waits for the person. */
internal data class MachineRow(
    val id: String, val name: String, val local: Boolean, val detail: String, val status: String,
    val signIn: List<String>?, val saved: Boolean
)

// JB-28. Both lists use the same snapshot. A peer's own saved routes do not belong to this machine.
internal fun Catalog.machineRows(words: Words): List<MachineRow> {
    val own = machines.find { it.id == local }?.connections.orEmpty()
        .filter { it.initiator == local }.associateBy { it.machine }
    val rows = machines.map { machine ->
        val here = machine.id == local
        val connection = if (here) null else own[machine.id]
        val status = when (machine.state) {
            MachineState.ONLINE -> words.t("Online")
            MachineState.CONNECTING -> words.t("Connecting…")
            MachineState.SLEEPING -> words.t("Sleeping")
            MachineState.DISCONNECTED -> words.t("Disconnected")
            MachineState.SIGN_IN -> words.t("Sign-in required")
            MachineState.UNREACHABLE -> words.t("Unavailable")
        }
        val name = machineName(machine.id, words)
        val detail = if (here) words.t("Local") else connection?.destination.orEmpty().takeUnless { it == name }.orEmpty()
        MachineRow(machine.id, name, here, detail, status, connection?.signIn, connection != null)
    }.toMutableList()
    if (local.isNotBlank() && rows.none { it.local })
        rows.add(MachineRow(local, machineName(local, words), true, words.t("Local"), "", null, false))
    return rows.sortedWith(compareBy({ !it.local }, { it.name.lowercase() }, { it.id }))
}

// PICK-53. The connections of this machine. SSH prompts go to a terminal, never through this class.
internal class Machines(
    private val link: Link<MachineCalls>,
    private val catalog: Catalog,
    private val installation: Installation,
    private val terminal: CommandTerminal,
    private val words: Words,
    private val notices: Notices
) {
    /** The machines as the service last reported them. Later reports change the catalog. */
    fun list(show: (List<MachineRow>) -> Unit) = show(catalog.machineRows(words))

    fun rename(machine: MachineRow, name: String) = link.ask({ it.renameMachine(machine.id, name) }, {
        notices.show(it.told(words, Failure.Action.RENAME, machine.name))
    }, repeat = true) {}

    /** [both] also asks to remove the connection from that machine to this one and its SSH access here. */
    fun remove(machine: MachineRow, both: Boolean) = link.ask({ it.removeMachine(machine.id, both) }, {
        notices.show(it.told(words, Failure.Action.REMOVE, machine.name))
    }) { removed(machine, both, it) }

    // PICK-52. The saved connection is gone. Say what could not be removed with it, because it may still give access.
    private fun removed(machine: MachineRow, both: Boolean, removal: Removal) {
        val (there, key, back, access) = removal
        val name = machine.name
        // JB-34. A partial removal can leave credentials active even though the local connection is gone.
        fun report(title: String, detail: String, log: String, level: Notice.Level = Notice.Level.WARNING) {
            notices.show(Notice(title, words.t("The saved connection was removed. {0}", detail), log, level))
        }
        fun reason(text: String) = text.trimEnd('.', '。', ' ').ifEmpty { words.t("no error details were provided") }
        val answered = there.status in listOf("", "answered")
        if (there.status == "refused") {
            report(words.t("Could not verify settings on {0}", name), words.t("The remote machine rejected this machine’s SSH key."),
                words.t("Removed the connection to {0}. The remote machine rejected this machine’s SSH key, so Facade Code could not verify the remote settings.", name))
        } else if (!answered || key.failed) {
            val problem = there.reason.ifEmpty { key.reason }
            report(words.t("Could not remove the SSH key from {0}", name), words.reason(problem, words.t("The key may still work.")),
                words.t("Removed the connection to {0}. Facade Code could not remove this machine’s SSH key from {0}: {1}. The key may still work.",
                    name, reason(problem)))
        }
        // Without an answer, nothing confirms that the machine removed its connection to this one (SEC-48).
        val silent = both && !answered && there.status != "refused"
        if (silent || back.failed) {
            val problem = if (silent) there.reason else back.reason
            report(words.t("Could not confirm removal of the connection from {0}", name), words.reason(problem),
                words.t("Removed the connection to {0}. Facade Code could not remove the connection from {0} to this machine: {1}.",
                    name, reason(problem)))
        }
        if (access.failed) {
            val command = words.t("Run '{0}' in a terminal.", "facade machine remove --bidirectional ${machine.id}")
            report(words.t("Could not revoke SSH access from {0}", name), words.reason(access.reason, command),
                words.t("{0} {1}", words.t("Removed the connection to {0}. Facade Code could not revoke SSH access from {0} to this machine: {1}.",
                    name, reason(access.reason)), command), Notice.Level.ERROR)
        }
    }

    fun add(arguments: List<String>) = connect(listOf("machine", "add") + arguments.sortedBy { it != "--bidirectional" })
    fun signIn(machine: MachineRow) { machine.signIn?.let(::connect) }

    private fun connect(arguments: List<String>) = terminal.run(words.t("Add Machine"),
        listOf(installation.program.toString()) + arguments, installation::environment, {}) {
        notices.show(it.failure(words).told(words, Failure.Action.OPEN, words.t("Add Machine")))
    }
}
