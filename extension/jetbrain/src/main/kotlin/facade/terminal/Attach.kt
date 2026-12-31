package facade.terminal

import com.jediterm.core.util.TermSize
import com.jediterm.terminal.RequestOrigin
import com.jediterm.terminal.TerminalDisplay
import com.jediterm.terminal.TtyConnector
import com.jediterm.terminal.model.JediTerminal
import com.jediterm.terminal.model.StyleState
import com.jediterm.terminal.model.TerminalTextBuffer
import com.jediterm.terminal.util.CharUtils
import facade.framework.AgentRef
import facade.framework.Link
import facade.framework.Size
import facade.framework.TerminalCalls
import facade.framework.TerminalColors
import facade.framework.TerminalView
import facade.shared.Post
import java.io.ByteArrayInputStream
import java.io.InputStream
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue

// JB-3, TAB-1. JediTerm reads a continuous UTF-8 stream, even when a character crosses frames.
// No local shell interprets agent names, paths, keystrokes or terminal output.
internal class Attach(
    val target: AgentRef,
    private val viewer: String,
    /** What the terminal says once while it cannot reach its agent. */
    private val away: String = "",
    private val lost: (Attach) -> Unit = {},
    private val onClose: () -> Unit
) : TtyConnector {
    private val finished = CountDownLatch(1)
    private val frames = LinkedBlockingQueue<ByteArray>(1024)
    private val end = ByteArray(0)
    private val reader = object : InputStream() {
        private var current = ByteArrayInputStream(end)
        private var eof = false
        override fun available() = current.available()
        override fun read() = error("Use the bulk reader")
        override fun read(bytes: ByteArray, offset: Int, length: Int): Int {
            while (!eof && current.available() == 0) {
                // JediTerm cancels the reader before it closes the connector on tab disposal.
                val next = try {
                    frames.take()
                } catch (_: InterruptedException) {
                    this@Attach.close()
                    Thread.currentThread().interrupt()
                    end
                }
                eof = next === end
                current = ByteArrayInputStream(next)
            }
            return if (eof) -1 else current.read(bytes, offset, length)
        }
    }.reader(Charsets.UTF_8)
    private var calls: TerminalCalls? = null
    private var view: TerminalView? = null
    private var watch: Long? = null
    /** What fits in the tab, once it is laid out. */
    private var size: Size? = null
    /** The size of the terminal. */
    private var grid = Size()
    private var palette: TerminalColors? = null
    private var told = false
    /** How often in a row the agent could not be reached. */
    var misses = 0
        private set

    /** Follows the agent on a new connection. Input typed while disconnected is never replayed. */
    @Synchronized
    fun bind(next: TerminalCalls) {
        if (!isConnected || calls === next) return
        release()
        calls = next
        size?.let { follow(next, it) }
    }

    // JB-41, TERM-33. Only the initial snapshot includes scrollback. Wait for layout so Framework can use this tab's
    // measured dimensions when calculating the shared size for that snapshot.
    private fun follow(calls: TerminalCalls, size: Size) {
        val fresh = object : TerminalView {
            private fun whileBound(job: () -> Unit) = synchronized(this@Attach) { if (view === this && isConnected) job() }

            override fun attached(watch: Long, size: Size, screen: ByteArray) = synchronized(this@Attach) {
                if (view !== this || !isConnected) calls.detach(watch)
                else {
                    this@Attach.watch = watch
                    told = false
                    misses = 0
                    // TERM-33. A watch starts by repeating the agent's history. Drop what an earlier one left.
                    draw(size, "\u001b[3J".toByteArray() + screen)
                    resizeWatch()
                }
            }
            override fun redrawn(size: Size, screen: ByteArray) = whileBound { draw(size, screen) }
            override fun output(bytes: ByteArray) = whileBound { show(bytes) }
            override fun ended() = whileBound { close() }
            // JB-33, TAB-25. The connection or the agent's machine is away. The agent itself can still run.
            override fun failed() = whileBound {
                release()
                misses++
                if (!told) show(note(away))
                told = true
                lost(this@Attach)
            }
        }
        view = fresh
        calls.attach(target, viewer, size, fresh)
    }

    private fun release() {
        calls = null
        view = null
        watch = null
    }

    // JB-41, TERM-20. The screen is drawn for the smallest width and height among the agent's views. Give the
    // terminal that size before the screen, or every line after a wrap lands in the wrong place. A screen
    // starts by restoring the cursor that the last one saved. Save it at the top first, because a smaller
    // screen may not have its row.
    private fun draw(size: Size, screen: ByteArray) {
        // Latin-1 keeps every byte.
        val text = String(screen, Charsets.ISO_8859_1).replace(keyboard, "")
        show(fit(size) + "\u001b[H\u001b7".toByteArray() + text.toByteArray(Charsets.ISO_8859_1))
    }

    private fun fit(size: Size): ByteArray {
        grid = size
        return "\u001b[8;${size.rows};${size.columns}t".toByteArray()
    }

    // TAB-25. The note takes the bottom rows. The cursor and the screen above stay in place.
    private fun note(text: String): ByteArray {
        val lines = mutableListOf("")
        var used = 0
        for (char in text) {
            val cells = if (CharUtils.isDoubleWidthCharacter(char.code, false)) 2 else 1
            if (used + cells >= grid.columns) {
                lines.add("")
                used = 0
            }
            lines[lines.lastIndex] += char
            used += cells
        }
        val up = if (lines.size > 1) "\u001b[${lines.size - 1}A" else ""
        return ("\u001b7\u001b[999;1H$up\u001b[0m\u001b[2K" + lines.joinToString("\u001b[1B\r\u001b[2K") + "\u001b8").toByteArray()
    }

    // A terminal that cannot keep up skips what it has not drawn and takes the screen as it is now.
    private fun show(bytes: ByteArray) {
        if (bytes.isEmpty() || frames.offer(bytes)) return
        val same = calls
        watch?.let { same?.detach(it) }
        release()
        frames.clear()
        same?.let(::bind)
    }

    override fun read(buf: CharArray, offset: Int, length: Int) = reader.read(buf, offset, length)
    override fun ready() = frames.isNotEmpty() || reader.ready()
    override fun isConnected() = finished.count > 0
    override fun waitFor(): Int { finished.await(); return 0 }
    override fun getName() = "Facade Code"
    override fun write(text: String) = write(text.toByteArray())

    @Synchronized
    override fun write(bytes: ByteArray) {
        if (watch != null) calls?.type(target, bytes)
    }

    // While attached, the terminal resizes only when the service sends a new shared size. Without an active
    // watch, it follows the tab's dimensions.
    @Synchronized
    override fun resize(term: TermSize) {
        val next = Size(term.columns, term.rows)
        val first = size == null
        size = next
        if (first) calls?.let { follow(it, next) } else resizeWatch()
        if (watch == null && isConnected && grid != next) show(fit(next))
    }

    // TERM-39, TERM-41. CLIs can ask the terminal for the editor's current colors.
    @Synchronized
    fun colors(value: TerminalColors) {
        palette = value
        resizeWatch()
    }

    private fun resizeWatch() {
        val size = size ?: return
        watch?.let { calls?.resize(it, size, palette) }
    }

    @Synchronized
    override fun close() {
        if (!isConnected) return
        finished.countDown()
        watch?.let { calls?.detach(it) }
        release()
        if (!frames.offer(end)) { frames.clear(); frames.offer(end) }
        onClose()
    }

    private companion object {
        /**
         * Strip this keyboard mode sequence from redraws. IntelliJ IDEA 2025.2 prints a stray equals sign, and
         * 2026.3 parses the sequence but does not apply it.
         */
        val keyboard = Regex("\u001b\\[=\\d+;1u")
    }
}

