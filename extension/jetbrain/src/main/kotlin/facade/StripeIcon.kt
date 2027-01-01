package facade

import com.intellij.ide.HelpTooltip
import com.intellij.ide.ui.UISettings
import com.intellij.openapi.actionSystem.ActionButtonComponent
import com.intellij.openapi.actionSystem.ActionToolbar
import com.intellij.openapi.actionSystem.impl.IdeaActionButtonLook
import com.intellij.openapi.util.ScalableIcon
import com.intellij.ui.JBColor
import com.intellij.ui.icons.toStrokeIcon
import com.intellij.util.IconUtil
import com.intellij.util.ui.JBInsets
import com.intellij.util.ui.JBUI
import com.intellij.util.ui.JBValue
import facade.panel.model.Alert
import facade.shared.Words
import facade.terminal.Dot
import facade.terminal.WorkingLight
import java.awt.Component
import java.awt.Graphics
import java.awt.Rectangle
import java.lang.ref.WeakReference
import java.util.function.Supplier
import javax.swing.Icon
import javax.swing.JComponent
import javax.swing.UIManager

// JB-9, VIEW-5. Only the button's native tooltip reports the filtered total.
internal fun stripeTitle(name: String, count: Int, words: Words): String {
    if (count == 0) return name
    val attention = if (count == 1) words.t("1 agent requires attention")
        else words.t("{0} agents require attention", count.toString())
    return "$name · $attention"
}

// JB-24. IntelliJ also uses the stripe title in the panel header. Bind the count to the
// button's existing tooltip instead. The IDE can replace the button on a theme or density change.
private class StripeTooltip(var text: String) : Supplier<String> {
    private var bound = WeakReference<HelpTooltip>(null)
    override fun get() = text

    fun bind(button: JComponent) {
        val tip = HelpTooltip.getTooltipFor(button) ?: return
        if (bound.get() !== tip) {
            tip.setTitle(this)
            bound = WeakReference(tip)
        }
    }
}

// JB-9, JB-24. Cache one icon for each combination. A count change alone updates the tooltip.
internal class StripeIcons(
    private val plain: Icon,
    private val id: String,
    private val activeTool: () -> String?
) {
    private val tooltip = StripeTooltip(id)
    private val normal = variants(extend = false)
    private val selected = variants(extend = true)

    private fun variants(extend: Boolean) = Alert.entries.associateWith { alert ->
        when (alert) {
            Alert.ERROR -> StripeIcon(extend, WorkingLight.red)
            Alert.ATTENTION -> StripeIcon(extend, WorkingLight.yellow)
            Alert.NONE -> if (extend) StripeIcon(true, null) else plain
        }
    }

    fun icon(visible: Boolean, interacting: Boolean, alert: Alert, title: String): Icon {
        tooltip.text = title
        return (if (visible && interacting) selected else normal).getValue(alert)
    }

    // JB-24. Activating the tool window would send keystrokes back to the list. Extend
    // selection only on the button when focus belongs to an agent terminal or popup.
    private inner class StripeIcon(
        private val extend: Boolean,
        private val badge: JBColor?,
        private val glyph: Icon = plain
    ) : ScalableIcon {
        override fun getIconWidth() = glyph.iconWidth
        override fun getIconHeight() = glyph.iconHeight
        override fun getScale() = (glyph as? ScalableIcon)?.scale ?: 1f
        override fun scale(scaleFactor: Float) = StripeIcon(extend, badge,
            (plain as? ScalableIcon)?.scale(scaleFactor) ?: IconUtil.scale(plain, null, scaleFactor))

        override fun paintIcon(c: Component?, g: Graphics, x: Int, y: Int) {
            // Search results and custom action toolbars can use this same icon.
            if (c !is JComponent || c !is ActionButtonComponent || ActionToolbar.findToolbarBy(c) != null)
                return glyph.paintIcon(c, g, x, y)
            tooltip.bind(c)
            val active = activeTool()
            val highlight = active == id || (extend && active == null)
            val background = UIManager.getColor("ToolWindow.Button.selectedBackground")
            val foreground = UIManager.getColor("ToolWindow.Button.selectedForeground")
            if (!highlight || foreground == null || background == null) return badged(glyph, c, g, x, y)

            // Native focus already paints the background. At fractional zoom the two sides
            // can round differently, so use the theme's button insets for this rectangle.
            if (active == null) {
                val bounds = Rectangle(c.size)
                JBInsets.removeFrom(bounds, c.insets)
                val side = if (2 * x + iconWidth > c.width) "left" else "right"
                val common = JBUI.insets("StripeToolbar.Button.iconPadding", JBUI.insets(5))
                val padding = JBUI.insets("StripeToolbar.Button.${side}StripeIcon.padding", common)
                JBInsets.removeFrom(bounds, padding)
                if (bounds.contains(x, y, iconWidth, iconHeight)) look.paintLookBackground(g, bounds, background)
                else return badged(glyph, c, g, x, y)
            }
            // Tint only the logo. The badge keeps the panel's color on the selected background.
            badged(toStrokeIcon(glyph, foreground), c, g, x, y)
        }

        private fun badged(icon: Icon, c: Component, g: Graphics, x: Int, y: Int) =
            if (badge == null) icon.paintIcon(c, g, x, y) else dot.paint(icon, badge, c, g, x, y)
    }

    private companion object {
        // Where the IDE draws its own badges, on an icon of 20.
        val dot = Dot(16.5 / 20, 3.5 / 20, 3.5 / 20, 1.5 / 20)
        val look = object : IdeaActionButtonLook() {
            override fun getButtonArc() = JBValue.UIInteger("Button.ToolWindow.arc",
                if (UISettings.instanceOrNull?.compactMode == true) 8 else 12)
        }
    }
}
