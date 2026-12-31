package facade.pickers

import com.intellij.icons.AllIcons
import com.intellij.openapi.util.IconLoader
import com.intellij.ui.ColorUtil
import com.intellij.ui.components.JBLabel
import com.intellij.util.ui.UIUtil
import facade.drawing.PathHint
import facade.drawing.clipped
import facade.drawing.pathHint
import facade.drawing.pickerRowHeight
import facade.drawing.px
import facade.launch.LaunchPlace
import facade.launch.LocationLabel
import java.awt.Color
import java.awt.Dimension
import java.awt.Font
import java.awt.FontMetrics
import javax.swing.Icon
import javax.swing.JPanel

// JB-19. A proposed branch has a source directory but no new checkout yet.
internal fun LaunchPlace.hint(truncated: Boolean): PathHint? {
    val source = folder ?: return null
    if (!truncated && label.icon != "worktree") return null
    return pathHint(label.icon, source.path)
}

// JB-16, JB-28. Keep one muted style across location, session and machine rows.
internal fun secondaryInk(ink: Color, selected: Boolean) =
    ColorUtil.mix(UIUtil.getContextHelpForeground(), ink, if (selected) .55 else .28)

// JB-16. One gap between differently styled labels. Two facts in the muted label still need a separator.
internal val pickerGap get() = px(8)
internal val LocationLabel.detail get() = listOf(context, machine).filter(String::isNotBlank).joinToString(" · ")

internal data class LocationText(val primary: String, val secondary: String) {
    val gap get() = if (secondary.isEmpty()) 0 else pickerGap
    fun width(metrics: FontMetrics) = metrics.stringWidth(primary) + gap + metrics.stringWidth(secondary)
    fun clippedFrom(label: LocationLabel) = primary != label.name || secondary != label.detail
}

// Keep the remote host and the nearest parent before shortening the name. The split is also
// used to measure visible hit areas for path hints (JB-16, JB-19, JB-20).
internal fun LocationLabel.fit(metrics: FontMetrics, room: Int): LocationText {
    val full = LocationText(name, detail)
    if (full.width(metrics) <= room) return full
    val width = metrics::stringWidth
    val budget = room - pickerGap
    val remaining = budget - width(name)
    val host = if (machine.isBlank()) "" else " · $machine"
    var short = detail
    for (i in 1 until context.length) {
        if (context[i] != '/' && context[i] != '\\') continue
        short = "…" + context.substring(i) + host
        if (width(short) <= remaining) return LocationText(name, short)
    }
    val available = budget - minOf(width(name), width("00000…"))
    val tail = when {
        width(full.secondary) <= available -> full.secondary
        width(short) <= available -> short
        machine.isNotEmpty() && width(machine) <= available -> machine
        available < width("000…") -> ""
        else -> clipped(machine.ifEmpty { context }, metrics, maxOf(available * 2 / 3, remaining))
    }
    val left = if (tail.isEmpty()) room else budget - width(tail)
    return LocationText(clipped(name, metrics, left), tail)
}

// JB-16. The filter, launch target and location list share the same line.
internal class LocationCell(private val dropdown: Boolean = false) : JPanel(null) {
    var truncated = false
        private set

    private fun label() = JBLabel().apply {
        putClientProperty("html.disable", true)
        isOpaque = false
    }.also(::add)

    private val icons = mutableMapOf<String, Icon>()
    private val title = label()
    private val detail = label()
    private var value: LocationLabel? = null

    private fun icon(value: LocationLabel) = if (value.icon == "add") AllIcons.General.Add
        else icons.getOrPut(value.icon) { IconLoader.getIcon("/icons/detail-${value.icon}.svg", javaClass) }

    private val iconGap = px(8)

    fun textWidth(value: LocationLabel, width: Int) =
        width - insets.left - insets.right - icon(value).iconWidth - iconGap

    fun bind(value: LocationLabel, font: Font, ink: Color, selected: Boolean) {
        this.value = value
        title.font = font
        title.foreground = ink
        title.icon = icon(value)
        title.iconTextGap = iconGap
        detail.font = font
        detail.foreground = secondaryInk(ink, selected)
        getAccessibleContext().accessibleName = value.toString()
        revalidate()
        repaint()
    }

    override fun getPreferredSize(): Dimension {
        if (isPreferredSizeSet) return super.getPreferredSize()
        val metrics = title.getFontMetrics(title.font)
        val text = value?.let { LocationText(it.name, it.detail).width(metrics) } ?: 0
        val height = insets.top + maxOf(px(16), metrics.height) + insets.bottom
        return Dimension(insets.left + px(24) + text + insets.right,
            if (dropdown) maxOf(height, pickerRowHeight()) else height)
    }

    override fun doLayout() {
        val location = value ?: return
        val room = (width - insets.left - insets.right).coerceAtLeast(0)
        val metrics = title.getFontMetrics(title.font)
        val icon = title.icon.iconWidth + title.iconTextGap
        val text = location.fit(metrics, room - icon)
        val (primary, secondary) = text
        truncated = text.clippedFrom(location)
        title.text = primary
        detail.text = secondary
        val first = minOf(room, icon + metrics.stringWidth(primary))
        title.setBounds(insets.left, 0, first, height)
        val start = (first + text.gap).coerceAtMost(room)
        detail.setBounds(insets.left + start, 0, room - start, height)
    }
}
