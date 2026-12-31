package facade.panel

import com.intellij.openapi.Disposable
import com.intellij.openapi.ui.popup.JBPopup
import com.intellij.openapi.ui.popup.JBPopupFactory
import com.intellij.openapi.ui.popup.JBPopupListener
import com.intellij.openapi.ui.popup.LightweightWindowEvent
import com.intellij.openapi.util.Disposer
import com.intellij.openapi.util.SystemInfo
import com.intellij.ui.awt.RelativePoint
import com.intellij.ui.components.JBList
import com.intellij.ui.components.JBScrollPane
import com.intellij.util.ui.JBUI
import com.intellij.util.ui.UIUtil
import com.intellij.util.ui.accessibility.AccessibleAnnouncerUtil
import facade.drawing.LIST_BOTTOM
import facade.drawing.RowAction
import facade.drawing.matchSurface
import facade.drawing.px
import facade.panel.model.AgentRow
import facade.panel.model.Heading
import facade.panel.model.PanelRow
import facade.panel.model.PanelState
import facade.pickers.MenuKeys
import facade.shared.Words
import facade.terminal.WorkingLight
import java.awt.BorderLayout
import java.awt.CardLayout
import java.awt.Component
import java.awt.Dimension
import java.awt.GridLayout
import java.awt.Point
import java.awt.event.ActionEvent
import java.awt.event.ComponentAdapter
import java.awt.event.ComponentEvent
import java.awt.event.FocusAdapter
import java.awt.event.FocusEvent
import java.awt.event.KeyEvent
import java.awt.event.MouseEvent
import java.util.concurrent.TimeUnit
import javax.accessibility.AccessibleContext
import javax.swing.AbstractAction
import javax.swing.AbstractListModel
import javax.swing.JButton
import javax.swing.JComponent
import javax.swing.JPanel
import javax.swing.KeyStroke
import javax.swing.ListSelectionModel
import javax.swing.SwingUtilities
import javax.swing.Timer

// JB-8. Decide the side before the first visible frame. The gap is the same on either side.
internal fun detailY(top: Int, rowHeight: Int, cardHeight: Int, panelHeight: Int, gap: Int): Int {
    val below = top + rowHeight + gap
    val above = top - cardHeight - gap
    return if (below + cardHeight > panelHeight && above >= 0) above else below
}

// JB-5. Notify Swing only about rows whose content or position changed.
internal class Rows : AbstractListModel<PanelRow>() {
    var entries = emptyList<PanelRow>()
        private set
    override fun getSize() = entries.size
    override fun getElementAt(index: Int) = entries[index]

    fun replace(next: List<PanelRow>) {
        val old = entries
        entries = next
        val common = minOf(old.size, next.size)
        val first = (0 until common).firstOrNull { !old[it].looksLike(next[it]) }
        if (first != null) {
            val last = (common - 1 downTo first).first { !old[it].looksLike(next[it]) }
            fireContentsChanged(this, first, last)
        }
        if (next.size > common) fireIntervalAdded(this, common, next.lastIndex)
        if (old.size > common) fireIntervalRemoved(this, common, old.lastIndex)
    }
}

/** What the panel's rows and buttons ask for. A row names what the person saw, which can have changed since. */
internal interface PanelActions {
    fun activate(row: AgentRow)
    fun menu(row: PanelRow, anchor: Point)
    fun rename(row: AgentRow)
    fun closePicker()
    fun saveFolded(keys: Set<String>): Boolean
    fun showAll()
    fun execute(command: String, button: Component? = null)
}

// JB-37. Check an absolute deadline when consuming a request as well as when the timer fires.
// The event thread may be busy when the service deadline passes.
internal class CommandWait(private val now: () -> Long = System::nanoTime) {
    private var started = 0L
    var command = ""
        private set
    val expired get() = command.isNotEmpty() && now() - started >= TimeUnit.SECONDS.toNanos(SECONDS.toLong())

    fun replace(name: String) {
        started = now()
        command = name
    }

    fun take(): String? {
        val result = command.takeIf { it.isNotEmpty() && !expired }
        command = ""
        return result
    }

    companion object { const val SECONDS = 30 }
}

