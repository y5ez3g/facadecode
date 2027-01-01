package facade.workspace

import facade.framework.AgentCalls
import facade.framework.AgentRef
import facade.framework.Failure
import facade.framework.FakeLink
import facade.framework.FakeService
import facade.framework.Folder
import facade.framework.Link
import facade.framework.LocationKind
import facade.framework.LocationRecord
import facade.framework.ResumeCandidate
import facade.framework.ResumeQuery
import facade.framework.ResumeTarget
import java.io.IOException
import java.util.concurrent.CompletableFuture
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ResumeSearchTest {
    private val service = FakeService()
    private val results = mutableListOf<ResumeResults>()
    private val search = ResumeSearch(FakeLink(service.calls), "/code")

    private fun ended(id: String, machine: String, at: String, session: String = "", path: String = "/code") = AgentRef(machine, id).let {
        ResumeCandidate(ResumeTarget.Agent(it), "claude", Folder(machine, path), session, it, "Nova", at = at)
    }
    private fun saved(session: String, at: String, path: String = "/code") = ResumeCandidate(
        ResumeTarget.Session("local", "claude", session, path), "claude", Folder("local", path), session, at = at)

    @Test fun `JB-15 PICK-34 PICK-38 agents appear before history and a sleeping machine joins later`() {
        search.everywhere("local", listOf("asleep", "awake", "local"), results::add)
        assertEquals(listOf("local", "asleep", "awake").map(ResumeQuery::Agents), service.requests.map { it.args.single() })
        val (here, asleep, awake) = service.requests
        val remote = ended("b", "awake", "2026-12-12T11:00:00Z", "s1")
        awake.reply.complete(listOf(remote, saved("foreign", "2026-12-13T11:00:00Z")))
        val recorded = ended("a", "local", "2026-12-12T10:00:00Z", "s1")
        here.reply.complete(listOf(recorded))
        assertEquals(ResumeResults(listOf(remote, recorded), waiting = true), results.single())
        val sessions = service.requests.last()
        assertEquals(ResumeQuery.Sessions("/code"), sessions.args.single())
        val other = saved("s2", "2026-12-12T12:00:00Z")
        sessions.reply.complete(listOf(saved("s1", "2026-12-12T10:00:00Z"), other))
        assertEquals(ResumeResults(listOf(other, remote, recorded), waiting = true), results.last())
        val late = ended("c", "asleep", "2026-12-12T11:30:00Z")
        asleep.reply.complete(listOf(late))
        assertEquals(ResumeResults(listOf(other, late, remote, recorded), waiting = false), results.last())
        assertEquals(3, results.size)
    }

    @Test fun `JB-15 scan independent roots once and keep the recorded agent over duplicate history`() {
        val search = ResumeSearch(FakeLink(service.calls), "/code") { listOf("/code", "/tools", "/tools") }
        search.everywhere("local", emptyList(), results::add)
        val agent = ended("a", "local", "2026-12-12T10:00:00Z", "s1")
        service.requests.single().reply.complete(listOf(agent))
        val history = service.requests.drop(1)
        assertEquals(listOf("/code", "/tools").map(ResumeQuery::Sessions), history.map { it.args.single() })
        history.last().reply.complete(listOf(saved("s1", agent.at)))
        assertTrue(results.last().waiting)
        history.first().reply.complete(emptyList<ResumeCandidate>())
        assertEquals(ResumeResults(listOf(agent), waiting = false), results.last())
    }

    @Test fun `JB-15 one machine that answers is enough to hide the failure of the rest`() {
        search.everywhere("local", listOf("peer"), results::add)
        val (here, peer) = service.requests
        here.reply.completeExceptionally(IOException("First"))
        service.requests.last().reply.completeExceptionally(IOException("Second"))
        assertTrue(results.isEmpty())
        peer.reply.complete(emptyList<ResumeCandidate>())
        assertEquals(ResumeResults(emptyList(), waiting = false), results.last())
    }

    @Test fun `JB-15 resume interleaves sessions and agents by instant with missing dates last`() {
        val older = saved("1", "2026-12-12T12:35:00+03:00")
        val newer = ended("2", "local", "2026-12-12T11:23:00Z")
        val unknown = saved("3", "unknown")
        assertEquals(listOf(newer, older, unknown), newestFirst(listOf(unknown, older, newer)))
    }

    @Test fun `JB-6 PICK-59 Resume Agent Here reads this folder's checkouts and drops every other folder`() {
        val main = Folder("local", "/repo")
        val tree = Folder("local", "/trees/fix")
        search.here(main, results::add)
        service.last("locations").reply.complete(listOf(LocationRecord(main, LocationKind.MAIN), LocationRecord(tree, LocationKind.WORKTREE)))
        val lookups = service.requests.filter { it.name == "resumable" }
        assertEquals(listOf(main, tree).map(ResumeQuery::Here), lookups.map { it.args.single() })
        val session = saved("s1", "2026-12-12T12:00:00Z", tree.path)
        val agent = ended("a", "local", "2026-12-12T10:00:00Z", "s1", tree.path)
        lookups[1].reply.complete(listOf(session, agent, saved("s2", "2026-12-12T12:00:00Z", "/elsewhere")))
        assertTrue(results.isEmpty())
        lookups[0].reply.complete(emptyList<ResumeCandidate>())
        assertEquals(ResumeResults(listOf(agent), waiting = false), results.single())
    }

    @Test fun `JB-6 PICK-59 an alias of another repository never widens Resume Agent Here`() {
        val here = Folder("local", "/link")
        search.here(here, results::add)
        service.last("locations").reply.complete(listOf(LocationRecord(Folder("local", "/unrelated"), LocationKind.MAIN)))
        assertEquals(ResumeQuery.Here(here), service.requests.single { it.name == "resumable" }.args.single())
    }

    @Test fun `JB-15 losing the connection before Resume produces exactly one failure with the first reason`() {
        // Link can fail inline when there is no open connection.
        val offline = object : Link<AgentCalls> {
            override val current: AgentCalls? = null
            var calls = 0
            override fun <T> ask(request: (AgentCalls) -> CompletableFuture<T>, failed: (Failure) -> Unit, repeat: Boolean, done: (T) -> Unit) {
                failed(Failure("Read ${++calls} failed."))
            }
        }
        val results = mutableListOf<ResumeResults>()
        ResumeSearch(offline, null).everywhere("here", emptyList(), results::add)
        assertEquals(2, offline.calls)
        assertEquals(listOf(ResumeResults(emptyList(), false, "Read 1 failed")), results)
    }
}
