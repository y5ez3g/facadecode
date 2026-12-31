package facade.terminal

import com.intellij.openapi.Disposable
import com.intellij.openapi.actionSystem.ActionPlaces
import com.intellij.openapi.actionSystem.AnAction
import com.intellij.openapi.actionSystem.AnActionEvent
import com.intellij.openapi.actionSystem.AnActionResult
import com.intellij.openapi.actionSystem.ex.AnActionListener
import com.intellij.openapi.application.ApplicationInfo
import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.fileEditor.FileEditorManager
import com.intellij.openapi.fileEditor.FileEditorManagerEvent
import com.intellij.openapi.fileEditor.FileEditorManagerListener
import com.intellij.openapi.fileEditor.ex.FileEditorManagerEx
import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.VirtualFile
import com.intellij.ui.tabs.JBTabsEx
import com.jediterm.core.util.TermSize
import com.jediterm.terminal.ProcessTtyConnector
import com.pty4j.PtyProcess
import com.pty4j.PtyProcessBuilder
import com.pty4j.WinSize
import facade.framework.AgentRef
import facade.framework.AgentRun
import facade.shared.Post
import java.util.concurrent.Executor

/** Runs a program that needs the person, such as an SSH sign-in, in its own terminal tab. */
internal interface CommandTerminal {
    /**
     * Answers on the event thread, once the program ends or if it cannot start. [environment] is read
     * off that thread, because the IDE can still be loading it from the person's shell.
     */
    fun run(title: String, command: List<String>, environment: () -> Map<String, String>,
            ended: () -> Unit, failed: (Throwable) -> Unit)
}

// The connector that the IDE brings for this takes another type of process since 263.
private class CommandConnector(private val process: PtyProcess) : ProcessTtyConnector(process, Charsets.UTF_8) {
    override fun getName() = "Facade Code"
    override fun resize(size: TermSize) {
        if (isConnected) process.winSize = WinSize(size.columns, size.rows)
    }
}