internal class Panel(
    parent: Disposable, private val words: Words, light: WorkingLight,
    private val activityChanged: () -> Unit = {}
) {
    /** Set once, before the panel is shown. */
    lateinit var actions: PanelActions
    private val waiting = CommandWait()
    private val expiry = Timer(CommandWait.SECONDS * 1000) { messages() }.apply { isRepeats = false }
    private var received = false
    private val connection = wrapped().apply {
        isFocusable = false
        border = JBUI.Borders.empty(6, 10, 8, 10)
        isVisible = false
    }
    var state = PanelState(emptyList(), 0, false)
        private set
    private val rows = Rows()
    private val renderer = PanelRenderer(words, light)
    private val layout = CardLayout()
    val component = JPanel(layout).apply { minimumSize = Dimension(0, 0) }
    private val empty = EmptyPanel(words) { actions }
    private var pressed: String? = null
    private var onButton = false
    private var closingMenu: String? = null
    private var popup: JBPopup? = null
    private var detailId: String? = null
    private var detailText: DetailFacts? = null
    private var detailSource: (() -> AgentRow?)? = null
    private val clock = Timer(1000) { refreshDetails(timeOnly = true) }

    val list: JBList<PanelRow> = object : JBList<PanelRow>(rows) {
        // JB-5, JB-13. The list stays alive across IDE zoom changes. Refresh the row
        // height with the icons so the action retains its vertical clearance.
        override fun updateUI() {
            super.updateUI()
            fixedCellHeight = px(26)
        }

        override fun getScrollableTracksViewportWidth() = true
        override fun itemToText(index: Int, value: PanelRow) = renderer.label(value)
        // JB-8. Keep the complete label for accessibility without showing a floating copy.
        override fun getToolTipText(event: MouseEvent): String? = null

        // JB-23. Some mouse drivers send a macOS Ctrl-click without setting the popup trigger.
        private fun primary(event: MouseEvent) =
            UIUtil.isActionClick(event, event.id, true) && !(SystemInfo.isMac && event.isControlDown)

        // JB-11. A click on the menu must not take editor focus or change the selected terminal.
        override fun processMouseEvent(event: MouseEvent) {
            when (event.id) {
                MouseEvent.MOUSE_ENTERED -> hover(event.point)
                MouseEvent.MOUSE_EXITED -> hover(null)
                MouseEvent.MOUSE_PRESSED -> {
                    if (!primary(event)) return
                    pressed = null
                    val item = at(event.point) ?: return
                    this@Panel.renderer.keyboard = false
                    hover(event.point)
                    onButton = RowAction.PANEL.hit(event.x, width)
                    // JB-23. A popup can cancel before its outside press reaches this list.
                    // Match that very press, never a timeout or an unrelated second click.
                    if (onButton && (closingMenu == item.key || this@Panel.renderer.menu == item.key)) {
                        closingMenu = null
                        actions.closePicker()
                        return
                    }
                    pressed = item.key
                    return
                }
                MouseEvent.MOUSE_RELEASED -> {
                    if (!primary(event)) return
                    val key = pressed ?: return
                    pressed = null
                    hover(event.point)
                    val item = at(event.point) ?: return
                    if (item.key != key) return
                    if (onButton != RowAction.PANEL.hit(event.x, width)) return
                    if (onButton) showMenu(item)
                    else {
                        selectedIndex = locationToIndex(event.point)
                        if (item is Heading) requestFocusInWindow()
                        activate(item)
                    }
                    return
                }
                MouseEvent.MOUSE_CLICKED -> return
            }
            super.processMouseEvent(event)
        }
        override fun processKeyEvent(event: KeyEvent) {
            if (event.id == KeyEvent.KEY_PRESSED) {
                this@Panel.renderer.keyboard = true
                hover(null)
                repaint()
            }
            super.processKeyEvent(event)
        }
        override fun processMouseMotionEvent(event: MouseEvent) {
            hover(event.point)
            if (event.id == MouseEvent.MOUSE_DRAGGED) return
            super.processMouseMotionEvent(event)
        }
    }

    private val scroll = JBScrollPane(list).apply {
        border = JBUI.Borders.empty()
        matchSurface(UIUtil.getPanelBackground(), RowAction.PANEL)
    }

    init {
        list.apply {
            disableEmptyText()
            addFocusListener(object : FocusAdapter() {
                override fun focusGained(e: FocusEvent) {
                    if (e.cause.name.startsWith("TRAVERSAL")) this@Panel.renderer.keyboard = true
                }
            })
            setExpandableItemsEnabled(false)
            selectionMode = ListSelectionModel.SINGLE_SELECTION
            cellRenderer = this@Panel.renderer
            fixedCellWidth = 1
            border = JBUI.Borders.empty(1, 0, LIST_BOTTOM, 0)
            background = UIUtil.getPanelBackground()
            foreground = UIUtil.getLabelForeground()
            accessibleContext.accessibleName = words.t("Agents")
        }
        Disposer.register(parent, Disposable {
            takeWaiting()
            popup?.cancel()
            clock.stop()
        })
        component.addComponentListener(object : ComponentAdapter() {
            override fun componentResized(e: ComponentEvent) { refreshDetails() }
            override fun componentHidden(e: ComponentEvent) { popup?.cancel() }
        })
        scroll.viewport.addChangeListener {
            if (renderer.hover != null) syncHover()
            if (popup != null) positionDetails()
        }
        component.add(JPanel(BorderLayout()).apply {
            add(scroll, BorderLayout.CENTER)
            add(connection, BorderLayout.SOUTH)
        }, "rows")
        component.add(empty, "empty")
        component.addHierarchyListener {
            if (!component.isShowing && waiting.command.isNotEmpty()) {
                takeWaiting()
                messages()
            }
        }
        messages()
        bind("ENTER", "SPACE") { activate(it) }
        bind("F2") { if (it is AgentRow) actions.rename(it) }
        MenuKeys(list) { list.selectedValue?.let(::showMenu) }
        bind("LEFT") { row ->
            if (row is Heading) toggle(row, true)
            else select(rows.entries.indexOfFirst { it.key == row.group })
        }
        bind("RIGHT") { row ->
            if (row is Heading) {
                if (row.folded) toggle(row, false) else select(list.selectedIndex + 1)
            }
        }
    }

    private fun bind(vararg keys: String, task: (PanelRow) -> Unit) {
        val name = "Facade." + keys.first()
        for (key in keys) list.inputMap.put(KeyStroke.getKeyStroke(key), name)
        list.actionMap.put(name, object : AbstractAction() {
            override fun actionPerformed(event: ActionEvent) { list.selectedValue?.let(task) }
        })
    }

    private fun select(index: Int) {
        if (index in rows.entries.indices) {
            list.selectedIndex = index
            list.ensureIndexIsVisible(index)
        }
    }

    private fun at(point: Point): PanelRow? {
        val index = list.locationToIndex(point)
        return if (index >= 0 && list.getCellBounds(index, index)?.contains(point) == true)
            rows.entries.getOrNull(index) else null
    }

    private fun hover(point: Point?) {
        val key = point?.let(::at)?.key
        val button = point != null && RowAction.PANEL.hit(point.x, list.width)
        if (renderer.hover != key || renderer.overButton != button) {
            renderer.hover = key
            renderer.overButton = button
            list.repaint()
        }
    }

    // JB-13. A native popup can consume the pointer's exit and move events.
    private fun syncHover() {
        hover(if (list.isShowing) list.mousePosition else null)
    }

    // JB-24. Count the row while a tab is opening or a menu hands it to a name field or details.
    val hasActiveRow get() = renderer.activeId != null || renderer.menu != null || renderer.held != null

    // JB-14. A tab switch is independent of the coalesced roster updates and keyboard cursor.
    fun highlight(id: String?) {
        if (renderer.activeId == id) return
        renderer.activeId = id
        activityChanged()
        list.repaint()
    }

    private fun activate(row: PanelRow) {
        when (row) {
            is Heading -> toggle(row, !row.folded)
            is AgentRow -> actions.activate(row)
        }
    }

    private fun toggle(row: Heading, close: Boolean) {
        if (close == row.folded) return
        val keys = if (close) state.folded + row.key else state.folded - row.key
        if (actions.saveFolded(keys)) show(state.copy(folded = keys))
    }

    private fun anchor(row: PanelRow): Point {
        val index = rows.entries.indexOf(row)
        val bounds = list.getCellBounds(index, index) ?: return Point()
        return SwingUtilities.convertPoint(list, RowAction.PANEL.left(list.width), bounds.y + bounds.height, component)
    }

    private fun showMenu(row: PanelRow) {
        val point = anchor(row)
        actions.closePicker()
        renderer.menu = row.key
        activityChanged()
        list.repaint()
        actions.menu(row, point)
    }

    fun menuClosed() {
        // JB-23. IntelliJ dismisses the popup in its event dispatcher, before the button
        // receives the outside press. Keep the key only through this dispatch.
        val key = renderer.menu
        closingMenu = key
        SwingUtilities.invokeLater { if (closingMenu == key) closingMenu = null }
        renderer.menu = null
        restoreHover()
    }

    /** JB-13. Keeps a row highlighted while a popup belongs to it. The returned function releases the row. */
    fun hold(key: String): () -> Unit {
        renderer.held = key
        activityChanged()
        list.repaint()
        return {
            if (renderer.held == key) {
                renderer.held = null
                restoreHover()
            }
        }
    }

    // JB-13. After a key the highlight belongs to the current row, wherever the pointer rests.
    private fun restoreHover() {
        activityChanged()
        if (!renderer.keyboard) syncHover()
        list.repaint()
    }

    // JB-37. The status owns the last command only until a snapshot, dismissal or timeout.
    fun waitFor(command: String) {
        waiting.replace(command)
        expiry.restart()
        messages()
    }

    fun takeWaiting(): String? {
        expiry.stop()
        return waiting.take()
    }

    private fun messages() {
        val timeout = if (waiting.expired) CommandWait.SECONDS.toString() else ""
        val status = state.connectionMessage(words, received, waiting.command, timeout)
        val message = if (state.groups.isEmpty()) status ?: state.emptyMessage(words) else null
        if (message != null) empty.update(message, state.hidden > 0, state.online)
        val footer = if (message == null) status.orEmpty() else ""
        if (connection.text != footer) connection.text = footer
        connection.isVisible = footer.isNotEmpty()
        layout.show(component, if (message != null) "empty" else "rows")
    }

    // JB-11. Selection follows the same identity. Only keyboard navigation scrolls to the cursor.
    fun show(next: PanelState) {
        state = next
        val before = list.selectedIndex
        val key = list.selectedValue?.key
        val position = scroll.viewport.viewPosition
        val contents = next.rows()
        val hovered = renderer.hover?.let { key -> rows.entries.indexOfFirst { it.key == key } }
        val previous = rows.entries
        rows.replace(contents)
        if (contents.isNotEmpty()) {
            val active = contents.indexOfFirst { it is AgentRow && it.key == renderer.activeId }
            val current = contents.indexOfFirst { it.key == key }
            // JB-50. A row lends focus to its popup. Keep the keyboard on that row
            // even when the editor and the list point at different agents.
            val ownsFocus = list.hasFocus() || renderer.menu != null || renderer.held != null
            list.selectedIndex = when {
                !ownsFocus && active >= 0 -> active
                current >= 0 -> current
                else -> before.coerceIn(0, contents.lastIndex)
            }
            scroll.viewport.viewPosition = position
        }
        if (next.online) received = true
        messages()
        if (hovered != null && contents.getOrNull(hovered)?.key != renderer.hover) syncHover()
        refreshDetails()
        announceChanges(previous, contents)
    }

    // JB-55. Compare runs, not indices. Moving a row or updating its task is silent.
    private fun announceChanges(previous: List<PanelRow>, contents: List<PanelRow>) {
        if (previous.isEmpty() || previous == contents) return
        val before = previous.filterIsInstance<AgentRow>().associateBy { it.run }
        for (row in contents) {
            if (row !is AgentRow) continue
            val was = before[row.run] ?: continue
            if (was == row) continue
            val status = row.status(words)
            if (status == was.status(words)) continue
            val message = words.t("{0} · {1}", row.name.ifBlank { row.address }, status)
            if (list.isShowing && AccessibleAnnouncerUtil.isAnnouncingAvailable()) {
                AccessibleAnnouncerUtil.announce(list, message, false)
            } else {
                list.accessibleContext.firePropertyChange(AccessibleContext.ACCESSIBLE_VISIBLE_DATA_PROPERTY, null, message)
            }
        }
    }

    private fun detailWidth() = if (detailId == null) px(400)
        else (component.width - px(10)).coerceIn(px(180), px(500))

    // JB-8. A clock tick can change a word without changing the card's bounds.
    private fun refreshDetails(timeOnly: Boolean = false) {
        val open = popup ?: return
        val facts = detailText ?: return
        val row = detailSource?.invoke() ?: return open.cancel()
        val before = facts.popupSize
        facts.update(row.details(words), detailWidth())
        if (before != facts.popupSize && open.isVisible) open.setSize(facts.popupSize)
        else if (timeOnly) return
        positionDetails()
    }

    private fun detailOrigin(id: String, height: Int): Point? {
        val index = rows.entries.indexOfFirst { it.key == id }
        val bounds = if (index >= 0) list.getCellBounds(index, index) else null
        if (bounds == null || !list.isShowing || !list.visibleRect.intersects(bounds)) return null
        val point = SwingUtilities.convertPoint(list, px(5), bounds.y, component)
        point.y = detailY(point.y, bounds.height, height, component.height, px(5))
        return point
    }

    private fun positionDetails() {
        val open = popup?.takeIf { it.isVisible } ?: return
        // Measure as on opening. The window adds its border, which could move a card that just fits to the other side.
        val height = detailText?.popupSize?.height ?: return
        val point = detailOrigin(detailId ?: return, height) ?: return open.cancel()
        SwingUtilities.convertPointToScreen(point, component)
        if (open.locationOnScreen != point) open.setLocation(point)
    }

    fun details(id: String, editor: JComponent?, lookup: () -> AgentRow?) {
        val row = lookup() ?: return
        popup?.cancel()
        // JB-8, JB-38. A hidden row has no anchor. Keep its filter, scroll position and fold intact.
        val anchored = detailOrigin(id, 0) != null
        val owner = editor?.takeIf { it.isShowing } ?: component.rootPane
        if (!anchored && owner?.isShowing != true) return
        detailId = if (anchored) id else null
        val detailText = DetailFacts()
        detailText.update(row.details(words), detailWidth())
        val point = if (anchored) detailOrigin(id, detailText.popupSize.height) else null
        this.detailText = detailText
        detailSource = lookup
        val release = hold(id)
        val pane = JBScrollPane(detailText).apply {
            border = JBUI.Borders.empty()
            matchSurface(detailText.background)
            preferredSize = detailText.popupSize
            isFocusable = true
        }
        val next = JBPopupFactory.getInstance().createComponentPopupBuilder(pane, pane)
            .setRequestFocus(true).setCancelKeyEnabled(true).setCancelOnClickOutside(true).createPopup()
        next.addListener(object : JBPopupListener {
            override fun onClosed(event: LightweightWindowEvent) {
                if (popup === next) {
                    detailId = null
                    detailSource = null
                    this@Panel.detailText = null
                    release()
                    popup = null
                    clock.stop()
                }
            }
        })
        popup = next
        if (point == null) next.showInCenterOf(requireNotNull(owner))
        else next.show(RelativePoint(component, point))
        if (popup === next) clock.start()
    }
}

