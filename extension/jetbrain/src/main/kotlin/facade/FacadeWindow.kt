package facade

import com.intellij.CommonBundle
import com.intellij.DynamicBundle
import com.intellij.ide.AppLifecycleListener
import com.intellij.ide.actions.ShowLogAction
import com.intellij.ide.trustedProjects.TrustedProjects
import com.intellij.ide.util.PropertiesComponent
import com.intellij.notification.NotificationAction
import com.intellij.notification.NotificationGroupManager
import com.intellij.notification.NotificationType
import com.intellij.openapi.Disposable
import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.application.PathManager
import com.intellij.openapi.diagnostic.Logger
import com.intellij.openapi.fileEditor.OpenFileDescriptor
import com.intellij.openapi.fileTypes.PlainTextFileType
import com.intellij.openapi.options.ShowSettingsUtil
import com.intellij.openapi.project.DumbAware
import com.intellij.openapi.project.Project
import com.intellij.openapi.project.ProjectCloseListener
import com.intellij.openapi.roots.ModuleRootEvent
import com.intellij.openapi.roots.ModuleRootListener
import com.intellij.openapi.roots.ProjectRootManager
import com.intellij.openapi.startup.ProjectActivity
import com.intellij.openapi.ui.Messages
import com.intellij.openapi.util.text.StringUtil
import com.intellij.openapi.vfs.LocalFileSystem
import com.intellij.openapi.wm.ToolWindow
import com.intellij.openapi.wm.ToolWindowFactory
import com.intellij.openapi.wm.ToolWindowManager
import com.intellij.openapi.wm.impl.content.ToolWindowContentUi
import com.intellij.testFramework.LightVirtualFile
import com.intellij.ui.content.ContentFactory
import com.intellij.util.EnvironmentUtil
import com.intellij.util.concurrency.AppExecutorUtil
import facade.framework.AgentsChange
import facade.framework.AgentsSnapshot
import facade.framework.Connection
import facade.framework.Folder
import facade.framework.Installation
import facade.framework.MachineRecord
import facade.framework.MachineState
import facade.framework.digest
import facade.framework.nativeTarget
import facade.launch.Catalog
import facade.launch.FileOpener
import facade.launch.Launcher
import facade.launch.Locations
import facade.launch.Machines
import facade.launch.SettingsFile
import facade.panel.Commands
import facade.panel.Header
import facade.panel.Panel
import facade.panel.model.PanelModel
import facade.pickers.Pickers
import facade.pickers.Popups
import facade.shared.Log
import facade.shared.Notice
import facade.shared.Notices
import facade.shared.Post
import facade.shared.Words
import facade.terminal.Attachments
import facade.terminal.EditorTabs
import facade.terminal.Tabs
import facade.terminal.WorkingLight
import facade.workspace.ResumeSearch
import facade.workspace.Roster
import facade.workspace.Storage
import facade.workspace.Workspace
import facade.workspace.WorkspaceStore
import facade.workspace.WorkspaceWindow
import java.awt.Component
import java.awt.event.HierarchyEvent
import java.lang.ref.WeakReference
import java.nio.file.Path
import java.text.BreakIterator
import java.util.Locale
import java.util.concurrent.TimeUnit
import javax.swing.JLabel
import javax.swing.Timer

// JB-52, EXT-10. Bound only the displayed line. Keep the last instruction when
// a long name, path or failure would otherwise push it out of the notification.
internal fun notificationText(text: String, locale: Locale): String {
    val line = text.replace(Regex("(?U)\\s+"), " ").trim()
    val limit = 300
    if (line.codePointCount(0, line.length) <= limit) return line

    fun shorten(value: String, budget: Int): String {
        if (value.codePointCount(0, value.length) <= budget) return value
        val cut = value.offsetByCodePoints(0, budget - 1)
        val chars = BreakIterator.getCharacterInstance(locale).apply { setText(value) }
        val end = if (chars.isBoundary(cut)) cut else chars.preceding(cut)
        return value.take(end).trimEnd() + "…"
    }

    val sentences = BreakIterator.getSentenceInstance(locale).apply { setText(line) }
    sentences.last()
    var start = sentences.previous()
    // A relative path such as ./facade.json can look like a sentence break.
    while (start > 0 && line[start - 1] == '.') start = sentences.previous()
    if (start <= 0) return shorten(line, limit)
    val space = if (line[start - 1] == ' ') " " else ""
    val instruction = shorten(line.substring(start), limit - 40)
    val room = limit - space.length - instruction.codePointCount(0, instruction.length)
    return shorten(line.take(start).trimEnd(), room) + space + instruction
}

