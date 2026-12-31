package facade.drawing

import com.intellij.openapi.util.SystemInfo
import com.intellij.ui.components.JBScrollBar
import com.intellij.ui.components.JBScrollPane
import com.intellij.ui.mac.foundation.Foundation
import java.awt.Adjustable
import java.awt.Color
import java.awt.Component
import java.awt.EventQueue
import java.awt.Graphics
import java.awt.Insets
import java.awt.event.HierarchyEvent
import java.awt.event.KeyEvent
import java.awt.event.MouseEvent
import javax.swing.DefaultBoundedRangeModel
import javax.swing.JList
import javax.swing.JScrollPane
import javax.swing.border.AbstractBorder

// JB-96. macOS also keeps scroll bars in view while a mouse is connected. That alone does not fix the bar of these
// lists, which would then have a wider margin on the right. Only the person's own choice of "Always" does.
private fun alwaysShown() = runCatching {
    val pool = Foundation.NSAutoreleasePool()
    try {
        val defaults = Foundation.invoke("NSUserDefaults", "standardUserDefaults")
        val choice = Foundation.invoke(defaults, "stringForKey:", Foundation.nsString("AppleShowScrollBars"))
        Foundation.toStringViaUTF8(choice) == "Always"
    } finally {
        pool.drain()
    }
}.getOrDefault(false)

/** The width that text has to leave free for a bar that stays in view. A floating bar needs none. */
internal fun fixedTrack() = if (SystemInfo.isMac && !alwaysShown()) 0 else px(14)

/** Gives a list or card the IDE's scroll bar, floating over its content. [action] is the button at the end of its rows. */
internal fun JBScrollPane.matchSurface(surface: Color, action: RowAction? = null) {
    // JB-16. Keep the viewport stable as results arrive.
    setOverlappingScrollBar(true)
    installListScrollBar(action)
    background = surface
    viewport.background = surface
    verticalScrollBar.background = surface
    horizontalScrollBarPolicy = JScrollPane.HORIZONTAL_SCROLLBAR_NEVER
}

// JB-16. Location reuses the IDE's combo popup and its scroll pane across openings.
internal fun JBScrollPane.installListScrollBar(action: RowAction? = null, mac: Boolean = SystemInfo.isMac,
                                               always: () -> Boolean = ::alwaysShown) {
    val original = verticalScrollBar
    if (original is ListScrollBar) return
    val bar = ListScrollBar(action, mac, always)
    bar.isOpaque = original.isOpaque
    bar.model = original.model
    verticalScrollBar = bar
    val rows = viewport.view as? JList<*>
    if (rows != null) viewportBorder = object : AbstractBorder() {
        // JB-97. A fixed track would cover the corners of a highlighted row. While all rows fit there is no track.
        override fun getBorderInsets(c: Component?, insets: Insets): Insets {
            val room = height - this@installListScrollBar.insets.run { top + bottom }
            insets.set(0, 0, 0, if (bar.isOpaque && rows.preferredSize.height > room) bar.preferredSize.width else 0)
            return insets
        }
    }
    // Detach the old bar's change listener from the shared model.
    original.model = DefaultBoundedRangeModel()
    addMouseWheelListener { event ->
        if (bar.isVisible && !event.isShiftDown && !event.isControlDown && event.preciseWheelRotation != 0.0)
            bar.reveal()
    }
}

// JB-16, JB-96. The IDE makes a bar that stays in view opaque and lets any other float. A floating bar on macOS hides,
// and the IDE treats measuring its track as a scroll, so its first paint waits for a real one.
private class ListScrollBar(private val action: RowAction?, private val mac: Boolean, private val always: (() -> Boolean)?) :
    JBScrollBar(Adjustable.VERTICAL) {
    private var revealed = false
    private var paintedValue: Int? = null
    private var hasPointer = false
    private val hides get() = mac && !isOpaque

    init {
        addHierarchyListener { event ->
            if (event.changeFlags and HierarchyEvent.SHOWING_CHANGED.toLong() != 0L && !isShowing)
                resetVisibility()
        }
        addPropertyChangeListener("opaque") { resetVisibility() }
        // Selection placement and late results can also move the viewport.
        addAdjustmentListener {
            if (!revealed && paintedValue != null && paintedValue != value && EventQueue.getCurrentEvent() is KeyEvent)
                reveal()
        }
    }

    // The IDE's constructor already sets the style, before [mac] and [always] are there.
    override fun setOpaque(opaque: Boolean) = super.setOpaque(opaque && (!mac || always?.invoke() == true))

    // JB-97. Below a floating bar, a row keeps its whole button. The bar takes the pointer right of the button. Its
    // thumb then widens, and the bar keeps the pointer across its full width.
    override fun contains(x: Int, y: Int) = super.contains(x, y) &&
        (isOpaque || hasPointer || action == null || x >= width - action.edge)

    private fun resetVisibility() {
        hasPointer = false
        revealed = false
        paintedValue = null
    }

    fun reveal() {
        if (!hides || revealed) return
        revealed = true
        repaint()
    }

    // A stationary pointer over a newly opened popup must not wake the bar.
    override fun processMouseMotionEvent(event: MouseEvent) {
        reveal()
        super.processMouseMotionEvent(event)
    }

    override fun processMouseEvent(event: MouseEvent) {
        when (event.id) {
            MouseEvent.MOUSE_ENTERED -> hasPointer = true
            MouseEvent.MOUSE_EXITED -> hasPointer = false
            MouseEvent.MOUSE_PRESSED -> reveal()
        }
        super.processMouseEvent(event)
    }

    override fun paintComponent(g: Graphics) {
        if (!hides || revealed) super.paintComponent(g) else paintedValue = value
    }
}
