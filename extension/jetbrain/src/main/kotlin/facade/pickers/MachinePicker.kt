package facade.pickers

import com.intellij.icons.AllIcons
import com.intellij.ui.components.JBList
import com.intellij.ui.components.JBScrollPane
import com.intellij.util.ui.JBUI
import facade.drawing.PathHint
import facade.drawing.PathHover
import facade.drawing.RowAction
import facade.drawing.itemAt
import facade.drawing.pickerRowHeight
import facade.launch.MachineRow
import facade.shared.Words
import java.awt.Dimension
import java.awt.Point
import java.awt.event.KeyAdapter
import java.awt.event.KeyEvent
import java.awt.event.MouseEvent
import javax.swing.JComponent
import javax.swing.JList
import javax.swing.ListSelectionModel
import javax.swing.SwingUtilities

// JB-28. Both machine lists use the same text area. Only management offers More and
// an Add row. New Location accepts a machine immediately.
internal class MachinePicker(
    title: String,
    rows: List<MachineRow>,
    preferred: String,
    private val words: Words,
    private val add: (() -> Unit)? = null,
    private val choose: (MachineRow) -> Unit
) {
    private val rowHeight = pickerRowHeight()
    private val renderer = ChoiceRenderer(rowHeight)
    private var current = rows
    private var deferred: List<MachineRow>? = null

    private fun entries(rows: List<MachineRow>) = buildList {
        for (machine in rows) {
            val icon = if (machine.local) AllIcons.Nodes.Desktop else AllIcons.Webreferences.Server
            add(Choice(machine.id, machine.name, machine.detail, icon, machine.status, more = add != null) {
                choose(machine)
            })
        }
        if (add != null) add(Choice(Unit, words.t("Add Machine...").replace("...", "…"),
            icon = AllIcons.General.Add, divider = true, choose = add))
    }

    private var pressed = -1
    private var closing = -1
    private var menu = -1
    private val pointer = object : PickerHover() {
        override fun highlight(list: JList<*>, index: Int, x: Int) {
            if (menu >= 0) return
            val hot = index >= 0 && RowAction.MACHINE.hit(x, list.width)
            show(index, hot)
        }
    }

    val list: JBList<Choice> = object : JBList<Choice>(entries(rows)) {
        override fun itemToText(index: Int, value: Choice) = listOf(value.title, value.detail, value.trailing)
            .filter(String::isNotBlank).joinToString(" ")

        override fun processMouseMotionEvent(event: MouseEvent) {
            // JB-131. This list handles its own events to keep Enter on the keyboard selection.
            if (event.id == MouseEvent.MOUSE_MOVED && menu < 0) {
                pointer.mouseMoved(event)
                nameHover.mouseMoved(event)
            } else nameHover.hide()
        }

        // JB-23, JB-28. Closing a menu is one click. A press on the same row must not
        // reach the release handler as a second request to open it.
        override fun processMouseEvent(event: MouseEvent) {
            if (event.id == MouseEvent.MOUSE_EXITED || event.id == MouseEvent.MOUSE_PRESSED) nameHover.hide()
            val index = itemAt(event.point, rowHeight)
            when (event.id) {
                MouseEvent.MOUSE_ENTERED -> if (menu < 0) pointer.mouseEntered(event)
                MouseEvent.MOUSE_EXITED -> if (menu < 0 && !this@MachinePicker.renderer.keyboard) pointer.leave(this)
                MouseEvent.MOUSE_PRESSED -> {
                    pressed = -1
                    if (!SwingUtilities.isLeftMouseButton(event) || event.isPopupTrigger || event.isControlDown) return
                    if (index < 0 || index == closing || index == menu) return
                    pointer.move(this, event.point)
                    selectedIndex = index
                    pressed = index
                }
                MouseEvent.MOUSE_RELEASED -> {
                    val start = pressed
                    pressed = -1
                    if (start >= 0 && start == index && SwingUtilities.isLeftMouseButton(event) &&
                        !event.isPopupTrigger && !event.isControlDown) selectedValue?.choose?.invoke()
                }
            }
        }
    }
    private val nameHover = PathHover(list, target = ::nameHint)

    fun nameHint(point: Point): PathHint? {
        if (menu >= 0) return null
        val index = list.itemAt(point, rowHeight)
        if (index !in current.indices) return null
        return renderer.machineHint(list, list.model.getElementAt(index), point.x)
    }

    val body = JBScrollPane(list).apply {
        pickerSurface(top = 4, action = if (add != null) RowAction.MACHINE else null)
    }

    init {
        list.apply {
            background = JBUI.CurrentTheme.Popup.BACKGROUND
            border = JBUI.Borders.empty()
            setExpandableItemsEnabled(false)
            selectionMode = ListSelectionModel.SINGLE_SELECTION
            cellRenderer = renderer
            fixedCellWidth = 1
            visibleRowCount = model.size.coerceIn(1, 10)
            selectedIndex = rows.indexOfFirst { it.id == preferred }.coerceAtLeast(0)
            accessibleContext.accessibleName = title
            addKeyListener(object : KeyAdapter() {
                override fun keyPressed(e: KeyEvent) {
                    if (menu >= 0) return
                    nameHover.hide()
                    pointer.leave(list)
                    show(-1, keyboard = true)
                }
            })
            addHierarchyListener { if (!isShowing && menu < 0 && !this@MachinePicker.renderer.keyboard) pointer.leave(list) }
            bindKey("ENTER") { selectedValue?.choose?.invoke() }
            if (add != null) MenuKeys(this) { selectedValue?.takeIf { it.more }?.choose?.invoke() }
        }
    }

    // JB-27, JB-28. Include the divider above Add Machine when it fits as the last choice.
    fun fit(frame: Dimension) {
        val limit = pickerLimits(frame, child = add == null)
        val padding = body.insets.top + body.insets.bottom
        val height = pickerRowsHeight(limit.height - padding, list.model.size, rowHeight) { index ->
            list.model.getElementAt(index).headerHeight(null, rowHeight)
        }
        body.preferredSize = Dimension(limit.width, height + padding)
    }

    // JB-28. A rename can change the sort order. Hold the menu anchor through a refresh
    // and never deliver a pending mouse release to a different machine.
    fun update(rows: List<MachineRow>) {
        if (menu >= 0) {
            deferred = rows
            return
        }
        if (rows == current) return
        val selected = list.selectedValue?.id
        val index = list.selectedIndex.coerceAtLeast(0)
        current = rows
        pressed = -1
        list.setListData(entries(rows).toTypedArray())
        val found = (0 until list.model.size).firstOrNull { list.model.getElementAt(it).id == selected }
        list.selectedIndex = found ?: minOf(index, rows.lastIndex.coerceAtLeast(0))
        reveal()
        pointer.refresh(list)
    }

    // JB-13, JB-16, JB-28. Merely passing over a machine must not retarget Enter.
    private fun show(index: Int, hot: Boolean = false, keyboard: Boolean = false) {
        if (renderer.hovered == index && renderer.overButton == hot && renderer.keyboard == keyboard) return
        renderer.hovered = index
        renderer.overButton = hot
        renderer.keyboard = keyboard
        list.repaint()
    }

    fun reveal() {
        if (list.selectedIndex >= 0) list.ensureIndexIsVisible(list.selectedIndex)
    }

    /** Opens the actions of the selected machine below its button. [show] places them beside the list. */
    fun menu(show: (JComponent, Point, () -> Unit) -> Unit) {
        val bounds = list.getCellBounds(list.selectedIndex, list.selectedIndex) ?: return
        val keyboard = renderer.keyboard
        menu = list.selectedIndex
        nameHover.hide()
        pointer.leave(list)
        show(menu, hot = true)
        show(list, Point(bounds.x + RowAction.MACHINE.end(bounds.width), bounds.y + bounds.height)) {
            closing = menu
            menu = -1
            deferred?.let(::update)
            deferred = null
            SwingUtilities.invokeLater {
                closing = -1
                if (menu < 0 && list.isShowing) {
                    if (keyboard) show(-1, keyboard = true)
                    else list.mousePosition?.let { pointer.move(list, it) } ?: pointer.leave(list)
                }
            }
        }
    }
}
