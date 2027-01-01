package facade.ide

import com.google.gson.JsonObject
import com.intellij.ide.impl.ProjectUtil
import com.intellij.notification.Notification
import com.intellij.notification.NotificationsManager
import com.intellij.openapi.actionSystem.impl.SimpleDataContext
import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.application.ModalityState
import com.intellij.openapi.application.ex.ApplicationEx
import com.intellij.openapi.fileEditor.ex.FileEditorManagerEx
import com.intellij.openapi.progress.ProgressManager
import com.intellij.openapi.project.Project
import com.intellij.openapi.project.ProjectManager
import com.intellij.openapi.startup.ProjectActivity
import com.intellij.openapi.wm.ToolWindowManager
import com.intellij.openapi.wm.WindowManager
import com.intellij.terminal.JBTerminalWidget
import com.jediterm.terminal.model.TerminalTextBuffer
import facade.framework.AgentRecord
import facade.framework.AgentRef
import facade.framework.Connection
import facade.framework.Folder
import facade.framework.Framework
import facade.framework.Installation
import facade.framework.Size
import facade.framework.StartRequest
import facade.framework.nativeTarget
import facade.framework.obj
import facade.framework.rows
import facade.framework.text
import facade.launch.Catalog
import facade.panel.Panel
import facade.pickers.Pickers
import facade.shared.Words
import facade.terminal.Tabs
import facade.terminal.TerminalFile
import facade.workspace.Roster
import facade.workspace.Workspace
import java.awt.Component
import java.awt.EventQueue
import java.awt.image.BufferedImage
import java.nio.file.Files
import java.nio.file.Path
import java.nio.file.StandardOpenOption.APPEND
import java.nio.file.StandardOpenOption.CREATE
import java.util.Locale
import java.util.UUID
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import javax.imageio.ImageIO
import kotlin.concurrent.thread

/** How many times longer than on a person's computer something can take here. */
internal val patience: Long = System.getProperty("facade.it.patience").toLong()
/** The folder of this run, which ide-test.mjs made. */
internal val run: Path = Path.of(System.getProperty("facade.it.run"))
internal val home: Path = run.resolve("home")
internal val folder: Path = run.resolve("project")

/** JB-43. Runs one part's journeys in the project that ide-test.mjs opens, then quits this IDE. */
class Suite : ProjectActivity {
    override suspend fun execute(project: Project) {
        if (!begun.compareAndSet(false, true)) return
        thread(name = "Facade journeys", isDaemon = true) {
            val journeys = Journeys.parts.getValue(System.getProperty("facade.it.part"))
            report("${journeys.size} journeys")
            try {
                for ((title, journey) in journeys) attempt(title) {
                    // Wait for the plugin here. A journey can then use its window on the event thread at once.
                    Window.current
                    journey()
                    assertEquals("reported to the person", emptyList<String>(), Window.current.notices())
                }
            } finally {
                // The IDE asks before it quits while it still indexes the project.
                runCatching(::awaitIdle)
                ApplicationManager.getApplication().invokeLater {
                    (ApplicationManager.getApplication() as ApplicationEx).exit(false, true, false)
                }
            }
        }
    }

    private fun attempt(title: String, journey: () -> Unit) = try {
        val from = System.nanoTime()
        journey()
        report("ok     $title (${TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - from)} ms)")
    } catch (failure: Throwable) {
        report("FAILED $title\n${failure.stackTraceToString()}")
        runCatching { photograph(title.substringBefore(' ')) }
    }

    private companion object { val begun = AtomicBoolean() }
}

/** Tells ide-test.mjs [line]. */
internal fun report(line: String) { Files.writeString(run.resolve("result.txt"), line + "\n", CREATE, APPEND) }

/** Runs [job] on the event thread, also while a dialog is open. */
internal fun <T> edt(modality: ModalityState = ModalityState.any(), job: () -> T): T {
    var result: Result<T>? = null
    ApplicationManager.getApplication().invokeAndWait({ result = runCatching(job) }, modality)
    return requireNotNull(result).getOrThrow()
}

/** The same, where [job] changes the project or its files. The IDE allows that only without a dialog. */
internal fun <T> write(job: () -> T): T = edt(ModalityState.nonModal(), job)

internal fun assertEquals(what: String, expected: Any?, actual: Any?) {
    if (expected != actual) throw AssertionError("$what: expected <$expected> but was <$actual>")
}

/** Asks on the event thread until [job] has an answer. [seen] tells what was there instead. */
internal fun <T : Any> await(what: String, seconds: Int = 20, seen: () -> Any? = { Window.current.notices() }, job: () -> T?): T {
    check(!EventQueue.isDispatchThread()) { "$what: waiting here would stop the IDE" }
    val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(seconds * patience)
    var problem: Throwable? = null
    while (true) {
        val answer = edt { runCatching(job) }.onFailure { problem = it }.getOrNull()
        if (answer != null) return answer
        if (System.nanoTime() > end) throw AssertionError("$what: not within $seconds seconds, but ${edt { seen() }}", problem)
        Thread.sleep(50)
    }
}
internal fun awaitTrue(what: String, seconds: Int = 20, seen: () -> Any? = { Window.current.notices() }, job: () -> Boolean) {
    await(what, seconds, seen) { job().takeIf { it } }
}

internal fun awaitIdle() =
    awaitTrue("the IDE is idle", 60) { !ProgressManager.getInstance().hasUnsafeProgressIndicator() }

