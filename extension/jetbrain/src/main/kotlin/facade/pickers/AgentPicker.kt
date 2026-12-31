package facade.pickers

import com.intellij.CommonBundle
import com.intellij.icons.AllIcons
import com.intellij.openapi.actionSystem.AnActionEvent
import com.intellij.openapi.actionSystem.CustomShortcutSet
import com.intellij.openapi.project.DumbAwareAction
import com.intellij.openapi.ui.popup.JBPopup
import com.intellij.ui.AnimatedIcon
import com.intellij.ui.DocumentAdapter
import com.intellij.ui.SimpleTextAttributes
import com.intellij.ui.components.JBList
import com.intellij.ui.components.JBScrollPane
import com.intellij.ui.components.TextComponentEmptyText
import com.intellij.ui.components.fields.ExtendableTextComponent.Extension
import com.intellij.ui.components.fields.ExtendableTextField
import com.intellij.util.ui.JBUI
import com.intellij.util.ui.UIUtil
import facade.drawing.PathHover
import facade.drawing.itemAt
import facade.drawing.pickerRowHeight
import facade.drawing.px
import facade.shared.Words
import java.awt.BorderLayout
import java.awt.Dimension
import java.awt.Point
import java.awt.event.ActionEvent
import java.awt.event.HierarchyEvent
import java.awt.event.KeyAdapter
import java.awt.event.KeyEvent
import java.awt.event.MouseEvent
import java.awt.font.LineBreakMeasurer
import java.awt.font.TextAttribute
import java.text.AttributedString
import java.text.BreakIterator
import javax.accessibility.Accessible
import javax.accessibility.AccessibleContext
import javax.swing.AbstractAction
import javax.swing.Icon
import javax.swing.JButton
import javax.swing.JComponent
import javax.swing.JList
import javax.swing.JPanel
import javax.swing.JScrollPane
import javax.swing.KeyStroke
import javax.swing.ListSelectionModel
import javax.swing.SwingUtilities
import javax.swing.Timer
import javax.swing.event.DocumentEvent

internal fun JComponent.bindKey(key: String, action: () -> Unit) {
    inputMap.put(KeyStroke.getKeyStroke(key), "Facade.$key")
    actionMap.put("Facade.$key", object : AbstractAction() {
        override fun actionPerformed(e: ActionEvent) = action()
    })
}

/**
 * JB-23, JB-116. The keys that open a row's menu. The default Linux keymap assigns both keys to IDE actions. Register
 * them on [list] so the IDE checks the row action first.
 */
internal class MenuKeys(list: JComponent, val open: () -> Unit) : DumbAwareAction() {
    init { registerCustomShortcutSet(CustomShortcutSet.fromString("shift F10", "CONTEXT_MENU"), list) }
    override fun actionPerformed(event: AnActionEvent) = open()
}

// The IDE's own words. The bundle marks the mnemonic inside the text, which a plain Swing button would show.
internal fun nativeButton(text: String) = JButton(UIUtil.removeMnemonic(text)).apply { isOpaque = false }

private val searchSpaces = Regex("""(?U)\s+""")

/** What a row's Enter or click does. */
internal enum class PickerKind { FILTER, LAUNCH, RESUME }

// JB-7, JB-15. The IDE supplies the popup, text field, focus and scrolling.
// Only the results change as data arrives. The popup and the active editor stay in place.
internal class AgentPicker(words: Words, val title: String, val kind: PickerKind) {
    val body = JPanel(BorderLayout())
    private val rowHeight = pickerRowHeight()
    private val grouped = kind == PickerKind.FILTER || kind == PickerKind.RESUME
    private val choiceRenderer = ChoiceRenderer(rowHeight)
    val list: JBList<Choice> = object : JBList<Choice>() {
        // JB-16. Swing selects the nearest row even on a caption or the empty area.
        override fun processMouseEvent(event: MouseEvent) {
            if (event.id == MouseEvent.MOUSE_PRESSED && model.size > 0 &&
                itemAt(event.point, rowHeight) < 0) return
            super.processMouseEvent(event)
        }
    }
    // JB-56. Keyboard focus stays in the search field. Announce the accessible child
    // of the list, never its reusable renderer. A late batch can move the same choice.
    private var active: Accessible? = null
    private var reported: Triple<Any, String, Boolean?>? = null

