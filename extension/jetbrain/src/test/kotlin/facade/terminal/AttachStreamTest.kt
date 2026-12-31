package facade.terminal

import com.jediterm.core.util.TermSize
import com.jediterm.terminal.RequestOrigin
import com.jediterm.terminal.TerminalDisplay
import com.jediterm.terminal.TtyBasedArrayDataStream
import com.jediterm.terminal.emulator.JediEmulator
import com.jediterm.terminal.model.StyleState
import com.jediterm.terminal.model.TerminalTextBuffer
import facade.framework.AgentRef
import facade.framework.FakeLink
import facade.framework.Size
import facade.framework.TerminalCalls
import facade.framework.TerminalColors
import facade.framework.TerminalView
import facade.shared.Post
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.lang.reflect.Proxy

class AttachStreamTest {
    private class Peer : TerminalCalls {
        override val active = true
        lateinit var view: TerminalView
        var attached = 0
        val input = mutableListOf<String>()
        val detached = mutableListOf<Long>()
        var size: Size? = null
        override fun attach(ref: AgentRef, viewer: String, size: Size, view: TerminalView) {
            this.view = view
            this.size = size
            attached++
        }
        override fun detach(watch: Long) { detached.add(watch) }
        override fun type(ref: AgentRef, bytes: ByteArray) { input.add(bytes.decodeToString()) }
        override fun resize(watch: Long, size: Size, colors: TerminalColors?) { this.size = size }
    }

    /** The terminal of a tab, without its component. */
    private class Shown(private val attach: Attach) {
        private val display = Proxy.newProxyInstance(javaClass.classLoader, arrayOf(TerminalDisplay::class.java)) { _, method, _ ->
            if (method.returnType == Boolean::class.java) false else null
        } as TerminalDisplay
        private val style = StyleState()
        private val buffer = TerminalTextBuffer(80, 24, style)
        private val terminal = AgentTerminal(display, buffer, style).apply { fits = attach::resize }
        private val stream = TtyBasedArrayDataStream(attach)
        private val emulator = JediEmulator(stream, terminal)
        val size get() = Size(buffer.width, buffer.height)
        val lines get() = buffer.getScreenLines().lines().map { it.trimEnd() }
        val history get() = (-buffer.historyLinesCount until 0).map { buffer.getLine(it).text.trimEnd() }
        val cursor get() = terminal.cursorX to terminal.cursorY

        /** The terminal hears of a new tab size at once. The IDE tells the connector half a second later. */
        fun resize(columns: Int, rows: Int) = TermSize(columns, rows).let {
            terminal.resize(it, RequestOrigin.User)
            attach.resize(it)
        }
        /** Draws everything that has arrived. */
        fun draw() { while (!stream.isEmpty || attach.ready()) emulator.next() }
    }

    private val agent = AgentRef("here", "7")
    private val small = Size(100, 30)
    private fun Attach.laidOut() = also { it.resize(TermSize(80, 24)) }

    /** Everything that is left to draw, with the size sequences spelled out. */
    private fun Attach.drawn(): String {
        close()
        val chars = CharArray(64)
        val display = StringBuilder()
        while (true) {
            val count = read(chars, 0, chars.size)
            if (count == -1) return display.replace(Regex("\u001b\\[8;(\\d+);(\\d+)t(?:\u001b\\[H\u001b7)?(?:\u001b\\[3J)?"), "<$2x$1>")
            display.append(chars, 0, count)
        }
    }

    @Test(timeout = 5000)
    fun `JB-3 a replaced connection cannot paint, close or replay keys into the new terminal`() {
        val first = Peer()
        val next = Peer()
        var closed = 0
        val attach = Attach(agent, "editor") { closed++ }.laidOut()
        attach.bind(first)
        first.view.attached(1, Size(), byteArrayOf())
        attach.write("first")
        attach.resize(TermSize(123, 45))
        attach.bind(next)
        assertEquals(Size(123, 45), next.size)
        attach.write("too early")
        first.view.output("stale".toByteArray())
        first.view.ended()
        val bytes = "新任务".toByteArray()
        next.view.attached(2, Size(123, 45), bytes.copyOfRange(0, 2))
        next.view.output(bytes.copyOfRange(2, bytes.size))
        attach.write("second")
        attach.close()
        assertEquals("<80x24><123x45>新任务", attach.drawn())
        assertEquals(listOf("first"), first.input)
        assertEquals(listOf("second"), next.input)
        assertEquals(listOf(2L), next.detached)
        assertEquals(1, closed)
    }