internal fun photograph(name: String) = edt {
    val frame: Component = WindowManager.getInstance().getFrame(Window.current.project) ?: return@edt
    val image = BufferedImage(frame.width, frame.height, BufferedImage.TYPE_INT_RGB)
    image.createGraphics().apply { frame.printAll(this); dispose() }
    ImageIO.write(image, "png", run.resolve("$name.png").toFile())
}

/** The plugin's window in one project, and what a person sees of it. */
internal class Window(val project: Project) {
    private val session: Any = await("the plugin starts with the project", seen = { "no session" }) {
        ToolWindowManager.getInstance(project).getToolWindow("Facade Code")?.contentManagerIfCreated?.getContent(0)?.disposer
    }
    // The session keeps its parts to itself. Only these checks look inside.
    private inline fun <reified T> part(name: String) =
        session.javaClass.getDeclaredField(name).apply { isAccessible = true }.get(session) as T
    val roster: Roster = part("roster")
    val catalog: Catalog = part("catalog")
    val tabs: Tabs = part("tabs")
    val workspace: Workspace = part("workspace")
    val pickers: Pickers = part("pickers")
    val words: Words = part("words")
    val panel: Panel = part("panel")
    /** Where the plugin takes the service's reports. */
    val events = session as Connection.Events
    val tool get() = requireNotNull(ToolWindowManager.getInstance(project).getToolWindow("Facade Code"))
    val editors: FileEditorManagerEx get() = FileEditorManagerEx.getInstanceEx(project)

    fun awaitService() = awaitTrue("the service answers") { roster.online }
    fun agent(name: String): AgentRecord = await("$name runs") { roster.all.find { it.display == name } }
    fun file(title: String) = editors.openFiles.filterIsInstance<TerminalFile>().find { it.name == title }
    fun widget(title: String) = file(title)?.let { editors.getAllEditors(it).firstOrNull()?.component as? JBTerminalWidget }
    fun buffer(title: String): TerminalTextBuffer? = widget(title)?.terminalTextBuffer
    fun text(title: String) = buffer(title)?.getScreenLines().orEmpty()
    fun size(title: String) = buffer(title)?.let { Size(it.width, it.height) }
    /** The size that fills the tab. */
    fun room(title: String) = widget(title)?.terminalPanel?.terminalSizeFromComponent?.let { Size(it.columns, it.rows) }
    /** Whether a tab shows its agent, as opposed to the note that it is reconnecting. */
    fun follows(title: String) = text(title).let { "fake agent ready" in it && "Reconnecting" !in it }
    fun awaitTab(title: String, seconds: Int = 25) =
        awaitTrue("the tab of $title shows its agent", seconds, { text(title) + notices() }) { follows(title) }
    fun awaitNote(title: String) =
        awaitTrue("the tab of $title says that it is reconnecting", 10, { text(title) }) { "Reconnecting" in text(title) }

    fun start(name: String, where: Folder = Folder(roster.local, folder.toString())) {
        write { workspace.start(StartRequest(where, "claude", name, "", UUID.randomUUID().toString()), "Claude Code") }
    }
    fun type(title: String, text: String) = edt { requireNotNull(widget(title)).ttyConnector.write(text) }

    private fun notifications() = NotificationsManager.getNotificationsManager()
        .getNotificationsOfType(Notification::class.java, project).filter { it.groupId == "Facade Code" }
    fun notices() = notifications().map { it.title + " " + it.content }
    /** Takes the one notice that shows, presses [action] on it and gives the title and body. */
    fun answer(action: String): Pair<String, String> {
        val notice = await("a notice") { notifications().singleOrNull() }
        val button = notice.actions.single { it.templateText == action }
        val context = SimpleDataContext.getSimpleContext(Notification.KEY, notice)
        write { Notification.fire(notice, button, context) }
        return notice.title to notice.content
    }

    fun close() = write { ProjectManager.getInstance().closeAndDispose(project) }

    companion object {
        /** The window of the one project that is open. */
        val current: Window get() {
            val project = ProjectManager.getInstance().openProjects.single()
            return known?.takeIf { it.project === project } ?: Window(project).also { known = it }
        }
        private var known: Window? = null
        fun open(): Window {
            write { ProjectUtil.openOrImport(folder, null, true) }
            return current
        }
    }
}

/** Another client of the service, as the shell or another editor would be. */
internal object Service {
    private val installation = Installation(Path.of(System.getProperty("facade.it.programs")).resolve(nativeTarget()),
        home.toString(), Words(Locale.ENGLISH)).also {
        // Only the plugin itself may offer its build. Otherwise an upgrade that it missed would happen here.
        Installation::class.java.getDeclaredField("offered").apply { isAccessible = true }.setBoolean(it, true)
    }

    fun <T> use(job: (Framework, local: String) -> T): T = installation.connect().use { link ->
        job(link, link.hello(installation.build).get(20, TimeUnit.SECONDS))
    }
    fun Framework.now(op: String, args: JsonObject = obj()): JsonObject = call(op, args).get(20, TimeUnit.SECONDS)
    private val local = obj("scope" to obj("kind" to "local"))

    /** What runs on this computer, by name, with the start of each run. */
    fun running(): Map<String, String> = use { link, _ ->
        link.now("agent.list", local).rows("agents").associate { it.text("name") to it.text("started_at") }
    }
    fun pid() = use { link, _ -> link.now("daemon.status").text("daemon_pid").toLong() }
    /** Whether the service that runs is the one from the ZIP. */
    fun isBundled() = use { link, _ -> link.now("daemon.status").text("build") == installation.build }
    fun target(ref: AgentRef) = obj("target" to obj("machine_id" to ref.machine, "agent_id" to ref.agent))
}
