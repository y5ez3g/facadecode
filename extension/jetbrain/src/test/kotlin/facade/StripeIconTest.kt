package facade

import com.intellij.openapi.actionSystem.ActionButtonComponent
import com.intellij.openapi.util.IconLoader
import com.intellij.openapi.util.ScalableIcon
import com.intellij.ui.BadgeDotProvider
import com.intellij.util.ui.JBUI
import facade.panel.model.Alert
import facade.shared.Words
import facade.terminal.WorkingLight
import org.junit.Assert.*
import org.junit.Test
import java.awt.Color
import java.awt.Component
import java.awt.Graphics
import java.awt.image.BufferedImage
import java.util.Locale
import javax.swing.Icon
import javax.swing.JLabel
import javax.swing.SwingUtilities
import javax.swing.UIManager
import kotlin.math.roundToInt

class StripeIconTest {
    private val plain = IconLoader.getIcon("/icons/facade.svg", javaClass) as ScalableIcon

    @Test fun `JB-9 JB-24 VIEW-5 only the tooltip includes the localized count`() {
        val name = "Facade Code"
        val english = Words(Locale.ENGLISH)
        val chinese = Words(Locale.SIMPLIFIED_CHINESE)
        assertEquals(name, stripeTitle(name, 0, english))
        assertEquals("$name · 1 agent requires attention", stripeTitle(name, 1, english))
        assertEquals("$name · 3 agents require attention", stripeTitle(name, 3, english))
        assertEquals("$name · 12 个 Agent 需要处理", stripeTitle(name, 12, chinese))
    }

    @Test fun `JB-9 JB-24 opening the panel and changing only the count preserve the icon`() {
        val icons = StripeIcons(plain, "Facade Code") { null }
        for (alert in Alert.entries) {
            val normal = icons.icon(false, false, alert, "one")
            if (alert == Alert.NONE) assertSame(plain, normal)
            assertSame(normal, icons.icon(false, true, alert, "one"))
            assertSame(normal, icons.icon(true, false, alert, "two"))
            val selected = icons.icon(true, true, alert, "one")
            assertSame(selected, icons.icon(true, true, alert, "two"))
            assertNotSame(normal, selected)
        }
    }

    @Test fun `JB-9 JB-24 upper right badge keeps its color at every scale and selection`() {
        SwingUtilities.invokeAndWait {
            // Headless IconLoader can substitute a 1 px placeholder for the actual stripe SVG.
            class Glyph(private val factor: Float = 1f) : ScalableIcon {
                override fun getScale() = factor
                override fun scale(scaleFactor: Float) = Glyph(scaleFactor)
                override fun getIconWidth() = (20 * factor).roundToInt()
                override fun getIconHeight() = iconWidth
                override fun paintIcon(c: Component?, g: Graphics, x: Int, y: Int) {
                    g.color = Color.MAGENTA
                    g.fillRect(x, y + iconHeight - 1, 1, 1)
                }
            }
            val glyph = Glyph()
            var tool: String? = null
            val icons = StripeIcons(glyph, "Facade Code") { tool }
            val button = object : JLabel(), ActionButtonComponent {
                override fun getPopState() = ActionButtonComponent.PUSHED
            }.apply { setSize(64, 64) }
            for (scale in listOf(.8f, 1f, 1.25f, 1.5f, 2f)) {
                val base = glyph.scale(scale)
                val dot = requireNotNull(BadgeDotProvider().createShape(base.iconWidth, base.iconHeight, false)).bounds2D
                for (visible in listOf(false, true)) for (interacting in listOf(false, true)) {
                    for (active in listOf("Problems", null, "Facade Code")) {
                        tool = active
                        for (alert in Alert.entries) {
                            val icon = (icons.icon(visible, interacting, alert, "count") as ScalableIcon).scale(scale)
                            assertEquals(base.iconWidth, icon.iconWidth)
                            assertEquals(base.iconHeight, icon.iconHeight)
                            val image = BufferedImage(button.width, button.height, BufferedImage.TYPE_INT_ARGB)
                            val g = image.createGraphics()
                            val x = (button.width - icon.iconWidth) / 2
                            val y = (button.height - icon.iconHeight) / 2
                            try {
                                icon.paintIcon(button, g, x, y)
                            } finally {
                                g.dispose()
                            }
                            assertEquals(Color.MAGENTA.rgb, image.getRGB(x, y + icon.iconHeight - 1))
                            val color = image.getRGB(x + dot.centerX.toInt(), y + dot.centerY.toInt())
                            val where = "scale=$scale visible=$visible interacting=$interacting tool=$active $alert"
                            assertEquals(where, alert == Alert.ATTENTION, color == WorkingLight.yellow.rgb)
                            assertEquals(where, alert == Alert.ERROR, color == WorkingLight.red.rgb)
                        }
                    }
                }
            }
        }
    }

    @Test fun `JB-24 only the stripe extends the IDE selection and yields to another tool window`() {
        SwingUtilities.invokeAndWait {
            val bg = "ToolWindow.Button.selectedBackground"
            val fg = "ToolWindow.Button.selectedForeground"
            val blue = Color(0x216ad8)
            val oldBg = UIManager.put(bg, blue)
            val oldFg = UIManager.put(fg, Color.WHITE)
            try {
                val button = object : JLabel(), ActionButtonComponent {
                    override fun getPopState() = ActionButtonComponent.PUSHED
                }.apply { size = JBUI.size(40, 40) }
                fun pixels(icon: Icon, host: Component): List<Int> {
                    val image = BufferedImage(button.width, button.height, BufferedImage.TYPE_INT_ARGB)
                    val g = image.createGraphics()
                    try {
                        icon.paintIcon(host, g, (button.width - icon.iconWidth) / 2, (button.height - icon.iconHeight) / 2)
                    } finally {
                        g.dispose()
                    }
                    return image.getRGB(0, 0, image.width, image.height, null, 0, image.width).toList()
                }
                var tool: String? = null
                val icon = StripeIcons(plain, "Facade Code") { tool }.icon(true, true, Alert.NONE, "Facade Code")
                val menu = JLabel()
                assertEquals(pixels(plain, menu), pixels(icon, menu))
                assertTrue(blue.rgb in pixels(icon, button))
                tool = "Problems"
                assertEquals(pixels(plain, button), pixels(icon, button))
                tool = "Facade Code"
                assertFalse(blue.rgb in pixels(icon, button))
            } finally {
                UIManager.put(bg, oldBg)
                UIManager.put(fg, oldFg)
            }
        }
    }
}
