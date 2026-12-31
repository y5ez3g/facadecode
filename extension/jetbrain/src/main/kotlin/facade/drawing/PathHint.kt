package facade.drawing

import com.intellij.openapi.util.IconLoader
import com.intellij.ui.ScreenUtil
import com.intellij.ui.components.JBLabel
import com.intellij.util.ui.JBUI
import java.awt.AWTEvent
import java.awt.FontMetrics
import java.awt.Point
import java.awt.Rectangle
import java.awt.event.AWTEventListener
import java.awt.event.HierarchyEvent
import java.awt.event.KeyEvent
import java.awt.event.MouseAdapter
import java.awt.event.MouseEvent
import java.awt.event.WindowEvent
import java.text.BreakIterator
import javax.swing.Icon
import javax.swing.JComponent
import javax.swing.JList
import javax.swing.JViewport
import javax.swing.Popup
import javax.swing.PopupFactory
import javax.swing.SwingUtilities
import javax.swing.Timer
import javax.swing.event.ChangeListener

// JB-19, JB-20, JB-72, JB-131. Machine names keep the IDE's icon. Locations and Details
// use the same Facade artwork as their rows.
internal data class PathHint(val icon: Icon, val text: String) {
    constructor(icon: String, text: String) : this(IconLoader.getIcon("/icons/detail-$icon.svg", PathHint::class.java), text)
}

internal fun pathHint(icon: String, path: String) = if (path.isBlank()) null else PathHint(icon, path)

// JB-20. No line wrapping or HTML interpretation. On a path wider than the display,
// preserve the leaf and as many preceding characters as fit, including combined glyphs.
internal fun pathText(path: String, metrics: FontMetrics, room: Int): String {
    if (metrics.stringWidth(path) <= room) return path
    val budget = room - metrics.stringWidth("…")
    if (budget < 0) return ""
    val chars = BreakIterator.getCharacterInstance().apply { setText(path) }
    var start = path.length
    var low = 0
    while (low < start) {
        val mid = (low + start) / 2
        val i = if (chars.isBoundary(mid)) mid else chars.preceding(mid)
        if (metrics.stringWidth(path.substring(i)) <= budget) start = i else low = chars.following(i)
    }
    return "…" + path.substring(start)
}

internal fun hintOrigin(screen: Rectangle, row: Rectangle, pointer: Point, width: Int, height: Int,
                        avoid: Rectangle? = null): Point {
    val edge = px(8)
    val x = (pointer.x + px(10)).coerceIn(screen.x + edge, maxOf(screen.x + edge, screen.x + screen.width - edge - width))
    val below = maxOf(pointer.y + px(14), row.y + row.height + px(2))
    val above = row.y - px(4) - height
    val overlap = avoid?.intersects(Rectangle(x, below, width, height)) == true
    val bottom = screen.y + screen.height - edge - height
    val top = screen.y + edge
    val y = if ((below > bottom || overlap) && above >= top) above else below
    return Point(x, y.coerceIn(top, maxOf(top, bottom)))
}

// JB-20. The first result can share a cell with its caption. Never borrow the nearest
// row when the pointer is below the last item or in a divider.
internal fun JList<*>.itemAt(point: Point, height: Int): Int {
    val index = locationToIndex(point)
    val bounds = if (index < 0) null else getCellBounds(index, index)
    return if (bounds != null && bounds.contains(point) && point.y >= bounds.y + bounds.height - height) index else -1
}

// One non-focusable hint for Resume, Filter, the launch controls, machine names and Details.
// Listen for keys outside the list only while a hint is pending or visible.
internal class PathHover(
    private val owner: JComponent,
    private val avoid: JComponent? = null,
    private val target: (Point) -> PathHint?
) : MouseAdapter() {
    private var pointer = Point()
    private var popup: Popup? = null
    private var viewport: JViewport? = null
    private var current: PathHint? = null
    private var row = Rectangle()
    private val delay = Timer(500) { show() }.apply { isRepeats = false }
    private val scroll = ChangeListener { hide() }
    private val cancel = AWTEventListener { event ->
        if (event is KeyEvent || event.id == MouseEvent.MOUSE_PRESSED || event.id == MouseEvent.MOUSE_WHEEL ||
            event.id == WindowEvent.WINDOW_DEACTIVATED) hide()
    }

    init {
        owner.addMouseMotionListener(this)
        owner.addMouseListener(this)
        owner.addHierarchyListener { if (it.changeFlags and HierarchyEvent.SHOWING_CHANGED.toLong() != 0L) hide() }
        owner.addPropertyChangeListener("model") { hide() }
    }

    override fun mouseMoved(event: MouseEvent) {
        val next = target(event.point) ?: return hide()
        val bounds = if (owner is JList<*>) {
            val index = owner.locationToIndex(event.point)
            val cell = owner.getCellBounds(index, index) ?: return hide()
            Rectangle(cell.x, cell.y + cell.height - pickerRowHeight(), cell.width, pickerRowHeight())
        } else Rectangle(owner.size)
        if (next != current || bounds != row) {
            hide()
            current = next
            row = bounds
            viewport = SwingUtilities.getAncestorOfClass(JViewport::class.java, owner) as? JViewport
            viewport?.addChangeListener(scroll)
            owner.toolkit.addAWTEventListener(cancel, AWTEvent.KEY_EVENT_MASK or AWTEvent.MOUSE_EVENT_MASK or
                AWTEvent.MOUSE_WHEEL_EVENT_MASK or AWTEvent.WINDOW_EVENT_MASK)
        }
        if (popup != null) return
        pointer = event.point
        delay.restart()
    }

    override fun mouseExited(event: MouseEvent) = hide()
    override fun mousePressed(event: MouseEvent) = hide()

    fun hide() {
        if (current == null) return
        current = null
        owner.toolkit.removeAWTEventListener(cancel)
        viewport?.removeChangeListener(scroll)
        viewport = null
        delay.stop()
        popup?.hide()
        popup = null
    }

    private fun show() {
        val hint = current ?: return
        if (!owner.isShowing || target(pointer) != hint) return hide()
        val cursor = Point(pointer).also { SwingUtilities.convertPointToScreen(it, owner) }
        val screen = ScreenUtil.getScreenRectangle(cursor)
        val label = JBLabel().apply {
            putClientProperty("html.disable", true)
            isOpaque = true
            font = JBUI.CurrentTheme.Tooltip.font()
            foreground = JBUI.CurrentTheme.Tooltip.foreground()
            background = JBUI.CurrentTheme.Tooltip.background()
            border = JBUI.Borders.compound(JBUI.Borders.customLine(JBUI.CurrentTheme.Tooltip.borderColor(), 1),
                JBUI.Borders.empty(6, 9))
            icon = hint.icon
            iconTextGap = px(6)
            val room = screen.width - px(16) - insets.left - insets.right - icon.iconWidth - iconTextGap
            text = pathText(hint.text, getFontMetrics(font), room)
            accessibleContext.accessibleName = hint.text
        }
        val area = Rectangle(row).apply { translate(cursor.x - pointer.x, cursor.y - pointer.y) }
        val excluded = avoid?.takeIf { it.isShowing }?.let { Rectangle(it.locationOnScreen, it.size) }
        val size = label.preferredSize
        val origin = hintOrigin(screen, area, cursor, size.width, size.height, excluded)
        popup = PopupFactory.getSharedInstance().getPopup(owner, label, origin.x, origin.y).also { it.show() }
    }
}
