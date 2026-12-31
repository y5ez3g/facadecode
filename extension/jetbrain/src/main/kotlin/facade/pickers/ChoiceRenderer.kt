package facade.pickers

import com.intellij.ui.ColorUtil
import com.intellij.ui.components.JBCheckBox
import com.intellij.ui.components.JBLabel
import com.intellij.util.ui.JBUI
import com.intellij.util.ui.UIUtil
import facade.drawing.PathHint
import facade.drawing.RowAction
import facade.drawing.hoverOverlay
import facade.drawing.itemAt
import facade.drawing.pathHint
import facade.drawing.pickerRowHeight
import facade.drawing.px
import facade.framework.Folder
import facade.framework.ResumeTarget
import facade.launch.LocationLabel
import java.awt.Color
import java.awt.Component
import java.awt.Dimension
import java.awt.FontMetrics
import java.awt.Graphics
import java.awt.Graphics2D
import java.awt.Point
import java.awt.RenderingHints
import java.awt.event.MouseAdapter
import java.awt.event.MouseEvent
import javax.accessibility.AccessibleContext
import javax.accessibility.AccessibleRole
import javax.accessibility.AccessibleState
import javax.accessibility.AccessibleStateSet
import javax.swing.Icon
import javax.swing.JList
import javax.swing.JPanel
import javax.swing.JViewport
import javax.swing.ListCellRenderer
import javax.swing.SwingConstants
import javax.swing.event.ChangeListener

/** One row of an agent picker. [id] stays the same while results are added, renamed or read again. */
internal class Choice(
    val id: Any,
    val title: String,
    val detail: String = "",
    val icon: Icon? = null,
    val trailing: String = "",
    val group: String = "",
    val search: String = "",
    val preferred: Boolean = false,
    val checked: (() -> Boolean)? = null,
    val location: LocationLabel? = null,
    val folder: Folder? = null,
    val pathIcon: String = location?.icon ?: "folder",
    val count: Int = 0,
    val more: Boolean = false,
    val divider: Boolean = false,
    val choose: () -> Unit
) {
    private val index = listOf(title, detail, group, search).joinToString(" ")
    fun matches(query: String) = query.isBlank() || index.contains(query.trim(), ignoreCase = true)

    fun looksLike(other: Choice) = id == other.id && index == other.index && location == other.location &&
        trailing == other.trailing && folder == other.folder && pathIcon == other.pathIcon && count == other.count

    // JB-15, JB-16. Names can coincide. Saved sessions share one section across machines.
    private val groupMachine = if (id is ResumeTarget.Session) null else folder?.machine
    fun startsGroup(previous: Choice?) = group.isNotEmpty() &&
        (previous == null || group != previous.group || groupMachine != previous.groupMachine)

    fun headerHeight(previous: Choice?, groupHeight: Int) = when {
        divider -> px(9)
        startsGroup(previous) -> groupHeight
        else -> 0
    }

    // JB-20. Resume omits the working path. Filter already shows it whenever the two labels fit.
    fun pathHint(metrics: FontMetrics, textWidth: Int, textX: Int? = null): PathHint? {
        val target = folder ?: return null
        location?.let {
            val text = it.fit(metrics, textWidth)
            if (!text.clippedFrom(it)) return null
            if (textX != null && textX >= text.width(metrics)) return null
        }
        return pathHint(pathIcon, target.path)
    }
}

// JB-10, JB-18. Both location pickers use the same count, ink and selection contrast.
internal class CountBadge : JBLabel() {
    init {
        isOpaque = false
        horizontalAlignment = SwingConstants.CENTER
        font = JBUI.Fonts.smallFont()
    }

    private val mark = px(16)
    private fun padded(width: Int) = maxOf(mark, width + px(8))

    fun columnWidth(max: Int): Int {
        if (max <= 0) return 0
        val metrics = getFontMetrics(font)
        return padded(('0'..'9').maxOf { metrics.charWidth(it) } * max.toString().length)
    }