internal class EditorTabs(
    private val project: Project,
    private val background: Executor,
    private val post: Post,
    private val attachments: Attachments,
    private val icon: (cli: String) -> String,
    private val light: WorkingLight
) : TabStrip, CommandTerminal {
    private val editors get() = FileEditorManagerEx.getInstanceEx(project)
    private val open get() = editors.openFiles.filterIsInstance<TerminalFile>()
    private var front: VirtualFile? = null
    /** What came to the front although nobody chose it: a tab that opened alone, or what follows a closed file. */
    private var unchosen: VirtualFile? = null
    /** The tabs that [add] is opening behind the current file. The IDE shows each in front until it is open. */
    private val behind = mutableSetOf<VirtualFile?>()
    private var writingPin = false
    private lateinit var tabs: Tabs

    // JB-11. The callback is part of FileEditorManagerListener in 263, but absent from the 252 SDK.
    // Declaring its signature here lets the same listener work on both.
    private interface PinListener {
        fun filePinStateChanged(source: FileEditorManager, file: VirtualFile)
    }

    // The IDE reports a selection later, from a coroutine. Compare the file that is in front by then, so
    // that a tab added behind it never counts as the person's choice.
    fun listen(parent: Disposable, tabs: Tabs, savePin: (AgentRun, Boolean) -> Unit) {
        fun readPin(file: VirtualFile) {
            val key = (file as? TerminalFile)?.key ?: return
            if (writingPin) return
            for (window in editors.windows) {
                if (!window.isFileOpen(file)) continue
                if (tabs.pinChanged(key, window.isFilePinned(file), savePin)) {
                    (window.tabbedPane.tabs as? JBTabsEx)?.updateTabActions(true)
                    return
                }
            }
        }
        this.tabs = tabs
        front = editors.selectedFiles.firstOrNull()
        var leaving: VirtualFile? = null
        val bus = project.messageBus.connect(parent)
        bus.subscribe(FileEditorManagerListener.Before.FILE_EDITOR_MANAGER, object : FileEditorManagerListener.Before {
            override fun beforeFileClosed(source: FileEditorManager, file: VirtualFile) {
                leaving = editors.selectedFiles.firstOrNull()
            }
        })
        bus.subscribe(FileEditorManagerListener.FILE_EDITOR_MANAGER,
            object : FileEditorManagerListener, PinListener {
                override fun filePinStateChanged(source: FileEditorManager, file: VirtualFile) = readPin(file)

                override fun fileOpened(source: FileEditorManager, file: VirtualFile) {
                    // A split can open another view without going through show or add.
                    (file as? TerminalFile)?.key?.let(tabs::syncPin)
                }

                override fun selectionChanged(event: FileEditorManagerEvent) = follow()

                // The IDE has already brought the next file to the front. It does not report that if the closed tab
                // was still opening. If the person chose another file before, that one was in front already.
                override fun fileClosed(source: FileEditorManager, file: VirtualFile) {
                    if (file != leaving) return
                    unchosen = editors.selectedFiles.firstOrNull()
                    ApplicationManager.getApplication().invokeLater({ follow() }, project.disposed)
                }
            })

        // Earlier IDEs report the action, but have no Pin event. The pin on the tab itself is the
        // close button in its pinned state. Neither action necessarily targets the selected editor.
        if (ApplicationInfo.getInstance().build.baselineVersion < 263) {
            ApplicationManager.getApplication().messageBus.connect(parent).subscribe(AnActionListener.TOPIC,
                object : AnActionListener {
                    override fun afterActionPerformed(action: AnAction, event: AnActionEvent, result: AnActionResult) {
                        val pins = event.actionManager.getId(action)?.startsWith("PinActive") == true
                        if (!pins && event.place != ActionPlaces.EDITOR_TAB) return
                        if (event.project == project) open.forEach(::readPin)
                    }
                })
        }
    }

    /** Tells [tabs] which file is in front now, if that changed. */
    private fun follow() {
        val file = editors.selectedFiles.firstOrNull()
        if (file == front || file in behind) return
        front = file
        // Closing the last tab chooses no other, and the IDE can report it after the next request.
        tabs.selected((file as? TerminalFile)?.key, chose = file != null && file !== unchosen)
        if (file != null) unchosen = null
    }

    override val keys get() = open.mapNotNull { it.key }
    private fun find(key: String) = open.find { it.key == key }
    private fun tab(agent: AgentRef, title: String, cli: String) = find(agent.key)
        ?: TerminalFile(title, agent.key, AgentIcon(agent.key, icon(cli), light)) { it.start(attachments.attach(agent)) }

    override fun show(agent: AgentRef, title: String, cli: String) {
        val tab = tab(agent, title, cli)
        front = tab
        unchosen = null
        behind.remove(tab)
        // JB-14. The tab can be open in another split or window.
        editors.openFile(tab, true, true)
    }

    // JB-4. The IDE's public API always selects the tab that it opens. Return to the current file at once.
    // With no file open there is nothing to cover.
    override fun add(agent: AgentRef, title: String, cli: String) {
        val current = editors.selectedFiles.firstOrNull()
        val tab = tab(agent, title, cli)
        if (current == null) unchosen = tab else behind.add(tab)
        editors.openFile(tab, false)
        // While the tab opened, the person can have chosen it or another one, or closed the current file.
        if (behind.remove(tab) && editors.selectedFiles.firstOrNull() === tab) {
            if (current != null && editors.isFileOpen(current)) editors.openFile(current, false) else unchosen = tab
        }
        follow()
    }

    override fun rename(key: String, title: String) {
        val tab = find(key)?.takeIf { it.name != title } ?: return
        tab.rename(this, title)
        editors.updateFilePresentation(tab)
    }

    // JB-11. Change only existing views. The IDE owns the mark, tab order and close button.
    override fun pin(key: String, pinned: Boolean) {
        val file = find(key) ?: return
        writingPin = true
        try {
            for (window in editors.windows) {
                if (!window.isFileOpen(file) || window.isFilePinned(file) == pinned) continue
                window.setFilePinned(file, pinned)
                // The IDE lays out the tab immediately but can leave its close button stale until
                // the next action update. Refresh the native button in the same event.
                (window.tabbedPane.tabs as? JBTabsEx)?.updateTabActions(true)
            }
        } finally {
            writingPin = false
        }
    }

    // Close the file explicitly in each editor window so that detached tabs close too.
    override fun close(key: String) {
        val file = find(key) ?: return
        for (window in editors.windows) if (window.isFileOpen(file)) editors.closeFile(file, window)
    }

    // PICK-53. Only an explicit Add or Sign In opens a PTY. Arguments never pass through a shell.
    override fun run(title: String, command: List<String>, environment: () -> Map<String, String>,
                     ended: () -> Unit, failed: (Throwable) -> Unit) {
        val file = TerminalFile(title, null) { editor ->
            background.execute {
                try {
                    val process = PtyProcessBuilder(command.toTypedArray()).setEnvironment(environment()).start()
                    process.onExit().thenRun { post.run(ended) }
                    ApplicationManager.getApplication().invokeLater {
                        if (project.isDisposed || !editor.isValid) process.destroy()
                        else editor.start(CommandConnector(process))
                    }
                } catch (failure: Exception) { post.run { failed(failure) } }
            }
        }
        editors.openFile(file, true)
    }
}
