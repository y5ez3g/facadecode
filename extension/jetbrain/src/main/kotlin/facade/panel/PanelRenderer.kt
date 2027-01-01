package facade.panel

import com.intellij.ui.ColorUtil
import com.intellij.ui.JBColor
import com.intellij.ui.scale.JBUIScale
import facade.drawing.RowAction
import facade.drawing.clipped
import facade.drawing.fadeForAction
import facade.drawing.hoverOverlay
import facade.drawing.px
import facade.panel.model.AgentRow
import facade.panel.model.Alert
import facade.panel.model.Heading
import facade.panel.model.PanelRow
import facade.shared.Words
import facade.terminal.Icons
import facade.terminal.WorkingLight
import java.awt.AlphaComposite
import java.awt.BasicStroke
import java.awt.Color
import java.awt.Component
import java.awt.Font
import java.awt.Graphics
import java.awt.Graphics2D
import java.awt.RenderingHints
import java.awt.geom.Path2D
import javax.accessibility.AccessibleContext
import javax.accessibility.AccessibleState
import javax.accessibility.AccessibleStateSet
import javax.swing.Icon
import javax.swing.JLabel
import javax.swing.JList
import javax.swing.ListCellRenderer
import javax.swing.SwingUtilities
import javax.swing.UIManager
import kotlin.math.min

// JB-12. The name's allocated width determines the task origin, independent of the last glyph that fits.
internal fun nameSpace(available: Int, natural: Int) = min(natural, (available.coerceAtLeast(0) * 3) / 5)

// JB-13. The labels keep their resting width even while the action is visible.
internal fun textEnd(width: Int, menuVisible: Boolean) =
    if (menuVisible) RowAction.PANEL.start(width) else width - px(13)