private class EmptyPanel(private val words: Words, private val actions: () -> PanelActions) : JPanel(BorderLayout()) {
    private val explanation = wrapped().apply { isFocusable = false }
    private var filtered = false
    // JB-85. Use the theme's primary style without claiming Enter from the IDE's root pane.
    private val primary = object : JButton() {
        override fun isDefaultButton() = true
    }.apply {
        addActionListener { if (filtered) actions().showAll() else actions().execute("newAgent", this) }
    }
    private val secondary = JButton().apply {
        addActionListener { actions().execute(if (filtered) "newAgent" else "resumeAgent", this) }
    }

    private val buttons = JPanel(GridLayout(2, 1, 0, px(4))).apply { add(primary); add(secondary) }

    init {
        val column = JPanel(BorderLayout(0, px(12))).apply {
            add(explanation, BorderLayout.CENTER)
            add(buttons, BorderLayout.SOUTH)
        }
        border = JBUI.Borders.empty(18, 16)
        add(column, BorderLayout.NORTH)
    }

    fun update(message: String, hidden: Boolean, online: Boolean) {
        // JB-85, JB-37. The header already has all actions. Only a snapshot can explain an empty list.
        buttons.isVisible = online
        if (explanation.text == message && hidden == filtered) return
        filtered = hidden
        explanation.text = message
        primary.text = words.t(if (hidden) "Show All Agents" else "New Agent")
        secondary.text = words.t(if (hidden) "New Agent" else "Resume Agent")
    }
}