    fun bind(count: Int, ink: Color, surface: Color, selected: Boolean) {
        isVisible = count > 0
        text = if (isVisible) count.toString() else ""
        foreground = ink
        if (isVisible) {
            background = ColorUtil.mix(surface, ink, if (selected) .15 else .11)
        }
    }

    fun align(right: Int, top: Int, rowHeight: Int) {
        if (!isVisible) return
        val size = padded(preferredSize.width)
        val h = maxOf(mark, preferredSize.height)
        setBounds(right - size, top + (rowHeight - h) / 2, size, h)
    }

    override fun paintComponent(graphics: Graphics) {
        val g = graphics.create() as Graphics2D
        try {
            g.setRenderingHint(RenderingHints.KEY_ANTIALIASING, RenderingHints.VALUE_ANTIALIAS_ON)
            g.color = background
            g.fillRoundRect(0, 0, width, height, height, height)
        } finally {
            g.dispose()
        }
        super.paintComponent(graphics)
    }
}

// JB-16. Track the pointer in viewport coordinates. Scrolling or replacing
// results can put a different row under it without a mouse move.
internal abstract class PickerHover : MouseAdapter() {
    private var position: Point? = null
    private var viewport: JViewport? = null
    private val scroll = ChangeListener { (viewport?.view as? JList<*>)?.let(::refresh) }

    protected abstract fun highlight(list: JList<*>, index: Int, x: Int)

    override fun mouseEntered(event: MouseEvent) = mouseMoved(event)
    override fun mouseMoved(event: MouseEvent) = move(event.component as JList<*>, event.point)
    override fun mouseExited(event: MouseEvent) = leave(event.component as JList<*>)

    fun move(list: JList<*>, point: Point) {
        val view = list.parent as? JViewport
        if (view !== viewport) {
            viewport?.removeChangeListener(scroll)
            viewport = view
            view?.addChangeListener(scroll)
        }
        val offset = view?.viewPosition ?: Point()
        position = Point(point.x - offset.x, point.y - offset.y)
        highlight(list, list.itemAt(point, pickerRowHeight()), point.x)
    }

    fun refresh(list: JList<*>) {
        val at = position ?: return
        val offset = viewport?.viewPosition ?: Point()
        val point = Point(at.x + offset.x, at.y + offset.y)
        highlight(list, list.itemAt(point, pickerRowHeight()), point.x)
    }

    fun leave(list: JList<*>) {
        position = null
        viewport?.removeChangeListener(scroll)
        viewport = null
        highlight(list, -1, 0)
    }
}