    private fun reportSelection() {
        val row = list.selectedValue
        val item = if (row == null) null else list.accessibleContext.getAccessibleChild(list.selectedIndex)
        val next = row?.let { Triple(it.id, item?.accessibleContext?.accessibleName.orEmpty(), it.checked?.invoke()) }
        val old = active
        active = item
        if (next == reported) return
        reported = next
        focus.accessibleContext.firePropertyChange(AccessibleContext.ACCESSIBLE_ACTIVE_DESCENDANT_PROPERTY, old, item)
    }

    private val scroll = JBScrollPane(list)
    val focus = ExtendableTextField()
    private val search = JPanel(BorderLayout()).apply { add(focus) }
    private val clear = Extension.create(AllIcons.Actions.Close, null) { focus.text = "" }
    private val glass = leading(AllIcons.Actions.Search)
    private val spinner by lazy { leading(AnimatedIcon.Default()) }
    private var spinning = false
    private val delay = Timer(1000) {
        if (waiting && list.isShowing) {
            spinning = true
            searchIcons()
        }
    }.apply { isRepeats = false }

    private fun leading(image: Icon) = object : Extension {
        override fun isIconBeforeText() = true
        override fun getIcon(hovered: Boolean) = image
    }

    private fun searchIcons() {
        val icon = if (spinning) spinner else glass
        if (focus.text.isEmpty()) focus.setExtensions(icon) else focus.setExtensions(icon, clear)
    }

    var popup: JBPopup? = null
    val open get() = popup?.isVisible == true
    private var entries = emptyList<Choice>()
    private var frame = Dimension(px(820), px(740))
    private var resultHeight = 0
    private val locale = words.locale
    private val noMatches = words.t("No matches")
    private var message = noMatches
    private var failed = false
    private var emptyAction: Choice? = null
    private var busy = false
    private var waiting = false

    // JB-7. A quick lookup never flashes a spinner. Later batches share the same delay.
    private fun progress(value: Boolean) {
        waiting = value
        if (value && list.isShowing) {
            if (!spinning && !delay.isRunning) delay.start()
        } else {
            delay.stop()
            if (spinning) {
                spinning = false
                searchIcons()
            }
        }
    }

    var choosingFolder = false
    fun placeholder(text: String) {
        focus.emptyText.text = text
        TextComponentEmptyText.setupPlaceholderVisibility(focus)
    }

    // JB-27. The first visible viewport belongs to the picker, independent of the search query.
    private var steadyHeight: Int? = null

    // JB-27. Give a fast lookup one chance to supply its actual size before showing
    // the popup. A slow lookup never delays opening beyond the short timer. Both paths
    // run on the event thread and consume the same callback exactly once.
    private var opening: (() -> Unit)? = null

    fun whenReady(show: () -> Unit) {
        if (!busy) return show()
        val deadline = Timer(75) { present() }.apply { isRepeats = false }
        opening = {
            deadline.stop()
            show()
        }
        deadline.start()
    }

    private fun present() {
        val show = opening ?: return
        opening = null
        show()
    }

    private val pointer = object : PickerHover() {
        override fun highlight(list: JList<*>, index: Int, x: Int) {
            if (choiceRenderer.hovered == index) return
            choiceRenderer.hovered = index
            list.repaint()
        }

        private var pressed: Choice? = null

        override fun mousePressed(e: MouseEvent) {
            pressed = if (SwingUtilities.isLeftMouseButton(e) && !e.isPopupTrigger) rowAt(e) else null
        }

        override fun mouseReleased(e: MouseEvent) {
            val entry = pressed
            pressed = null
            // A result that arrives during the click can move another row under the pointer.
            if (entry != null && SwingUtilities.isLeftMouseButton(e) && !e.isPopupTrigger && rowAt(e)?.id == entry.id)
                activate(rowAt(e))
        }
    }

