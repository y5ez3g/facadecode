package facade.terminal

import com.intellij.openapi.util.SystemInfo
import com.intellij.ui.JBColor
import com.intellij.ui.mac.foundation.Foundation
import facade.framework.AgentState
import facade.workspace.Roster
import java.awt.Color
import java.awt.Component
import java.awt.GraphicsEnvironment
import java.awt.Rectangle
import java.awt.Toolkit
import java.util.WeakHashMap
import javax.swing.SwingUtilities
import javax.swing.Timer
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.roundToInt

// JB-9. The panel and editor tabs share a frame. Only painting a visible green dot requests
// another one. A folded group, a closed tab or a hidden window needs no special teardown.
internal class WorkingLight(private val reduced: Boolean = reducedMotion()) {
    private val dirty = mutableMapOf<Component, Rectangle>()
    private val tabs = WeakHashMap<Component, String>()
    private var lights = emptyMap<String, Signal>()
    private var closed = false
    private var alpha = 255
    private val timer = Timer(33) {
        alpha = opacity(System.nanoTime() / 1_000_000L)
        dirty.forEach { (c, r) -> if (c.isShowing) c.repaint(r.x, r.y, r.width, r.height) }
        dirty.clear()
    }.apply { isRepeats = false }

    // JB-9. Take all agents, including rows outside the filter. Compare the visible signal
    // so a question turning into an error repaints but starting to work stays on the same frame.
    fun update(roster: Roster) {
        val next = buildMap {
            for (agent in roster.all) {
                signal(agent.state, roster.offline(agent))?.let { put(agent.key, it) }
            }
        }
        val previous = lights
        if (next == previous) return
        lights = next
        tabs.forEach { (component, key) -> if (next[key] != previous[key]) component.repaint() }
    }

    fun tab(component: Component?, key: String, bounds: Rectangle): Color? {
        // Remember idle tabs too. Their first dot has no animation frame to wake them up.
        if (component != null && SwingUtilities.isEventDispatchThread() && component.isShowing) tabs[component] = key
        return when (lights[key]) {
            Signal.GREEN -> color(component, bounds)
            Signal.YELLOW -> yellow
            Signal.RED -> red
            null -> null
        }
    }

    fun color(component: Component?, bounds: Rectangle): Color {
        if (reduced || closed || component == null || !component.isShowing || !SwingUtilities.isEventDispatchThread())
            return green
        dirty.getOrPut(component) { bounds }.add(bounds)
        if (!timer.isRunning) timer.start()
        return Color(green.red, green.green, green.blue, alpha)
    }

    fun close() {
        closed = true
        timer.stop()
        dirty.clear()
        tabs.clear()
        lights = emptyMap()
    }

    private enum class Signal { GREEN, YELLOW, RED }

    companion object {
        val yellow = JBColor(0xb87c00, 0xecca72)
        val red = JBColor(0xd83b30, 0xf48771)
        val green = JBColor(0x338341, 0x89d185)

        fun busy(state: AgentState, offline: Boolean) = signal(state, offline) == Signal.GREEN

        private fun signal(state: AgentState, offline: Boolean): Signal? = when {
            offline -> null
            state == AgentState.STARTING || state == AgentState.WORKING -> Signal.GREEN
            state == AgentState.WAITING -> Signal.YELLOW
            state == AgentState.ERROR -> Signal.RED
            else -> null
        }

        fun opacity(ms: Long) = (255 * (.675 + .325 * cos(2 * PI * (ms % 1800) / 1800))).roundToInt()

        private fun reducedMotion(): Boolean {
            if (GraphicsEnvironment.isHeadless()) return true
            if (SystemInfo.isMac) {
                val workspace = Foundation.invoke("NSWorkspace", "sharedWorkspace")
                return Foundation.invoke(workspace, "accessibilityDisplayShouldReduceMotion").booleanValue()
            }
            return Toolkit.getDefaultToolkit().getDesktopProperty("win.animation.enable") == false
        }
    }
}
