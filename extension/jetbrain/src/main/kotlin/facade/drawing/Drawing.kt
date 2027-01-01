package facade.drawing

import com.intellij.ui.ColorUtil
import com.intellij.ui.JBColor
import com.intellij.ui.scale.JBUIScale
import com.intellij.util.ui.JBUI
import java.awt.Color
import java.awt.FontMetrics
import java.text.BreakIterator
import javax.swing.UIManager

internal fun px(value: Int) = JBUIScale.scale(value)

internal fun pickerRowHeight() = maxOf(px(28), JBUI.CurrentTheme.List.rowHeight() + px(4))

// JB-7, JB-18. This gap stays visible even at the end of a long list.
internal const val LIST_BOTTOM = 8

internal fun clipped(text: String, metrics: FontMetrics, room: Int): String {
    if (room <= 0 || text.isEmpty()) return ""
    if (metrics.stringWidth(text) <= room) return text
    val budget = room - metrics.stringWidth("…")
    if (budget < 0) return ""
    // JB-12. Measure whole characters only. Part of an emoji can be wider than all of it.
    val chars = BreakIterator.getCharacterInstance().apply { setText(text) }
    var fits = 0
    var over = text.length
    while (true) {
        val middle = chars.preceding((fits + over) / 2 + 1)
        val next = if (middle > fits) middle else chars.following(fits)
        if (next >= over) break
        if (metrics.stringWidth(text.substring(0, next)) <= budget) fits = next else over = next
    }
    return text.substring(0, fits).trimEnd() + "…"
}

// JB-13, JB-16. The translucent tree hover nearly disappears on white. Blend
// the same theme color over each surface, since popups and panels differ.
internal fun hoverOverlay(surface: Color): Color =
    if (ColorUtil.isDark(surface)) JBColor.namedColor("Tree.hoverBackground", JBColor(0xe9ecf1, 0x34363b))
    else UIManager.getColor("Tree.selectionInactiveBackground") ?: JBColor(0xe9eaee, 0x33353b)