    init {
        body.background = JBUI.CurrentTheme.Popup.BACKGROUND
        list.apply {
            background = body.background
            border = JBUI.Borders.empty()
            setExpandableItemsEnabled(false)
            addHierarchyListener { event ->
                if (event.changeFlags and HierarchyEvent.SHOWING_CHANGED.toLong() != 0L) {
                    if (!isShowing) pointer.leave(this)
                    progress(waiting)
                }
            }
            selectionMode = ListSelectionModel.SINGLE_SELECTION
            cellRenderer = choiceRenderer
            fixedCellWidth = 1
            // JB-7. Only grouped lists need variable-height rows.
            if (!grouped) fixedCellHeight = rowHeight
            isFocusable = false
            getAccessibleContext().accessibleName = title
        }
        scroll.pickerSurface()
        body.add(scroll, BorderLayout.CENTER)
        search.background = body.background
        // JB-7. The native text border is inset 3 px from the component on both sides.
        search.border = JBUI.Borders.empty(6, 5, 5, 5)
        searchIcons()
        focus.accessibleContext.accessibleName = title
        list.addListSelectionListener {
            // Rebuilding the model clears the old index before restoring the chosen identity.
            if (!it.valueIsAdjusting && !list.isSelectionEmpty) reportSelection()
        }
        focus.document.addDocumentListener(object : DocumentAdapter() {
            override fun textChanged(e: DocumentEvent) {
                if ((clear in focus.extensions) != (e.document.length > 0)) searchIcons()
                pointer.leave(list)
                filter()
            }
        })
        body.add(search, BorderLayout.NORTH)
        focus.bindKey("UP") { move(-1) }
        focus.bindKey("DOWN") { move(1) }
        focus.bindKey("PAGE_UP") { move(-visibleCount()) }
        focus.bindKey("PAGE_DOWN") { move(visibleCount()) }
        focus.bindKey("ENTER") { if (kind == PickerKind.FILTER) confirm() else activate(list.selectedValue ?: emptyAction) }
        when (kind) {
            PickerKind.FILTER -> filterControls()
            PickerKind.LAUNCH -> {
                body.getInputMap(JComponent.WHEN_ANCESTOR_OF_FOCUSED_COMPONENT)
                    .put(KeyStroke.getKeyStroke("ESCAPE"), "Facade.back")
                body.actionMap.put("Facade.back", object : AbstractAction() {
                    override fun actionPerformed(e: ActionEvent) { popup?.cancel() }
                })
            }
            PickerKind.RESUME -> Unit
        }
        if (grouped) {
            val footer = (body.layout as BorderLayout).getLayoutComponent(BorderLayout.SOUTH) as? JComponent
            PathHover(list, footer) { point ->
                val row = list.itemAt(point, rowHeight)
                if (row < 0) null else choiceRenderer.hint(list.model.getElementAt(row),
                    list.getFontMetrics(list.font), point.x, list.width)
            }
        }
        list.addMouseListener(pointer)
        list.addMouseMotionListener(pointer)
        focus.addKeyListener(object : KeyAdapter() {
            override fun keyPressed(e: KeyEvent) = pointer.leave(list)
        })
    }

    // JB-10. Space toggles the current row. Enter or the button accepts all checks at once. Every other
    // way to close the popup discards them.
    private fun filterControls() {
        focus.bindKey("SPACE") { activate(list.selectedValue) }
        focus.inputMap.put(KeyStroke.getKeyStroke(' '), "Facade.consumeSpace")
        focus.actionMap.put("Facade.consumeSpace", object : AbstractAction() {
            override fun actionPerformed(e: ActionEvent) = Unit
        })
        val apply = nativeButton(CommonBundle.getApplyButtonText()).apply {
            addActionListener { confirm() }
            bindKey("ENTER") { confirm() }
        }
        body.add(JPanel(BorderLayout()).apply {
            isOpaque = false
            border = JBUI.Borders.compound(
                JBUI.Borders.customLine(JBUI.CurrentTheme.Popup.separatorColor(), 1, 0, 0, 0),
                JBUI.Borders.empty(5, 5, 5, 5))
            add(apply, BorderLayout.EAST)
        }, BorderLayout.SOUTH)
    }

    private fun confirm() {
        if (open) popup?.closeOk(null)
    }

