package facade.pickers

import com.intellij.ui.components.JBScrollPane
import com.intellij.util.ui.JBUI
import facade.drawing.LIST_BOTTOM
import facade.drawing.RowAction
import facade.drawing.matchSurface
import facade.drawing.px
import java.awt.Dimension
import java.awt.Point

// JB-7, JB-27. Keep the opening position independent of the number of results.
internal fun pickerOrigin(frame: Dimension, width: Int) =
    Point(((frame.width - width) / 2).coerceAtLeast(0), (frame.height / 2 - px(185)).coerceAtLeast(px(12)))

// JB-28, JB-29. All child inputs share one origin. A long machine list fits
// below that origin, starting farther down the frame than a top-level list.
internal fun inputWidth(frame: Dimension) = minOf(px(400), (frame.width - px(36)).coerceAtLeast(px(180)))
internal fun inputOrigin(parentWidth: Int, width: Int) = Point((parentWidth - width) / 2, px(60))

// JB-27. Allow a roughly 4:3 popup at the standard width, including the IDE's title.
// A smaller frame also needs room for the native title and the bottom window margin.
internal fun pickerLimits(frame: Dimension, child: Boolean = false): Dimension {
    val parent = minOf(px(544), (frame.width - px(36)).coerceAtLeast(px(180)))
    val width = if (child) inputWidth(frame) else parent
    val offset = if (child) inputOrigin(parent, width).y else 0
    val below = frame.height - pickerOrigin(frame, parent).y - offset
    return Dimension(width, (below - px(65)).coerceIn(px(80), px(368)))
}

// JB-16, JB-27. A caption or divider always travels with its first selectable row.
internal fun pickerRowsHeight(space: Int, count: Int, rowHeight: Int, header: (Int) -> Int): Int {
    var used = 0
    for (index in 0 until minOf(10, count)) {
        val next = used + header(index) + rowHeight
        if (next > space) break
        used = next
    }
    return if (used > 0) used else minOf(rowHeight, space.coerceAtLeast(1))
}

internal fun JBScrollPane.pickerSurface(top: Int = 0, action: RowAction? = null) {
    border = JBUI.Borders.empty(top, 0, LIST_BOTTOM, 0)
    matchSurface(JBUI.CurrentTheme.Popup.BACKGROUND, action)
}