// JB-10, JB-15. A group caption belongs to its first row and cannot receive keyboard focus.
internal class ChoiceRenderer(private val rowHeight: Int) :
    JPanel(null), ListCellRenderer<Choice> {
    private fun plainLabel() = JBLabel().apply {
        putClientProperty("html.disable", true)
        isOpaque = false
        iconTextGap = px(8)
    }

    private fun label() = plainLabel().also(::add)
    private val title = label()
    private val detail = label()
    private val time = label()
    private val group = caption().also(::add)
    private val badge = CountBadge().also(::add)
    private var column = 0
    private var showMore = false
    var hovered = -1
    var keyboard = false
    var overButton = false
    private var highlight: Color? = null

    // JB-10. All is the upper bound even if new repository facts merge several choices.
    // Measure before filtering so a narrower set of results cannot move the text.
    fun reserveCounts(rows: List<Choice>) {
        column = badge.columnWidth(rows.maxOfOrNull { it.count } ?: 0)
    }

    // JB-10. IntelliJ centers a 16 px checkbox inside a larger focus area. Align its ink
    // with the divider and the badge, leaving the text column and hit targets in place.
    private val mark = px(16)
    private fun end(width: Int) = width - margin - if (column > 0) column + gap else 0
    private val place = LocationCell().apply { isOpaque = false }.also(::add)
    private val check = JBCheckBox().apply { isOpaque = false; border = JBUI.Borders.empty() }.also(::add)
    private var header = 0

    // JB-56. The whole choice is a single checkbox. Its icon, caption and count
    // are parts of the label, not separate stops for a screen reader.
    override fun getAccessibleContext(): AccessibleContext {
        if (accessibleContext == null) accessibleContext = object : AccessibleJPanel() {
            override fun getAccessibleRole() = if (check.isVisible) AccessibleRole.CHECK_BOX else AccessibleRole.LIST_ITEM

            override fun getAccessibleStateSet(): AccessibleStateSet = super.getAccessibleStateSet().apply {
                if (check.isVisible && check.isSelected) add(AccessibleState.CHECKED)
            }
        }
        return accessibleContext
    }

    override fun getListCellRendererComponent(list: JList<out Choice>, value: Choice, index: Int,
                                              isSelected: Boolean, cellHasFocus: Boolean): Component {
        val selected = isSelected
        background = list.background
        isOpaque = true
        val previous = if (index > 0) list.model.getElementAt(index - 1) else null
        header = value.headerHeight(previous, rowHeight)
        val underPointer = index >= 0 && index == hovered
        highlight = pickerHighlight(background, selected, underPointer)
        showMore = value.more && (underPointer || keyboard && selected)
        preferredSize = Dimension(1, rowHeight + header)
        val fg = JBUI.CurrentTheme.List.foreground(selected, true)
        val muted = secondaryInk(fg, selected)
        place.isVisible = value.location != null
        title.isVisible = !place.isVisible
        detail.isVisible = !place.isVisible
        value.location?.let { place.bind(it, list.font, fg, selected) }
        title.foreground = fg
        title.font = list.font
        title.text = value.title
        title.icon = value.icon
        detail.font = list.font
        detail.text = value.detail
        detail.foreground = muted
        time.text = value.trailing
        time.foreground = muted
        time.font = JBUI.Fonts.smallFont()
        badge.bind(value.count, fg, highlight ?: background, selected)
        group.isVisible = header > 0 && !value.divider
        group.text = value.group
        check.isVisible = value.checked != null
        check.isSelected = value.checked?.invoke() == true
        getAccessibleContext().accessibleName = listOf(value.group, value.title, value.detail, value.trailing, badge.text)
            .filter { it.isNotBlank() }.joinToString(" ")
        return this
    }

    private val margin = px(16)
    private val gap = pickerGap
    private val afterCheck get() = margin + check.preferredSize.width + gap

    // JB-20. The renderer is shared across all rows. Measure the hovered row with the same
    // insets, checkbox and icon as doLayout, independent of which row was painted last.
    fun hint(row: Choice, metrics: FontMetrics, x: Int, width: Int): PathHint? {
        val location = row.location ?: return row.pathHint(metrics, width)
        val left = afterCheck
        val room = end(width) - left
        if (x !in left until end(width)) return null
        val textWidth = place.textWidth(location, room)
        return row.pathHint(metrics, textWidth, x - left - (room - textWidth))
    }

    private fun trailingWidth(room: Int, preferred: Int) = minOf(preferred, room.coerceAtLeast(0) / 3)
    private fun titleLimit(room: Int, detail: String) = if (detail.isBlank()) room else room * 3 / 5

    // JB-131. Use the same native label measurements as doLayout, without rebinding the shared
    // renderer to the hovered row. The destination and state never contribute text to the hint.
    private val nameProbe by lazy { plainLabel() }
    private val stateProbe by lazy { plainLabel() }

    fun machineHint(list: JList<Choice>, row: Choice, x: Int): PathHint? {
        val width = list.width
        val icon = row.icon ?: return null
        if (x < margin || row.more && x >= RowAction.MACHINE.start(width)) return null
        val room = end(width) - margin
        stateProbe.font = JBUI.Fonts.smallFont()
        stateProbe.text = row.trailing
        val last = trailingWidth(room, stateProbe.preferredSize.width)
        val limit = titleLimit(room - if (last > 0) last + gap else 0, row.detail)
        if (x >= margin + limit) return null
        nameProbe.font = list.font
        nameProbe.text = row.title
        nameProbe.icon = icon
        return if (nameProbe.preferredSize.width > limit) PathHint(icon, row.title) else null
    }

    override fun doLayout() {
        var left = margin
        var right = end(width)
        group.alignCaption(width, margin, header)
        badge.align(width - margin, header, rowHeight)
        if (check.isVisible) {
            val side = check.preferredSize.width
            val inset = ((side - mark) / 2).coerceAtLeast(0)
            check.setBounds(left - inset, header, side, rowHeight)
            left = afterCheck
        }
        val last = trailingWidth(right - left, time.preferredSize.width)
        time.setBounds(right - last, header, last, rowHeight)
        if (last > 0) right -= last + gap
        val room = (right - left).coerceAtLeast(0)
        if (place.isVisible) {
            place.setBounds(left, header, room, rowHeight)
            return
        }
        val first = minOf(title.preferredSize.width, titleLimit(room, detail.text))
        title.setBounds(left, header, first, rowHeight)
        left += first + gap
        detail.setBounds(left, header, (right - left).coerceAtLeast(0), rowHeight)
    }

    // JB-28. The status always uses the normal right inset. Only overlay it after all
    // the labels have painted, so neither layout nor the machine's accessible name changes.
    override fun paintChildren(graphics: Graphics) {
        super.paintChildren(graphics)
        if (!showMore) return
        RowAction.MACHINE.paintInPicker(this, graphics, header, rowHeight, title.foreground, highlight ?: background, overButton)
    }

    override fun paintComponent(graphics: Graphics) {
        super.paintComponent(graphics)
        if (header > 0) paintDivider(graphics, margin, if (group.isVisible) group.x - px(10) else width - margin, header / 2)
        highlight?.let { paintHighlight(graphics, width, header, rowHeight, px(8), it) }
    }
}

