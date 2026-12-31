package facade.pickers

import com.intellij.util.ui.JBUI
import facade.drawing.PathHint
import facade.drawing.RowAction
import facade.drawing.pathHint
import facade.drawing.pickerRowHeight
import facade.drawing.px
import facade.framework.Folder
import facade.launch.LaunchPlace
import java.awt.Color
import java.awt.Dimension
import java.awt.EventQueue
import java.awt.FontMetrics
import java.awt.Graphics
import java.awt.event.MouseEvent
import javax.swing.DefaultListSelectionModel
import javax.swing.JList
import javax.swing.JPanel
import javax.swing.ListSelectionModel
import javax.swing.SwingUtilities

internal enum class LocationHit { ROW, CAPTION, ADD }

// JB-16. The native combo popup normally moves its keyboard selection on
// every mouse move, even on captions. Keep the native press, drag and key paths.
internal fun JList<*>.keepLocationSelection() {
    val index = selectedIndex
    selectionModel = object : DefaultListSelectionModel() {
        override fun setSelectionInterval(first: Int, last: Int) {
            val input = EventQueue.getCurrentEvent()
            if (input is MouseEvent && input.id == MouseEvent.MOUSE_MOVED && input.source === this@keepLocationSelection) return
            super.setSelectionInterval(first, last)
        }
    }.apply {
        selectionMode = ListSelectionModel.SINGLE_SELECTION
        if (index >= 0) setSelectionInterval(index, index)
    }
}

// JB-16, JB-18. Swing can dispatch renderer hierarchy events before the combo box
// fires its action. Capture the target on press and use it only for that choice.
internal class LocationPress : PickerHover() {
    private var choice: LaunchPlace? = null
    private var hit = LocationHit.ROW
    var hovered: LaunchPlace? = null
        private set

    var overButton = false
        private set

    // JB-13, JB-16, JB-18. Every choice gets hover. Only repositories get Add.
    override fun highlight(list: JList<*>, index: Int, x: Int) {
        val item = if (index < 0) null else list.model.getElementAt(index) as? LaunchPlace
        val hot = item?.label?.icon == "repo" && RowAction.WORKTREE.hit(x, list.width)
        if (item == hovered && hot == overButton) return
        hovered = item
        overButton = hot
        list.repaint()
    }

    override fun mousePressed(event: MouseEvent) {
        clear()
        if (!SwingUtilities.isLeftMouseButton(event)) return
        val list = event.component as JList<*>
        val index = list.locationToIndex(event.point)
        val bounds = list.getCellBounds(index, index) ?: return
        if (!bounds.contains(event.point)) return
        val item = list.model.getElementAt(index) as? LaunchPlace ?: return
        choice = item
        // Some combo UIs commit the list selection directly on mouse release.
        list.selectedIndex = index
        hit = when {
            event.y < bounds.y + bounds.height - pickerRowHeight() -> LocationHit.CAPTION
            item.label.icon == "repo" && hovered == item && RowAction.WORKTREE.hit(event.x - bounds.x, bounds.width) -> LocationHit.ADD
            else -> LocationHit.ROW
        }
    }

    fun take(item: LaunchPlace): LocationHit {
        val target = if (item == choice) hit else LocationHit.ROW
        clear()
        return target
    }

    fun clear() { choice = null }
}

// JB-16, JB-18. Headers are part of their first option, never keyboard targets.
// The checkout, repository and folder share one text origin and one trailing action slot.
internal class LocationOption : JPanel(null) {
    private val caption = caption().also(::add)
    private val cell = LocationCell(dropdown = true).apply { isOpaque = false }.also(::add)
    private val badge = CountBadge().also(::add)
    var counts: Map<Folder, Int> = emptyMap()
    private var trailingWidth = 0
    private var overButton = false
    private var header = 0
    private var showingAdd = false
    private var highlight: Color? = null

    // JB-18. A proposed worktree shares the source path but has no agents yet.
    private fun count(item: LaunchPlace) = if (item.branch.isBlank()) counts[item.folder] ?: 0 else 0

    // JB-18. A count takes space at rest. Revealing Add never refits a path.
    private fun trailing(item: LaunchPlace): Int {
        val width = badge.columnWidth(count(item))
        return if (width == 0) 0 else width + pickerGap
    }

    fun bind(item: LaunchPlace, title: String, divider: Boolean, active: Boolean, action: String,
             hovered: Boolean = false, hot: Boolean = false) {
        showingAdd = item.label.icon == "repo" && hovered
        overButton = hot && showingAdd
        trailingWidth = trailing(item)
        header = when {
            title.isNotEmpty() -> pickerRowHeight()
            divider -> px(9)
            else -> 0
        }
        caption.text = title
        caption.isVisible = title.isNotEmpty()
        background = JBUI.CurrentTheme.Popup.BACKGROUND
        highlight = pickerHighlight(background, active, hovered)
        val ink = JBUI.CurrentTheme.List.foreground(active, true)
        foreground = ink
        cell.bind(item.label.copy(machine = ""), font, ink, active)
        badge.bind(count(item), ink, highlight ?: background, active)
        if (showingAdd) badge.isVisible = false
        val add = if (item.label.icon == "repo") action else ""
        getAccessibleContext().accessibleName = listOf(title, item.toString(), badge.text, add)
            .filter(String::isNotBlank).joinToString(" ")
    }

    override fun getPreferredSize() = Dimension(cell.preferredSize.width + px(48), header + pickerRowHeight())

    override fun doLayout() {
        caption.alignCaption(width, px(12), header)
        cell.setBounds(px(12), header, (width - px(24) - trailingWidth).coerceAtLeast(0), pickerRowHeight())
        val right = width - px(12)
        badge.align(right, header, pickerRowHeight())
    }

    override fun paintChildren(g: Graphics) {
        super.paintChildren(g)
        if (showingAdd) RowAction.WORKTREE.paintInPicker(this, g, header, pickerRowHeight(),
            foreground, highlight ?: background, overButton)
    }

    // JB-19. Measure the actual row under the pointer, not the last one painted by this renderer.
    fun hint(item: LaunchPlace, metrics: FontMetrics, x: Int, width: Int): PathHint? {
        val label = item.label.copy(machine = "")
        val room = width - px(24) - trailing(item)
        val repo = label.icon == "repo"
        // JB-106. Add covers the count. Its hint identifies the repository that will own the worktree.
        if (repo && RowAction.WORKTREE.hit(x, width)) return pathHint(label.icon, item.folder?.path.orEmpty())
        if (x !in px(12) until px(12) + room) return null
        val textWidth = cell.textWidth(label, room)
        val text = label.fit(metrics, textWidth)
        val drawn = room - textWidth + text.width(metrics)
        val end = px(12) + drawn
        val faded = repo && end > RowAction.WORKTREE.fadeStart(width)
        return if (x < end) item.hint(faded || text.clippedFrom(label)) else null
    }

    override fun paintComponent(g: Graphics) {
        super.paintComponent(g)
        if (header > 0) {
            val end = if (caption.isVisible) caption.x - px(10) else width - px(12)
            paintDivider(g, px(12), end, header / 2)
        }
        // JB-16. Selection and hover share the same inset, even during scrolling.
        highlight?.let { paintHighlight(g, width, header, pickerRowHeight(), px(6), it) }
    }
}