    private fun rowAt(e: MouseEvent): Choice? {
        val index = list.itemAt(e.point, rowHeight)
        return if (index < 0) null else list.model.getElementAt(index)
    }

    private fun visibleCount() = (scroll.viewport.height / rowHeight).coerceAtLeast(1)

    private fun move(by: Int) {
        pointer.leave(list)
        if (list.model.size == 0) return
        list.selectedIndex = (list.selectedIndex + by).coerceIn(0, list.model.size - 1)
        list.ensureIndexIsVisible(list.selectedIndex)
    }

    private fun activate(entry: Choice?) {
        if (entry == null || !open || busy) return
        if (entry.checked == null) popup?.closeOk(null)
        entry.choose()
        if (entry.checked != null) reportSelection()
        list.repaint()
    }

    fun loading() {
        busy = true
        entries = emptyList()
        progress(true)
        filter()
    }

    /** [waiting] means that more can follow. An empty list keeps loading until then. */
    fun results(
        rows: List<Choice>, empty: String = noMatches, action: Choice? = null,
        waiting: Boolean = false, problem: String? = null
    ) {
        if (waiting && rows.isEmpty()) return
        busy = false
        progress(waiting)
        failed = problem != null
        message = problem ?: empty
        emptyAction = action.takeIf { rows.isEmpty() }
        update(rows)
        present()
    }

    /**
     * JB-15, JB-17. Shows the same rows with what has been learned since. The query, the selected record
     * and the row the person is looking at stay. [identity] says which row an earlier one has become.
     */
    fun update(rows: List<Choice>, identity: (Any) -> Any = { it }) {
        if (rows.isNotEmpty() && rows.size == entries.size && rows.indices.all { rows[it].looksLike(entries[it]) }) {
            if (kind == PickerKind.FILTER) reportSelection()
            return
        }
        val anchor = anchor()
        if (kind == PickerKind.FILTER) choiceRenderer.reserveCounts(rows)
        entries = rows
        filter(identity, anchor)
        pointer.refresh(list)
    }

    private fun bottom(index: Int) = list.getCellBounds(index, index).let { it.y + it.height }

    // JB-90, JB-129. The native empty label has no automatic wrapping. Keep its full translation
    // available to a screen reader and wrap at the language's line breaks, including in CJK text.
    private fun emptyStatus(width: Int) {
        val text = list.emptyText.clear()
        val description = when {
            busy -> ""
            entries.isNotEmpty() || focus.text.isNotBlank() && !failed && emptyAction == null -> noMatches
            else -> message
        }
        list.accessibleContext.accessibleDescription = description
        if (description.isEmpty()) return
        text.setText(description)
        val room = width - px(32)
        if (text.preferredSize.width > room) {
            val value = AttributedString(description).apply { addAttribute(TextAttribute.FONT, list.font) }
            val metrics = list.getFontMetrics(list.font)
            val lines = LineBreakMeasurer(value.iterator, BreakIterator.getLineInstance(locale), metrics.fontRenderContext)
            text.clear().setShowAboveCenter(false)
            while (lines.position < description.length) {
                val from = lines.position
                lines.nextLayout(room.toFloat())
                val line = description.substring(from, lines.position).trim()
                if (from == 0) text.setText(line) else text.appendLine(line)
            }
        }
        emptyAction?.let { action ->
            text.appendLine(action.title, SimpleTextAttributes.LINK_ATTRIBUTES) { activate(action) }
        }
    }

    // JB-51. The viewport records wheel and scroll bar movement even after the pointer
    // leaves. Measure from the bottom of the row because its caption can change.
    private fun anchor(): Pair<Any, Int>? {
        if (!open || list.model.size == 0) return null
        val first = list.firstVisibleIndex
        if (first < 0) return null
        val visible = first..list.lastVisibleIndex
        val index = choiceRenderer.hovered.takeIf { it in visible }
            ?: list.selectedIndex.takeIf { it in visible } ?: first
        return list.model.getElementAt(index).id to bottom(index) - scroll.viewport.viewPosition.y
    }

