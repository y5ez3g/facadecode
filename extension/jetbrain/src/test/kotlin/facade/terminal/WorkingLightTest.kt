package facade.terminal

import com.intellij.ui.scale.JBUIScale
import facade.builtInClis
import facade.framework.AgentState
import facade.framework.AgentsSnapshot
import facade.framework.agent
import facade.workspace.MemoryStorage
import facade.workspace.Roster
import facade.workspace.WorkspaceStore
import org.junit.Assert.*
import org.junit.Test
import java.awt.Component
import java.awt.Rectangle
import javax.swing.JLabel
import javax.swing.SwingUtilities

class WorkingLightTest {
    @Test fun `JB-9 each CLI has its own glyph and the same tab footprint in both themes`() {
        val keys = builtInClis
        for (dark in listOf(true, false)) {
            val glyphs = keys.map { Icons.panel(it, dark) }
            assertEquals(keys.size, glyphs.distinct().size)
            assertFalse(Icons.panel("facade-pearl", dark) in glyphs)
            assertEquals(Icons.panel("agy", dark), Icons.panel("antigravity", dark))
            assertEquals(Icons.panel("kiro", dark), Icons.panel("kiro-cli", dark))
            val light = WorkingLight(reduced = true)
            for (key in keys) {
                val icon = AgentIcon("host/a", key, light)
                assertEquals(key, JBUIScale.scale(16), icon.iconWidth)
                assertEquals(key, icon.iconWidth, icon.iconHeight)
            }
            light.close()
        }
    }

    @Test fun `JB-9 shared icon names resolve by resource and theme with a safe fallback`() {
        assertEquals("kimi.png", Icons.file("kimi", true))
        assertEquals("claude.svg", Icons.file("claude", false))
        assertEquals("codex-dark.svg", Icons.file("codex", true))
        assertEquals("codex-light.svg", Icons.file("codex", false))
        assertEquals("robot-blue.svg", Icons.file("facade-blue", true))
        for (name in listOf("no-such-cli", "../filter", "avatar-kimi", "facade-missing", "")) {
            assertEquals("robot-pearl.svg", Icons.file(name, false))
            assertSame(Icons.panel("facade-pearl", false), Icons.panel(name, false))
        }
    }

    @Test fun `JB-9 the tab and row share one lower right dot at every icon scale`() {
        for (size in listOf(16, 18, 20, 24, 28, 32)) {
            val dot = Icons.dot.shape(size, ring = false)
            val ring = Icons.dot.shape(size, ring = true)
            assertEquals(size * 13.0 / 16, dot.centerX, 0.0)
            assertEquals(dot.centerX, dot.centerY, 0.0)
            assertEquals(size.toDouble(), dot.maxX, 0.0)
            assertEquals(size.toDouble(), dot.maxY, 0.0)
            assertEquals(dot.centerX, ring.centerX, 0.0)
            assertEquals(dot.centerY, ring.centerY, 0.0)
            assertEquals(size / 16.0, ring.maxX - dot.maxX, 0.0)
        }
    }

    @Test fun `JB-9 one 1800 ms cycle dims to 35 percent without blinking out`() {
        val down = (0L..900L).map(WorkingLight::opacity)
        assertEquals(255, down.first())
        assertEquals(89, down.last())
        assertTrue(down.zipWithNext().all { (a, b) -> b <= a && b >= a - 1 })
        assertEquals(down.reversed(), (900L..1800L).map(WorkingLight::opacity))
        assertEquals(down, (1800L..2700L).map(WorkingLight::opacity))
    }

    @Test fun `JB-9 tabs mirror all connected states and reduced motion keeps green steady`() {
        SwingUtilities.invokeAndWait {
            val light = WorkingLight(reduced = true)
            val roster = Roster(WorkspaceStore(MemoryStorage(), hasProject = true))
            val local = agent("a")
            val remote = agent("a", machine = "remote").copy(state = AgentState.WORKING)
            roster.connected("local")
            roster.snapshot(AgentsSnapshot(listOf(local, remote), emptyList()))
            val label = object : JLabel() { override fun isShowing() = true }
            val bounds = Rectangle(0, 0, 16, 16)
            for (state in AgentState.entries) {
                roster.update(local.copy(state = state))
                light.update(roster)
                val expected = when (state) {
                    AgentState.STARTING, AgentState.WORKING -> WorkingLight.green
                    AgentState.WAITING -> WorkingLight.yellow
                    AgentState.ERROR -> WorkingLight.red
                    AgentState.DONE, AgentState.IDLE, AgentState.UNKNOWN -> null
                }
                assertSame(expected, light.tab(label, local.key, bounds))
                assertSame(WorkingLight.green, light.tab(null, remote.key, bounds))
                assertEquals(255, light.color(label, bounds).alpha)
            }
            roster.disconnected("")
            light.update(roster)
            assertNull(light.tab(null, remote.key, bounds))
            light.close()
        }
    }

    @Test fun `JB-9 repaint only tabs whose dot changes including waiting to error without motion`() {
        SwingUtilities.invokeAndWait {
            class Tab : Component() {
                var paints = 0
                override fun isShowing() = true
                override fun repaint() { paints++ }
            }

            val roster = Roster(WorkspaceStore(MemoryStorage(), hasProject = true))
            val local = agent("a").copy(state = AgentState.IDLE)
            val remote = agent("a", machine = "remote").copy(state = AgentState.WAITING)
            roster.connected("local")
            roster.snapshot(AgentsSnapshot(listOf(local, remote), emptyList()))
            val light = WorkingLight(reduced = false)
            light.update(roster)
            val first = Tab()
            val split = Tab()
            val other = Tab()
            val bounds = Rectangle(0, 0, 16, 16)
            for (tab in listOf(first, split)) assertNull(light.tab(tab, local.key, bounds))
            assertSame(WorkingLight.yellow, light.tab(other, remote.key, bounds))
            fun change(state: AgentState, paints: Int) {
                roster.update(local.copy(state = state))
                light.update(roster)
                assertEquals(paints, first.paints)
                assertEquals(paints, split.paints)
                assertEquals(0, other.paints)
            }
            change(AgentState.STARTING, 1)
            change(AgentState.WORKING, 1)
            change(AgentState.WAITING, 2)
            assertSame(WorkingLight.yellow, light.tab(first, local.key, bounds))
            change(AgentState.WAITING, 2)
            change(AgentState.ERROR, 3)
            assertSame(WorkingLight.red, light.tab(first, local.key, bounds))
            roster.update(remote.copy(unreachable = true))
            light.update(roster)
            assertNull(light.tab(other, remote.key, bounds))
            assertEquals(1, other.paints)
            assertEquals(3, first.paints)
            roster.disconnected("")
            light.update(roster)
            assertNull(light.tab(first, local.key, bounds))
            assertEquals(4, first.paints)
            light.close()
        }
    }
}
