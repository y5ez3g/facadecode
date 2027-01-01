package facade.panel.model

import facade.framework.AgentRef
import facade.framework.Folder
import facade.framework.ResumeCandidate
import facade.framework.ResumeTarget
import facade.launch.Catalog
import facade.shared.Words
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Locale

class ResumeIdentityTest {
    @Test fun `JB-15 preserve recency and disambiguate names only within a group`() {
        val catalog = Catalog("/code").apply { connected("local") }
        fun agent(machine: String, id: String, name: String) = ResumeCandidate(
            ResumeTarget.Agent(AgentRef(machine, id)), "cli", Folder(machine, "/site"), id, name = name)
        val saved = ResumeCandidate(ResumeTarget.Session("local", "cli", "history", "/code"), "cli",
            Folder("local", "/code"), "history", title = "Saved")
        val records = listOf(saved, agent("z", "1", "One"), agent("local", "2", "One"),
            agent("a", "3", "Three"), agent("local", "4", "Two"))
        val rows = resumeRows(records, catalog, Words(Locale.ENGLISH))
        assertEquals(listOf("One", "Two", "Three", "One", "Saved"), rows.map { it.title })
        assertEquals(listOf("This machine · Local", "a", "z", "Saved CLI Sessions"), rows.map { it.group }.distinct())
    }

    @Test fun `JB-15 repeated session titles and short IDs keep distinct rows and exact targets`() {
        val folder = Folder("local", "/code/shop")
        val catalog = Catalog(folder.path).apply { connected("local") }
        val records = List(300) { index ->
            val session = "12345678-$index"
            val target = ResumeTarget.Session(folder.machine, "sample", session, folder.path)
            ResumeCandidate(target, "sample", folder, session, title = "Review", summary = "Fix the footer")
        }
        val rows = resumeRows(records, catalog, Words(Locale.ENGLISH))
        assertEquals(records.size, rows.distinctBy { it.title to it.detail }.size)
        assertEquals(records.map { it.target }, rows.map { it.candidate.target })
        assertTrue(rows.all { it.search.contains("Fix the footer") })
        val single = resumeRows(records.take(1), catalog, Words(Locale.ENGLISH)).single()
        assertEquals("Review", single.title)
        assertEquals("", single.detail)
        assertTrue(single.search.contains("shop"))
    }
}