    private fun filter(identity: (Any) -> Any = { it }, anchor: Pair<Any, Int>? = null) {
        val query = focus.text
        // JB-15. An empty CLI search always returns to the first usable CLI.
        val previous = list.selectedValue?.id?.let(identity).takeUnless { kind == PickerKind.LAUNCH && query.isBlank() }
        // JB-57. Search the indexed fields together. Split once per query.
        val terms = if (kind == PickerKind.RESUME) query.trim().split(searchSpaces) else listOf(query)
        val rows = entries.filter { row -> terms.all(row::matches) }
        list.setListData(rows.toTypedArray())
        if (!busy && open) resize()
        if (rows.isEmpty()) {
            reportSelection()
            emptyStatus(pickerLimits(frame).width)
            return
        }
        list.accessibleContext.accessibleDescription = null
        list.selectedIndex = rows.indexOfFirst { it.id == previous }.takeIf { it >= 0 }
            ?: rows.indexOfFirst { it.preferred }.coerceAtLeast(0)
        // JB-51. Restore the reading position directly, without first scrolling to the selection.
        if (anchor != null) {
            val id = identity(anchor.first)
            val index = rows.indexOfFirst { it.id == id }
            if (index >= 0) {
                val last = (list.preferredSize.height - resultHeight).coerceAtLeast(0)
                scroll.viewport.viewPosition = Point(0, (bottom(index) - anchor.second).coerceIn(0, last))
                return
            }
        }
        revealSelection()
    }

    // JB-16. The viewport can still have the loading height while the popup is being packed.
    // Scroll only as far as needed to show the selected row in the measured result area.
    fun revealSelection() {
        val index = list.selectedIndex
        if (!list.isShowing || index < 0 || resultHeight <= 0) return
        val row = list.getCellBounds(index, index) ?: return
        scroll.viewport.viewPosition = Point(0, (row.y + row.height - resultHeight).coerceAtLeast(0))
    }

    fun fit(size: Dimension) {
        val limit = pickerLimits(size)
        if (list.model.size == 0 && limit.width != pickerLimits(frame).width) emptyStatus(limit.width)
        frame = size
        val extra = (body.layout as BorderLayout).let { layout ->
            listOf(BorderLayout.NORTH, BorderLayout.SOUTH).sumOf { layout.getLayoutComponent(it)?.preferredSize?.height ?: 0 }
        }
        val padding = list.insets.top + list.insets.bottom + body.insets.top + body.insets.bottom +
            scroll.insets.top + scroll.insets.bottom
        val space = limit.height - extra - padding
        // JB-27. Freeze the first measurement before any search or delayed batch can change it.
        val initial = steadyHeight ?: openingHeight(space).also { steadyHeight = it }
        resultHeight = minOf(initial, space.coerceAtLeast(1))
        val content = if (grouped) list.preferredSize.height else rowHeight * list.model.size
        // An as-needed scroll bar can retain its gutter for a layout pass when a query is cleared.
        scroll.verticalScrollBarPolicy = if (content > resultHeight)
            JScrollPane.VERTICAL_SCROLLBAR_AS_NEEDED else JScrollPane.VERTICAL_SCROLLBAR_NEVER
        body.preferredSize = Dimension(limit.width, extra + resultHeight + padding)
    }

    private fun openingHeight(space: Int): Int {
        val count = when {
            waiting && kind == PickerKind.RESUME -> 10
            busy && kind == PickerKind.LAUNCH -> 8
            entries.isEmpty() -> maxOf(2, Math.ceilDiv(list.emptyText.preferredSize.height + px(8), rowHeight))
            kind == PickerKind.LAUNCH -> entries.size.coerceIn(2, 8)
            else -> entries.size
        }
        return pickerRowsHeight(space, count, rowHeight) { index ->
            when {
                waiting && kind == PickerKind.RESUME -> if (index == 0) rowHeight else 0
                grouped -> entries.getOrNull(index)?.headerHeight(entries.getOrNull(index - 1), rowHeight) ?: 0
                else -> 0
            }
        }
    }

    fun resize() {
        val before = body.preferredSize
        fit(frame)
        if (before == body.preferredSize) return
        popup?.takeIf { it.isVisible }?.pack(false, true)
    }
}