    @Test fun `JB-3 closing a tab before its watch arrives releases the late watch`() {
        val peer = Peer()
        val attach = Attach(agent, "editor") {}.laidOut()
        attach.bind(peer)
        attach.close()
        peer.view.attached(4, Size(), byteArrayOf())
        assertEquals(listOf(4L), peer.detached)
    }

    @Test(timeout = 5000)
    fun `JB-33 TAB-25 a terminal says once that it is reconnecting and then follows its agent again`() {
        val peer = Peer()
        val misses = mutableListOf<Int>()
        val attach = Attach(agent, "editor", "Reconnecting…", { misses.add(it.misses) }) {}.laidOut()
        attach.bind(peer)
        peer.view.attached(1, small, "one".toByteArray())
        repeat(2) {
            peer.view.failed()
            attach.bind(peer)
        }
        attach.write("dropped")
        peer.view.attached(2, small, "two".toByteArray())
        attach.write("kept")
        peer.view.failed()
        val note = "\u001b7\u001b[999;1H\u001b[0m\u001b[2KReconnecting…\u001b8"
        assertEquals("<100x30>one$note<100x30>two$note", attach.drawn())
        assertEquals(listOf(1, 2, 1), misses)
        assertEquals(listOf("kept"), peer.input)
    }

    @Test(timeout = 5000)
    fun `JB-33 TAB-25 the note takes the bottom rows and leaves the rest and the cursor in place`() {
        val peer = Peer()
        val attach = Attach(agent, "editor", "Reconnecting… 正在重新连接") {}
        val shown = Shown(attach)
        shown.resize(16, 5)
        attach.bind(peer)
        peer.view.attached(1, Size(16, 5), "top\r\ntask\r\n────\r\n> \r\n────\u001b[4;3H".toByteArray())
        shown.draw()
        assertEquals(listOf("top", "task", "────", ">", "────"), shown.lines.take(5))
        val cursor = shown.cursor
        peer.view.failed()
        shown.draw()
        assertEquals(listOf("top", "task", "────"), shown.lines.take(3))
        assertEquals("Reconnecting…正在重新连接", shown.lines.drop(3).joinToString("").filterNot { it == ' ' || it == '\uE000' })
        assertEquals(cursor, shown.cursor)
    }

    @Test(timeout = 5000)
    fun `JB-33 TERM-33 following an agent again shows its history once`() {
        val peer = Peer()
        val attach = Attach(agent, "editor", "Reconnecting…") {}
        val shown = Shown(attach)
        val grid = Size(20, 3)
        // What the service sends for an agent with two rows of history.
        val screen = "\u001b[H\u001b[Jone\r\ntwo\r\nthree\r\nfour\r\nfive".toByteArray()
        shown.resize(20, 3)
        repeat(3) {
            attach.bind(peer)
            peer.view.attached(it.toLong(), grid, screen)
            shown.draw()
            assertEquals(listOf("one", "two"), shown.history)
            assertEquals(listOf("three", "four", "five"), shown.lines.take(3))
            peer.view.failed()
            shown.draw()
        }
    }

    @Test(timeout = 5000)
    fun `JB-41 TERM-20 a smaller screen does not restore a cursor that the last one saved below it`() {
        val peer = Peer()
        val attach = Attach(agent, "editor") {}
        val shown = Shown(attach)
        shown.resize(20, 10)
        attach.bind(peer)
        // The service restores the saved cursor at the start of a screen and saves it at the end.
        peer.view.attached(1, Size(20, 10), "\u001b[?1049l\u001b[10;5H\u001b7".toByteArray())
        shown.draw()
        peer.view.redrawn(Size(20, 3), "\u001b[?1049l".toByteArray())
        shown.draw()
        assertEquals(1 to 1, shown.cursor)
    }

