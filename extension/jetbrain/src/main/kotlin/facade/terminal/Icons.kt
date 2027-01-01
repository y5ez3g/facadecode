package facade.terminal

import com.intellij.openapi.util.IconLoader
import com.intellij.ui.JBColor
import com.intellij.ui.tabs.JBTabs
import com.intellij.util.IconUtil
import java.awt.Color
import java.awt.Component
import java.awt.Graphics
import java.awt.Graphics2D
import java.awt.Rectangle
import java.awt.RenderingHints
import java.awt.geom.Ellipse2D
import java.awt.geom.Path2D
import java.util.concurrent.ConcurrentHashMap
import javax.swing.Icon
import javax.swing.SwingUtilities

/** JB-9. A round light over a square icon with a clear ring around it. The measures are shares of the icon's size. */
internal class Dot(private val x: Double, private val y: Double, private val radius: Double, private val border: Double) {
    fun shape(size: Int, ring: Boolean): Ellipse2D {
        val reach = size * (if (ring) radius + border else radius)
        return Ellipse2D.Double(size * x - reach, size * y - reach, 2 * reach, 2 * reach)
    }

    /** The icon leaves out the ring, so that any background shows through it. */
    fun paint(icon: Icon, color: Color, c: Component?, graphics: Graphics, x: Int, y: Int) {
        val g = graphics.create() as Graphics2D
        try {
            g.translate(x, y)
            g.setRenderingHint(RenderingHints.KEY_ANTIALIASING, RenderingHints.VALUE_ANTIALIAS_ON)
            g.setRenderingHint(RenderingHints.KEY_STROKE_CONTROL, RenderingHints.VALUE_STROKE_PURE)
            g.color = color
            g.fill(shape(icon.iconWidth, ring = false))
            g.clip(Path2D.Float(Path2D.WIND_EVEN_ODD).apply {
                append(Rectangle(icon.iconWidth, icon.iconHeight), false)
                append(shape(icon.iconWidth, ring = true), false)
            })
            icon.paintIcon(c, g, 0, 0)
        } finally {
            g.dispose()
        }
    }
}

// JB-9, TAB-13. Use the shared tab artwork for both locations at the IDE’s standard icon size.
internal object Icons {
    // JB-9. Both renderers measure the center, radius and clear ring from the same glyph bounds.
    val dot = Dot(13.0 / 16, 13.0 / 16, 3.0 / 16, 1.0 / 16)
    private const val fallback = "robot-pearl.svg"
    private val robot = Regex("facade-[a-z]+")
    private val files = requireNotNull(javaClass.getResourceAsStream("/icons/agents.txt"))
        .bufferedReader().use { it.readLines().toSet() }
    private val cache = ConcurrentHashMap<String, Icon>()

    // JB-9, JB-57. Aliases use the same key in the artwork and the CLI name catalog.
    fun cliKey(id: String) = when (id) {
        "kiro-cli" -> "kiro"
        "agy" -> "antigravity"
        else -> id
    }

    // Resolve against packaged file names so paint never probes the class path.
    internal fun file(key: String, dark: Boolean): String {
        val stem = when {
            robot.matches(key) -> "robot-${key.removePrefix("facade-")}"
            key.startsWith("robot-") -> return fallback
            else -> cliKey(key)
        }
        val theme = if (dark) "dark" else "light"
        return when {
            "$stem.svg" in files -> "$stem.svg"
            "$stem.png" in files -> "$stem.png"
            "$stem-$theme.svg" in files -> "$stem-$theme.svg"
            else -> fallback
        }
    }

    fun panel(key: String, dark: Boolean): Icon = cache.computeIfAbsent(file(key, dark)) {
        IconUtil.resizeSquared(IconLoader.getIcon("/icons/agents/$it", javaClass), 16)
    }
}

// JB-9. A transparent ring follows the native tab background, including hover and selection.
// The badge fits inside the glyph's bounds so a state change never moves the tab.
internal class AgentIcon(private val key: String, private val cli: String, private val light: WorkingLight) : Icon {
    private val glyph get() = Icons.panel(cli, !JBColor.isBright())
    override fun getIconWidth() = glyph.iconWidth
    override fun getIconHeight() = glyph.iconHeight

    override fun paintIcon(c: Component?, g: Graphics, x: Int, y: Int) {
        val icon = glyph
        // The IDE also uses the file icon in navigation bars, search results and recent files.
        if (c == null || !SwingUtilities.isEventDispatchThread() ||
            SwingUtilities.getAncestorOfClass(JBTabs::class.java, c) == null)
            return icon.paintIcon(c, g, x, y)
        val color = light.tab(c, key, Rectangle(x, y, icon.iconWidth, icon.iconHeight))
            ?: return icon.paintIcon(c, g, x, y)
        Icons.dot.paint(icon, color, c, g, x, y)
    }
}