// JB-13, JB-16. Only selection changes the ink. Use the same opaque fill for
// the row, the badge and the fade under any action.
internal fun pickerHighlight(surface: Color, selected: Boolean, hovered: Boolean): Color? {
    val overlay = when {
        selected -> JBUI.CurrentTheme.List.background(true, true)
        hovered -> hoverOverlay(surface)
        else -> return null
    }
    return if (overlay.alpha == 255) overlay else ColorUtil.alphaBlending(overlay, surface)
}

// JB-7, JB-18. The dropdown has a narrower gutter than the centered list but the same corners.
internal fun paintHighlight(graphics: Graphics, width: Int, top: Int, height: Int, inset: Int, fill: Color) {
    val g = graphics.create() as Graphics2D
    try {
        g.setRenderingHint(RenderingHints.KEY_ANTIALIASING, RenderingHints.VALUE_ANTIALIAS_ON)
        g.color = fill
        g.fillRoundRect(inset, top, width - 2 * inset, height, px(9), px(9))
    } finally {
        g.dispose()
    }
}

// JB-16. A caption belongs to its rule, never to the selectable area below.
internal fun caption() = JBLabel().apply {
    putClientProperty("html.disable", true)
    font = JBUI.Fonts.smallFont()
    foreground = UIUtil.getContextHelpForeground()
    horizontalAlignment = SwingConstants.RIGHT
}

internal fun JBLabel.alignCaption(width: Int, margin: Int, height: Int) {
    val size = minOf(preferredSize.width, (width - 2 * margin - px(34)).coerceAtLeast(0))
    setBounds(width - margin - size, 0, size, height)
}

internal fun paintDivider(g: Graphics, start: Int, end: Int, y: Int) {
    if (end <= start) return
    g.color = JBUI.CurrentTheme.Popup.separatorColor()
    g.fillRect(start, y, end - start, px(1))
}