// JB-41, TERM-20. Only the stream changes the size of an agent's terminal, so that it always fits the screen
// that the service draws. The tab just reports what fits in it. When only the main screen's height changes,
// move rows between the screen and scrollback as Framework does. Otherwise, JediTerm can leave a copy in
// scrollback when a row becomes visible again.
internal class AgentTerminal(display: TerminalDisplay, private val buffer: TerminalTextBuffer, style: StyleState) :
    JediTerminal(display, buffer, style) {
    var fits: (TermSize) -> Unit = {}

    override fun resize(size: TermSize, origin: RequestOrigin) {
        if (origin == RequestOrigin.User) return fits(size)
        if (size.columns == terminalWidth && !buffer.isUsingAlternateBuffer) buffer.modify {
            val screen = buffer.screenLinesStorage
            // Rows below the cursor that no longer fit are cut.
            while (screen.size > maxOf(cursorY, size.rows)) screen.removeFromBottom()
            repeat(minOf(buffer.historyLinesCount, size.rows - terminalHeight)) {
                screen.addToTop(buffer.historyLinesStorage.removeFromBottom())
            }
        }
        super.resize(size, origin)
    }
}

/** The views of agents' terminals that are open in this project. Closing one never stops its agent. */
internal class Attachments(
    private val link: Link<TerminalCalls>,
    private val viewer: String,
    private val away: String,
    private val post: Post,
    private val after: (seconds: Long, job: () -> Unit) -> Unit,
    /** Whether the agent's machine waits for the person to sign in. Its return calls [rebind]. */
    private val signIn: (AgentRef) -> Boolean
) {
    private val open = mutableSetOf<Attach>()

    fun attach(target: AgentRef): Attach {
        lateinit var view: Attach
        view = Attach(target, viewer, away, ::retry) { post.run { open.remove(view) } }
        open.add(view)
        link.current?.let(view::bind)
        return view
    }

    // JB-33, NET-1. The service opens a lost connection to a machine only for a request, and an open tab is one.
    // Ask less often each time. Do not ask while the machine waits for a sign-in. That wait can also end because
    // the machine cannot be reached at all, which no one reports here, so look again.
    private fun retry(view: Attach, seconds: Long = 1L shl (view.misses - 1).coerceIn(0, 5)): Unit = after(seconds) {
        post.run {
            if (view !in open) return@run
            if (signIn(view.target)) retry(view, 32) else link.current?.let(view::bind)
        }
    }

    /** Follows every agent whose view is not attached. A [machine] that is back is no reason to ask another one. */
    fun rebind(machine: String? = null) {
        val calls = link.current ?: return
        open.filter { machine == null || it.target.machine == machine }.forEach { it.bind(calls) }
    }

    fun close() = open.toList().forEach { it.close() }
}