// JB-30. A project's agents matter before its panel is first shown: Pins return, a crash is told and the
// button counts who is waiting. Asking for the tool window's content creates it without showing it.
class FacadeStartup : ProjectActivity {
    override suspend fun execute(project: Project) {
        val windows = ToolWindowManager.getInstance(project)
        windows.invokeLater { windows.getToolWindow("Facade Code")?.contentManager }
    }
}

class FacadeWindow : ToolWindowFactory, DumbAware {
    override fun createToolWindowContent(project: Project, toolWindow: ToolWindow) {
        // JB-7. Opt this tool window into persistent title actions before the header is first shown.
        toolWindow.component.putClientProperty(ToolWindowContentUi.DONT_HIDE_TOOLBAR_IN_HEADER, true)
        val words = Words(DynamicBundle.getLocale())
        val session = if (TrustedProjects.isProjectTrusted(project)) Session(project, toolWindow, words) else null
        val content = ContentFactory.getInstance().createContent(session?.panel?.component
            ?: JLabel(words.t("Trust this project and reopen it to use Facade Code.")), "", false)
        if (session != null) {
            content.setPreferredFocusableComponent(session.panel.list)
            content.setDisposer(session)
            content.putUserData(Command.EXECUTE) { session.execute(it) }
        }
        toolWindow.contentManager.addContent(content)
        session?.start()
    }
}

