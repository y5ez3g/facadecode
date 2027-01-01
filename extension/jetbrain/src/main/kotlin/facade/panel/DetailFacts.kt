package facade.panel

import com.intellij.openapi.util.IconLoader
import com.intellij.ui.JBColor
import com.intellij.util.ui.JBUI
import com.intellij.util.ui.UIUtil
import facade.drawing.PathHint
import facade.drawing.PathHover
import facade.drawing.clipped
import facade.drawing.fixedTrack
import facade.drawing.pathHint
import facade.drawing.px
import facade.panel.model.Detail
import java.awt.BorderLayout
import java.awt.Dimension
import javax.swing.BoxLayout
import javax.swing.JLabel
import javax.swing.JPanel
import javax.swing.JTextArea
import javax.swing.SwingConstants

// JB-72. Use the original text and icon. The accessible label can have an extra prefix.
internal fun Detail.hint(shown: String, shownContext: String): PathHint? =
    if (icon == "worktree" || shown != text || shownContext != context) pathHint(icon, path.ifBlank { text })
    else null

// JB-72. The address wraps so that it can be copied in full. Each value remains selectable.
internal class DetailFacts(private val track: () -> Int = ::fixedTrack) : JPanel() {
    private var current = emptyList<Detail>()
    private var panelWidth = 0
    var popupSize = Dimension()
        private set

    init {
        layout = BoxLayout(this, BoxLayout.Y_AXIS)
        border = JBUI.Borders.empty(8, 10)
        background = JBColor.namedColor("Popup.background", JBColor(0xffffff, 0x25262a))
    }

    fun update(facts: List<Detail>, width: Int) {
        if (current == facts && panelWidth == width) return
        val rebuild = current.map { it.icon } != facts.map { it.icon }
        if (rebuild) {
            removeAll()
            facts.forEach { add(FactLine(it.icon)) }
        }
        val inner = width - insets.left - insets.right
        val limit = px(320)
        fun measure(room: Int): Int {
            var height = insets.top + insets.bottom
            for ((index, fact) in facts.withIndex()) {
                val line = getComponent(index) as FactLine
                if (rebuild || line.preferredSize.width != room || current[index] != fact)
                    line.fit(fact, room)
                height += line.preferredSize.height
            }
            return height
        }
        // JB-97. Only a card that scrolls leaves space for a bar that stays in view.
        var height = measure(inner)
        if (height > limit) height = measure(inner - track())
        current = facts
        panelWidth = width
        preferredSize = Dimension(width, height)
        popupSize = Dimension(width, minOf(height, limit))
        revalidate()
        repaint()
    }

    private class FactLine(icon: String) : JPanel(BorderLayout(px(6), 0)) {
        private val value = wrapped()
        private val context = JLabel().apply {
            font = UIUtil.getLabelFont()
            foreground = JBColor(0x656b76, 0xa8adbd)
            putClientProperty("html.disable", true)
        }
        private var hint: PathHint? = null
        private val valueHover = PathHover(value) { hint }
        private val contextHover = PathHover(context) { if (it.x < context.preferredSize.width) hint else null }
        private val content = JPanel(BorderLayout(px(4), 0)).apply {
            isOpaque = false
            add(value, BorderLayout.WEST)
            add(context, BorderLayout.CENTER)
        }

        init {
            isOpaque = false
            border = JBUI.Borders.empty(3, 0)
            add(JLabel(IconLoader.getIcon("/icons/detail-$icon.svg", javaClass)).apply {
                verticalAlignment = SwingConstants.TOP
            }, BorderLayout.WEST)
            add(content, BorderLayout.CENTER)
        }

        fun fit(fact: Detail, width: Int) {
            val room = (width - px(22)).coerceAtLeast(1)
            val metrics = value.getFontMetrics(value.font)
            val wrap = fact.icon == "tag"
            value.lineWrap = wrap
            val shown = if (wrap) fact.text else clipped(fact.text, metrics, room - px(2))
            if (value.text != shown) {
                value.text = shown
                value.caretPosition = 0
            }
            value.accessibleContext.accessibleName = fact.label
            value.preferredSize = null
            if (wrap) value.setSize(room, Short.MAX_VALUE.toInt())
            val h = value.preferredSize.height.coerceAtLeast(px(16))
            val used = if (fact.context.isEmpty()) room else minOf(room, value.preferredSize.width + px(1))
            value.preferredSize = Dimension(used, h)
            context.text = clipped(fact.context, metrics, room - used - px(4))
            context.isVisible = context.text.isNotEmpty()
            // JB-8, JB-20. A complete name and parent are sufficient. A worktree shows
            // its repository here, which cannot tell the reader where it is checked out.
            valueHover.hide()
            contextHover.hide()
            hint = fact.hint(shown, context.text)
            val size = Dimension(width, h + insets.top + insets.bottom)
            preferredSize = size
            maximumSize = size
            minimumSize = size
        }
    }
}

internal fun wrapped() = JTextArea().apply {
    font = UIUtil.getLabelFont()
    foreground = UIUtil.getLabelForeground()
    isOpaque = false
    isEditable = false
    lineWrap = true
    wrapStyleWord = true
}