    @Test(timeout = 5000)
    fun `JB-41 TERM-20 a new height keeps every row once, whichever view asked for it`() {
        val peer = Peer()
        val attach = Attach(agent, "editor") {}
        val shown = Shown(attach)
        // The service ends a screen with a keyboard mode. The cursor is behind the prompt.
        fun screen(rows: List<String>, end: String = "") =
            ("\u001b[H\u001b[J" + rows.joinToString("\r\n") + end + "\u001b[=0;1u").toByteArray()
        fun check(history: Int, screen: List<String>) {
            shown.draw()
            assertEquals((1..history).map { "line $it" }, shown.history)
            assertEquals(screen.map { it.trimEnd() }, shown.lines.take(screen.size))
        }
        fun lines(from: Int) = (from..20).map { "line $it" } + "> "
        shown.resize(20, 10)
        attach.bind(peer)
        peer.view.attached(1, Size(20, 10), screen(lines(1) + "status", "\u001b[9;3H"))
        check(12, lines(13) + "status")
        repeat(2) { round ->
            // The service cuts what no longer fits below the cursor and moves the rest up.
            if (round == 1) shown.resize(20, 6)
            peer.view.redrawn(Size(20, 6), screen(lines(16)))
            check(15, lines(16))
            if (round == 1) shown.resize(20, 10)
            peer.view.redrawn(Size(20, 10), screen(lines(12)))
            check(11, lines(12))
        }
    }

    @Test fun `JB-33 a terminal asks for its agent again, less often each time, unless the machine needs a sign-in`() {
        val peer = Peer()
        val timers = mutableListOf<Pair<Long, () -> Unit>>()
        var signIn = false
        val attachments = Attachments(FakeLink<TerminalCalls>(peer), "editor", "Reconnecting…", Post { it() },
            { seconds, job -> timers.add(seconds to job) }) { signIn }
        /** Lets the one delay pass that is running, and gives its length. */
        fun fire() = timers.single().let { (seconds, job) ->
            timers.clear()
            job()
            seconds
        }
        fun miss(): Long {
            peer.view.failed()
            return fire()
        }
        attachments.attach(agent).laidOut()
        assertEquals(listOf(1L, 2, 4, 8, 16, 32, 32), List(7) { miss() })
        assertEquals(8, peer.attached)
        signIn = true
        miss()
        assertEquals(8, peer.attached)
        attachments.rebind("another")
        assertEquals(8, peer.attached)
        // Another client's connection attempt can clear the sign-in requirement without a sync event.
        repeat(2) { assertEquals(32L, fire()) }
        assertEquals(8, peer.attached)
        signIn = false
        fire()
        assertEquals(9, peer.attached)
        signIn = true
        miss()
        attachments.rebind(agent.machine)
        assertEquals(10, peer.attached)
        attachments.close()
        attachments.rebind()
        fire()
        assertEquals(10 to 0, peer.attached to timers.size)
    }

    @Test(timeout = 5000)
    fun `JB-3 a terminal that cannot keep up skips to the current screen`() {
        val peer = Peer()
        val attach = Attach(agent, "editor") {}.laidOut()
        attach.bind(peer)
        peer.view.attached(1, small, "old".toByteArray())
        val behind = peer.view
        while (peer.attached == 1) behind.output("x".toByteArray())
        behind.output("stale".toByteArray())
        peer.view.attached(2, small, "now".toByteArray())
        assertTrue(attach.isConnected)
        assertEquals(listOf(1L), peer.detached)
        assertEquals("<100x30>now", attach.drawn())
    }

    @Test(timeout = 5000)
    fun `JB-41 TERM-20 the terminal keeps the size that the agent's smallest view has`() {
        val peer = Peer()
        val attach = Attach(agent, "editor") {}
        attach.bind(peer)
        // TERM-33. The first screen brings the history. A tab that has never been in front has no size for it.
        assertEquals(0, peer.attached)
        val shown = Shown(attach)
        shown.resize(140, 50)
        assertEquals(1 to Size(140, 50), peer.attached to peer.size)
        peer.view.attached(1, small, "\u001b[1;98Hend".toByteArray())
        shown.draw()
        assertEquals(small, shown.size)
        assertEquals("end", shown.lines.first().trim())
        shown.resize(160, 60)
        shown.draw()
        assertEquals(small, shown.size)
        assertEquals(Size(160, 60), peer.size)
        peer.view.redrawn(Size(160, 60), byteArrayOf())
        shown.draw()
        assertEquals(Size(160, 60), shown.size)
    }
}
