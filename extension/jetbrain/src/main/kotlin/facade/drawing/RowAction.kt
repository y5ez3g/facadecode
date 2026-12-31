package facade.drawing

import com.intellij.icons.AllIcons
import java.awt.Color
import java.awt.Component
import java.awt.Graphics
import java.awt.Graphics2D
import java.awt.LinearGradientPaint
import java.awt.RenderingHints
import javax.swing.Icon

// JB-13, JB-16, JB-18, JB-28. Keep the same 24 px target on short and long
// lists. Only the button needs that space, never the labels.
internal enum class RowAction(private val icon: Icon, private val inset: Int, private val rowHeight: () -> Int) {
    PANEL(AllIcons.Actions.More, 5, { px(26) }),
    MACHINE(AllIcons.Actions.More, 8, ::pickerRowHeight),
    WORKTREE(AllIcons.General.Add, 6, ::pickerRowHeight);

    /** JB-97. The space right of the button: the inset of the row's highlight and the gap above and below the button. */
    val edge get() = px(inset) + (rowHeight() - px(20)) / 2

    fun end(width: Int) = width - edge
    fun start(width: Int) = end(width) - px(24)
    fun left(width: Int) = end(width) - px(20)
    fun fadeStart(width: Int) = start(width) - px(ACTION_FADE)
    fun hit(x: Int, width: Int) = x >= start(width) && x < end(width)

    // Paint after the labels so revealing the icon never asks the layout to refit text.
    fun paintInPicker(owner: Component, graphics: Graphics, top: Int, height: Int, ink: Color,
                      fill: Color, hot: Boolean) {
        // Location text can extend past the hit area. Fade through the last label pixel.
        fadeForAction(graphics, start(owner.width), owner.width - px(12), top, height, fill, px(12))
        paint(owner, graphics, top, height, ink, hot)
    }

    fun paint(owner: Component, graphics: Graphics, top: Int, height: Int, ink: Color, hot: Boolean) {
        val g = graphics.create() as Graphics2D
        try {
            val size = px(20)
            val x = left(owner.width)
            if (hot) {
                g.setRenderingHint(RenderingHints.KEY_ANTIALIASING, RenderingHints.VALUE_ANTIALIAS_ON)
                g.color = Color(ink.red, ink.green, ink.blue, 30)
                g.fillRoundRect(x, top + (height - size) / 2, size, size, px(8), px(8))
            }
            icon.paintIcon(owner, g, x + (size - icon.iconWidth) / 2, top + (height - icon.iconHeight) / 2)
        } finally {
            g.dispose()
        }
    }
}

private const val ACTION_FADE = 18

private fun fadeColor(fill: Color, alpha: Int) = Color(fill.red, fill.green, fill.blue, alpha)

// JB-13, JB-18, JB-28. Only the last 18 logical pixels before the action fade. The row already
// has its final fill. Painting that color back over the text also preserves subpixel edges.
internal fun fadeForAction(graphics: Graphics, action: Int, right: Int, top: Int, height: Int,
                           fill: Color, left: Int, disclosure: Int? = null) {
    val end = disclosure?.minus(px(7)) ?: action
    val start = end - px(ACTION_FADE)
    val from = maxOf(start, left)
    if (right <= from || !graphics.hitClip(from, top, right - from, height)) return
    val g = graphics.create() as Graphics2D
    try {
        g.paint = LinearGradientPaint(start.toFloat(), 0f, end.toFloat(), 0f,
            floatArrayOf(0f, .25f, .5f, .75f, 1f),
            arrayOf(fadeColor(fill, 0), fadeColor(fill, 40), fadeColor(fill, 128), fadeColor(fill, 215), fill))
        g.fillRect(from, top, right - from, height)
    } finally {
        g.dispose()
    }
}