// JB-5, JB-9. One native renderer for all rows. Fixed metrics let Swing skip measuring offscreen items.
internal class PanelRenderer(private val words: Words, private val light: WorkingLight = WorkingLight()) :
    JLabel(), ListCellRenderer<PanelRow> {
    var activeId: String? = null
    var hover: String? = null
    var menu: String? = null
    /** The row that an open popup belongs to, such as its details. */
    var held: String? = null
    var overButton = false
    var keyboard = true
    private lateinit var row: PanelRow
    private var focused = false
    private lateinit var small: Font
    private lateinit var headingFont: Font
    private val whitespace = Regex("\\s+")

    // JB-54. Swing asks the shared renderer for each accessible child. Resolve the
    // description on demand so ordinary painting does not format a relative age.
    fun label(value: PanelRow) = value.label(words) { words.cliName(Icons.cliKey(it)) }

    override fun getAccessibleContext(): AccessibleContext {
        if (accessibleContext == null) accessibleContext = object : AccessibleJLabel() {
            override fun getAccessibleName() = if (::row.isInitialized) label(row) else super.getAccessibleName()
            override fun getAccessibleDescription() = if (::row.isInitialized)
                (row as? AgentRow)?.details(words)?.joinToString(" · ") { it.label } else null

            override fun getAccessibleStateSet(): AccessibleStateSet {
                val states = super.getAccessibleStateSet()
                val heading = if (::row.isInitialized) row as? Heading else null
                if (heading != null) {
                    states.add(AccessibleState.EXPANDABLE)
                    states.add(if (heading.folded) AccessibleState.COLLAPSED else AccessibleState.EXPANDED)
                }
                return states
            }
        }
        return accessibleContext
    }

    override fun getListCellRendererComponent(list: JList<out PanelRow>, value: PanelRow, index: Int,
                                               selected: Boolean, focus: Boolean): Component {
        row = value
        focused = focus && keyboard && hover == null && menu == null && held == null
        if (!::small.isInitialized || font != list.font) {
            font = list.font
            small = font.deriveFont(font.size2D * 12 / 13)
            headingFont = small.deriveFont(Font.BOLD)
        }
        background = list.background
        foreground = list.foreground
        return this
    }

    override fun paintComponent(graphics: Graphics) {
        val g = graphics.create() as Graphics2D
        try {
            g.setRenderingHint(RenderingHints.KEY_ANTIALIASING, RenderingHints.VALUE_ANTIALIAS_ON)
            g.color = background
            g.fillRect(0, 0, width, height)
            val active = row is AgentRow && row.key == activeId
            // JB-13. Paint the row, disclosure and More from one interaction state per frame.
            val highlighted = focused || (menu ?: held ?: hover) == row.key
            val overlay = when {
                active -> UIManager.getColor("Tree.selectionBackground") ?: JBColor(0x3574f0, 0x2e436e)
                highlighted -> hoverOverlay(background)
                else -> background
            }
            // JB-9. A translucent hover color cannot mask the icon under the dot. Use the
            // same opaque result for both the row and the ring so the glyph never bleeds through.
            val fill = if (overlay.alpha == 255) overlay else ColorUtil.alphaBlending(overlay, background)
            val ink = if (active) UIManager.getColor("Tree.selectionForeground") ?: foreground else foreground
            // JB-58. The task is quieter than the name, unless the theme's surface makes it hard to read.
            val quiet = if (active) ColorUtil.alphaBlending(Color(ink.red, ink.green, ink.blue, 218), fill)
                else JBColor(0x646971, 0xa8adbd)
            val contrast = ColorUtil.getContrast(quiet, fill)
            val muted = if (contrast < 4.5 && ColorUtil.getContrast(ink, fill) > contrast) ink else quiet
            val inset = px(5)
            if (active || highlighted) {
                g.color = fill
                g.fillRoundRect(inset, 0, width - inset * 2, height, px(10), px(10))
            }
            when (val item = row) {
                is Heading -> heading(g, item, muted, fill, highlighted)
                is AgentRow -> {
                    agent(g, item, ink, muted, fill)
                    if (highlighted) fadeForAction(g, RowAction.PANEL.start(width), width - px(10),
                        0, height, fill, px(35))
                }
            }
            if (highlighted) {
                RowAction.PANEL.paint(this, g, 0, height, ink,
                    (overButton && hover == row.key) || menu == row.key)
            }
        } finally {
            g.dispose()
        }
    }

    private fun text(g: Graphics2D, content: String, left: Int, room: Int, color: Color): String {
        val fm = g.fontMetrics
        val shown = clipped(content, fm, room)
        g.color = color
        g.drawString(shown, left, (height - fm.height) / 2 + fm.ascent)
        return shown
    }

    private fun heading(g: Graphics2D, head: Heading, muted: Color, fill: Color, highlighted: Boolean) {
        g.font = headingFont
        val label = head.title(words)
        val x = px(13)
        // JB-9, JB-13. Only the disclosure follows the title. Status never changes its width.
        val disclosure = head.folded || highlighted
        val arrowSpace = if (head.folded) px(12) else 0
        val available = textEnd(width, false) - x - arrowSpace
        val shown = text(g, label, x, available, muted)
        val natural = x + g.fontMetrics.stringWidth(shown) + px(8)
        val center = minOf(natural, textEnd(width, highlighted) - px(3))
        // Keep a short heading intact. If its last letters would run into the arrow,
        // fade before both glyphs and paint the arrow at full contrast.
        if (highlighted && natural > center) {
            fadeForAction(g, RowAction.PANEL.start(width), width - px(10), 0, height, fill, x, center)
        }
        if (disclosure && center >= x + px(3)) {
            val y = height / 2
            val r = px(3).toDouble()
            val arrow = Path2D.Float().apply {
                moveTo(-r / 2, -r)
                lineTo(r / 2, 0.0)
                lineTo(-r / 2, r)
            }
            g.stroke = BasicStroke(JBUIScale.scale(1.25f), BasicStroke.CAP_ROUND, BasicStroke.JOIN_ROUND)
            val old = g.transform
            g.translate(center, y)
            if (!head.folded) g.rotate(Math.PI / 2)
            g.draw(arrow)
            g.transform = old
        }
    }

    private fun agent(g: Graphics2D, item: AgentRow, ink: Color, muted: Color, fill: Color) {
        val old = g.composite
        if (item.offline) g.composite = AlphaComposite.SrcOver.derive(.56f)
        val icon = Icons.panel(item.icon, ink.red > 180)
        if (!item.offline && item.icon in monochrome) g.composite = AlphaComposite.SrcOver.derive(.84f)
        val iconX = px(13) + (px(16) - icon.iconWidth) / 2
        val iconY = (height - icon.iconHeight) / 2
        icon.paintIcon(this, g, iconX, iconY)
        if (!item.offline) g.composite = old
        when (item.alert) {
            Alert.ERROR -> dot(g, icon, iconX, iconY, fill, WorkingLight.red)
            Alert.ATTENTION -> dot(g, icon, iconX, iconY, fill, WorkingLight.yellow)
            Alert.NONE -> if (WorkingLight.busy(item.state, item.offline)) dot(g, icon, iconX, iconY, fill, null)
        }
        g.font = font
        val x = px(35)
        val end = textEnd(width, false)
        val name = item.name.replace(whitespace, " ")
        val fm = g.fontMetrics
        val suffix = if (item.tag.isEmpty()) "" else " · " + item.tag
        val tagWidth = fm.stringWidth(suffix)
        // JB-12, JB-13, JB-53. Compute the task origin once. Keep a distinguishing marker
        // clear of the action even on a row with no task. Fit the original again on resize.
        val natural = fm.stringWidth(name) + tagWidth
        val clear = (textEnd(width, true) - x).coerceAtLeast(0)
        val summary = item.task
        val minimum = item.marker?.let { fm.stringWidth(it.minimum) } ?: 0
        val span = when {
            summary.isNotBlank() -> maxOf(nameSpace(clear, natural), min(minimum, clear))
            suffix.isNotEmpty() -> min(natural, clear)
            else -> min(natural, (end - x).coerceAtLeast(0))
        }
        when {
            suffix.isEmpty() -> text(g, name, x, span, ink)
            tagWidth + fm.stringWidth("…") <= span -> {
                text(g, name, x, span - tagWidth, ink)
                text(g, suffix, x + span - tagWidth, tagWidth, ink)
            }
            fm.stringWidth(item.tag) <= span -> text(g, item.tag, x, span, ink)
            else -> {
                val marker = item.marker?.text ?: item.tag
                // On the narrowest rows prefer the host to a short ID shared by all these Pins.
                text(g, if (minimum > span) marker.substringAfter('@') else marker, x, span, ink)
            }
        }
        g.font = small
        val task = x + span + px(6)
        text(g, summary.replace(whitespace, " "), task, end - task, muted)
        g.composite = old
    }

    // JB-9. Paint the clear ring in the actual row color, even under a translucent working light.
    private fun dot(g: Graphics2D, icon: Icon, x: Int, y: Int, fill: Color, steady: Color?) {
        val ring = Icons.dot.shape(icon.iconWidth, ring = true)
        val lamp = Icons.dot.shape(icon.iconWidth, ring = false)
        val color = steady ?: run {
            val list = SwingUtilities.getAncestorOfClass(JList::class.java, this)
            val rect = ring.bounds.apply { translate(x, y) }
            light.color(list, if (list == null) rect else SwingUtilities.convertRectangle(this, rect, list))
        }
        g.translate(x, y)
        g.color = fill
        g.fill(ring)
        g.color = color
        g.fill(lamp)
        g.translate(-x, -y)
    }

    private companion object {
        val monochrome = setOf("codex", "opencode", "grok", "copilot")
    }
}
