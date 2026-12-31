package facade.panel

import facade.framework.agent
import facade.panel.model.PanelFixture
import facade.shared.Words
import org.junit.Assert.*
import org.junit.Test
import java.io.File
import java.util.Locale

class AgentCommandTest {
    private val commands = listOf("showAgentDetails", "pinAgent", "unpinAgent", "renameAgent", "stopAgent")

    @Test fun `JB-38 Find Action and Keymap use the same localized commands as the menu`() {
        val manifest = File("src/main/resources/META-INF/plugin.xml").readText()
        val words = Words(Locale.ENGLISH)
        val bundle = javaClass.getResourceAsStream("/messages/FacadeBundle.properties")!!.bufferedReader().use { it.readText() }
        val pickers = listOf("newAgent", "resumeAgent", "filter", "manageMachines", "openSettingsFile")
        val actions = Regex("""<action id="Facade[.](\w+)"""").findAll(manifest).map { it.groupValues[1] }.toList()
        assertEquals((pickers + commands).sorted(), actions.sorted())
        for (id in commands) {
            assertTrue("""<action id="Facade.$id" class="facade.AgentCommand" />""" in manifest)
            assertTrue("action.Facade.$id.text=Facade Code: ${words.command(id)}" in bundle)
        }
    }

    @Test fun `JB-38 the active tab wins even outside the filter and a stale row cannot stop a newer run`() {
        val current = agent("a", "/other")
        val selected = agent("b", "/src")
        val fixture = PanelFixture("/src").show(current, selected)
        val state = fixture.model.state()
        val row = state.groups.single().members.single()
        assertEquals(selected.run, row.run)
        val roster = fixture.roster
        for (id in commands) {
            assertNull(roster.target(id, null, null))
            assertNull(roster.target(id, null, state.groups.single().heading))
            assertNull(roster.target(id, "missing", row))
            if (id != "unpinAgent") {
                assertEquals(current, roster.target(id, current.key, row))
                assertEquals(selected, roster.target(id, null, row))
            }
        }
        assertEquals(current.address, fixture.model.detailRow(current.run)?.address)
        assertEquals(state, fixture.model.state())
        assertNull(roster.target("unpinAgent", current.key, row))
        fixture.store.pin(current, true)
        assertEquals(current, roster.target("unpinAgent", current.key, row))
        assertNull(roster.target("pinAgent", current.key, row))
        roster.update(selected.copy(started = "replacement"))
        assertNull(roster.target("stopAgent", null, row))
        assertNull(fixture.model.detailRow(selected.run))
        roster.disconnected("")
        assertEquals(current, roster.target("renameAgent", current.key, row))
    }
}
