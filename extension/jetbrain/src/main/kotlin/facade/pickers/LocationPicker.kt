package facade.pickers

import facade.framework.Folder
import facade.launch.MachineRow
import facade.shared.Words
import java.awt.BorderLayout
import java.awt.event.ActionEvent
import javax.swing.AbstractAction
import javax.swing.JComponent
import javax.swing.JPanel
import javax.swing.KeyStroke

// JB-18, JB-28, JB-29. The machine list and remote path share a child window.
// Keep the actual list for Back, including the selected row and scroll position.
internal class LocationPicker(
    val title: String,
    rows: List<MachineRow>,
    preferred: String,
    words: Words,
    private val browse: (JComponent) -> Folder?,
    private val path: (String) -> PickerForm
) {
    val machines: MachinePicker = MachinePicker(title, rows, preferred, words, choose = ::choose)
    val body = JPanel(BorderLayout()).apply {
        add(machines.body)
        getInputMap(JComponent.WHEN_ANCESTOR_OF_FOCUSED_COMPONENT).put(KeyStroke.getKeyStroke("ESCAPE"), "Facade.back")
        actionMap.put("Facade.back", object : AbstractAction() {
            override fun actionPerformed(e: ActionEvent) = back()
        })
    }
    var form: PickerForm? = null
        private set
    var browsing = false
        private set
    var titleHeight = 0
    var changed: () -> Unit = {}
    var accept: (Folder) -> Unit = {}
    var escape: () -> Unit = {}

    private fun choose(machine: MachineRow) {
        if (browsing || form != null) return
        if (machine.local) {
            browsing = true
            val folder = try { browse(machines.list) } finally { browsing = false }
            if (folder == null) machines.list.requestFocusInWindow() else accept(folder)
            return
        }
        val input = path(machine.id)
        input.fit(machines.body.preferredSize.width, titleHeight)
        input.accept = { accept(Folder(machine.id, it)) }
        input.dismiss = ::back
        show(input)
    }

    private fun back() {
        if (browsing) return
        if (form == null) escape() else show(null)
    }

    private fun show(next: PickerForm?) {
        form?.close()
        form = next
        body.removeAll()
        body.add(next?.body ?: machines.body)
        body.revalidate()
        body.repaint()
        changed()
    }

    fun close() { form?.close() }
}