// JB-1, JB-21. One project's window. It creates the parts, passes the service's news between them and
// ends them together. What each part decides stays in that part. All of this runs on the event thread.
private class Session(private val project: Project, private val window: ToolWindow, private val words: Words) :
    Connection.Events, WorkspaceWindow, Disposable {
    private var disposed = false
    private val background = AppExecutorUtil.getAppExecutorService()
    private val post = Post { job ->
        ApplicationManager.getApplication().invokeLater { if (!disposed && !project.isDisposed) job() }
    }
    private val logger = Logger.getInstance("com.facadecode.jetbrains")
    private val log = Log { logger.info(it) }
    private val notices = Notices { notice ->
        log.write(notice.logText)
        fun safe(text: String) = StringUtil.escapeXmlEntities(notificationText(text, words.locale))
        val type = when (notice.level) {
            Notice.Level.ERROR -> NotificationType.ERROR
            Notice.Level.WARNING -> NotificationType.WARNING
            Notice.Level.INFORMATION -> NotificationType.INFORMATION
        }
        val shown = NotificationGroupManager.getInstance().getNotificationGroup("Facade Code")
            .createNotification(safe(notice.title), safe(notice.text), type)
        for (action in notice.actions)
            shown.addAction(NotificationAction.createSimpleExpiring(action.title) { post.run(action.run) })
        shown.notify(project)
    }
    private val later = { seconds: Long, job: () -> Unit ->
        AppExecutorUtil.getAppScheduledExecutorService().schedule(job, seconds, TimeUnit.SECONDS)
        Unit
    }
    private val home = System.getProperty("user.home")
    private val installation = Installation(
        requireNotNull(PathManager.getJarForClass(Session::class.java)).parent.resolveSibling("bin").resolve(nativeTarget()),
        facadeHome(home),
        words,
        log
    ) { EnvironmentUtil.getEnvironmentMap() }

    // JB-4. One record per Facade home, in the project's own preferences.
    private val storage = object : Storage {
        private val properties = PropertiesComponent.getInstance(project)
        private val key = "facade.workspace." + digest(installation.home)
        override fun read() = properties.getValue(key)
        override fun write(value: String) = properties.setValue(key, value)
    }
    private val files = FileOpener { path, done ->
        background.execute {
            val file = LocalFileSystem.getInstance().refreshAndFindFileByNioFile(path)
            post.run {
                if (file != null) OpenFileDescriptor(project, file).navigate(true)
                done(file != null)
            }
        }
    }

    // VIEW-16. The icons that facade.json names. No other setting leaves the installation's reader.
    private var icons = emptyMap<String, String>()
    private fun icon(cli: String) = icons[cli] ?: cli
    private fun refreshIcons() = background.execute {
        val hints = installation.iconHints()
        post.run {
            icons = hints
            refresh()
        }
    }

    private val connection = Connection(installation::open, background, later, post, words, log, this)

    private val store = WorkspaceStore(storage, hasProject = project.basePath != null)
    private val roster = Roster(store)
    private val catalog = Catalog(project.basePath, home)
    private val locations = Locations(catalog, connection, background, post, log) {
        popups.locationsChanged()
        refresh()
    }

    private val light = WorkingLight()
    val panel = Panel(this, words, light, ::updateStripe)
    private val attachments = Attachments(connection, project.name, words.t(
        "Reconnecting… Anything you type while disconnected will not be sent. Wait until the connection is restored."), post, later) {
        catalog.machines.any { machine -> machine.id == it.machine && machine.state == MachineState.SIGN_IN }
    }
    private val editors = EditorTabs(project, background, post, attachments, ::icon, light)
    private val tabs = Tabs(connection, roster, editors, words, notices, panel::highlight, ::refresh)
    private val workspace = Workspace(connection, roster, store, words, notices, tabs, this)
    private val settings = SettingsFile(connection, files, words, notices)
    private val launcher = Launcher(connection, catalog, locations, home, background, post, words, notices, log,
        settings::open, workspace::start)

    private val model = PanelModel(roster, store, catalog, ::icon)
    private val popups = Popups(project, panel.component, post, ::updateStripe)
    private val pickers = Pickers(popups, words, model, store, catalog, workspace,
        ResumeSearch(connection, project.basePath) { catalog.roots }, launcher,
        Machines(connection, catalog, installation, editors, words, notices),
        settings, ::icon, ::refreshIcons, ::refresh)
    private val commands = Commands(popups, words, panel, roster, model, store, workspace, pickers, tabs::reveal, ::refresh)

    private val header = Header(window, panel.component, words, ::dispatch)
    private var path: ShellPath? = null

    fun execute(command: String) = dispatch(command, null)

    private fun dispatch(command: String, button: Component?) {
        when (command) {
            "openSettings" -> ShowSettingsUtil.getInstance().showSettingsDialog(project, FacadeSettings::class.java)
            "installCommand" -> installCommand()
            else -> {
                // JB-34. A worktree can have been created in a terminal. New Agent looks for new ones itself.
                if (command == "filter") locations.refreshProject()
                commands.execute(command, button)
            }
        }
    }

    override fun changed() = rosterChanged()
    override fun launched() = locations.refreshProject()
    override fun inProject(folder: Folder) = catalog.inProject(folder)
    override fun editSettings() = settings.open()
    override fun showText(title: String, text: String) {
        val file = LightVirtualFile(title, PlainTextFileType.INSTANCE, text)
        file.isWritable = false
        OpenFileDescriptor(project, file).navigate(true)
    }

    // JB-26. Shell startup and file reads run off the event thread. Only the confirmed
    // action writes. Another open project's successful installation makes this a no-op.
    private fun checkPath() = background.execute {
        val offer = runCatching {
            ShellPath(installation.launchers, Path.of(home), EnvironmentUtil.getEnvironmentMap()).takeIf { it.available() }
        }.getOrNull()
        post.run {
            path = offer
            header.offerInstallation(offer != null)
        }
    }

    private fun installCommand() {
        val offer = path ?: return
        val message = words.t("This will add {0} to PATH in {1}. Open a new terminal to use 'facade'.",
            offer.bin.toString(), offer.files.joinToString(", "))
        if (Messages.showOkCancelDialog(project, message, words.t("Install the 'facade' command in PATH?"),
                words.t("Install"), CommonBundle.getCancelButtonText(), Messages.getQuestionIcon()) != Messages.OK) return
        path = null
        header.offerInstallation(false)
        background.execute {
            runCatching { offer.install() }.onFailure { error ->
                post.run {
                    notices.show(Notice(words.t("Could not add facade to PATH"), words.reason(error.message.orEmpty()),
                        words.t("Facade Code could not install the 'facade' command in PATH: {0}. Fix the reported problem and try again.",
                            error.message.orEmpty())))
                    checkPath()
                }
            }
        }
    }

    fun start() {
        panel.actions = commands
        header.install()
        panel.component.addHierarchyListener { event ->
            if (event.changeFlags and HierarchyEvent.SHOWING_CHANGED.toLong() != 0L) updateStripe()
        }
        editors.listen(this, tabs, workspace::pin)
        // JB-10. Content roots are IDE facts. Only local directories cross into the launch catalog.
        fun roots() = locations.rootsChanged(ProjectRootManager.getInstance(project).contentRoots
            .filter { it.isInLocalFileSystem && it.isDirectory }.map { it.path })
        roots()
        project.messageBus.connect(this).subscribe(ModuleRootListener.TOPIC, object : ModuleRootListener {
            override fun rootsChanged(event: ModuleRootEvent) = roots()
        })
        stopWithProject()
        connection.start()
    }

    // JB-31, WIN-21. Closing the project or quitting stops its agents. A restart opens the project again at
    // once, so its agents keep running. Wait only until the service has taken on the stops.
    private fun stopWithProject() {
        var restarting = false
        val application = ApplicationManager.getApplication().messageBus.connect(this)
        application.subscribe(AppLifecycleListener.TOPIC, object : AppLifecycleListener {
            override fun appWillBeClosed(isRestart: Boolean) { restarting = isRestart }
        })
        application.subscribe(ProjectCloseListener.TOPIC, object : ProjectCloseListener {
            override fun projectClosing(closing: Project) {
                if (closing !== project || restarting) return
                runCatching { workspace.close(stopOnClose()).get(5, TimeUnit.SECONDS) }
                    .onFailure { log.write("The project closed before its agents were asked to stop: $it") }
            }
        })
    }

    private var restored = false

    override fun connected(machine: String) {
        roster.connected(machine)
        locations.connected(machine)
        refreshIcons()
        // The first connection puts the launchers in place.
        checkPath()
    }

    override fun machines(all: List<MachineRecord>) = locations.machines(all)

    override fun snapshot(data: AgentsSnapshot) {
        roster.snapshot(data)
        rosterChanged()
        commands.connected()
        attachments.rebind()
        if (!restored) {
            restored = true
            workspace.restorePins()
        }
    }

    override fun changed(change: AgentsChange) {
        if (change is AgentsChange.Updated) workspace.ended(change.agent)
        roster.change(change)
        rosterChanged()
        // JB-33. The terminals of a machine that is back follow its agents again.
        if (change is AgentsChange.Machine && change.machine.synced) attachments.rebind(change.machine.machine)
    }

    override fun lost(problem: String) {
        popups.close()
        if (problem.isNotEmpty() && roster.problem.isEmpty()) notices.show(Notice(
            words.t("Could not start Facade Code"), words.reason(problem),
            words.t("Facade Code could not start: {0}. Select Show Log for details.", problem),
            actions = listOf(Notice.Action(words.t("Show Log"), ShowLogAction::showLog))))
        roster.disconnected(problem)
        refresh()
    }

    private fun rosterChanged() {
        locations.resolve(roster.all.associate { it.run to it.folder }, store.places)
        tabs.refresh()
        refresh()
    }

    // JB-5. Several changes within two frames repaint the rows once.
    private val render = Timer(32) {
        val state = model.state()
        light.update(roster)
        panel.show(state)
        updateStripe()
    }.apply { isRepeats = false }

    private fun refresh() { if (!disposed && !render.isRunning) render.start() }

    private val stripeName = window.stripeTitle
    private val stripe = window.icon?.let {
        // The IDE can cache tinted icons after the project closes.
        val manager = WeakReference(ToolWindowManager.getInstance(project))
        StripeIcons(it, window.id) { manager.get()?.activeToolWindowId }
    }

    // JB-24. Change the icon in the same event as the tab or popup, before the batched row repaint.
    private fun updateStripe() {
        if (disposed || stripe == null) return
        val visible = panel.component.isShowing
        val title = stripeTitle(stripeName, panel.state.alertCount, words)
        val next = stripe.icon(visible, panel.hasActiveRow || popups.hasPopup, panel.state.alert, title)
        if (window.icon !== next) window.setIcon(next)
    }

    override fun dispose() {
        disposed = true
        popups.close()
        render.stop()
        light.close()
        attachments.close()
        connection.close()
    }
}
