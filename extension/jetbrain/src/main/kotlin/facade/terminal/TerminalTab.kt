package facade.terminal

import com.intellij.diff.tools.util.KeyboardModifierListener
import com.intellij.ide.FileIconProvider
import com.intellij.ide.dnd.FileCopyPasteUtil
import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.editor.colors.EditorColors
import com.intellij.openapi.editor.colors.EditorColorsListener
import com.intellij.openapi.editor.colors.EditorColorsManager
import com.intellij.openapi.fileEditor.FileEditor
import com.intellij.openapi.fileEditor.FileEditorPolicy
import com.intellij.openapi.fileEditor.FileEditorProvider
import com.intellij.openapi.fileEditor.FileEditorState
import com.intellij.openapi.project.DumbAware
import com.intellij.openapi.project.Project
import com.intellij.openapi.util.SystemInfo
import com.intellij.openapi.util.UserDataHolderBase
import com.intellij.openapi.vfs.VirtualFile
import com.intellij.terminal.JBTerminalWidget
import com.intellij.testFramework.LightVirtualFile
import com.intellij.ui.mac.foundation.Foundation
import com.intellij.util.ui.update.UiNotifyConnector
import com.jediterm.terminal.TerminalDisplay
import com.jediterm.terminal.TtyConnector
import com.jediterm.terminal.model.StyleState
import com.jediterm.terminal.model.TerminalTextBuffer
import facade.framework.TerminalColors
import javax.swing.Icon
import org.jetbrains.plugins.terminal.JBTerminalSystemSettingsProvider
import java.awt.datatransfer.Transferable
import java.beans.PropertyChangeListener
import java.io.IOException
import javax.swing.JComponent
import javax.swing.TransferHandler

/** An editor tab with a terminal. Only an agent's tab has a key and a CLI icon. */
internal class TerminalFile(name: String, val key: String?, val icon: AgentIcon? = null, val connect: (TerminalEditor) -> Unit) :
    LightVirtualFile(name)

class TerminalProvider : FileEditorProvider, DumbAware {
    override fun accept(project: Project, file: VirtualFile) = file is TerminalFile
    override fun createEditor(project: Project, file: VirtualFile): FileEditor =
        TerminalEditor(project, file as TerminalFile).also(file.connect)
    override fun getEditorTypeId() = "facade.agent.terminal"
    override fun getPolicy() = FileEditorPolicy.HIDE_DEFAULT_EDITOR
}

class TerminalIcon : FileIconProvider, DumbAware {
    override fun getIcon(file: VirtualFile, flags: Int, project: Project?): Icon? =
        (file as? TerminalFile)?.icon
}

internal class TerminalEditor(project: Project, private val tab: TerminalFile) : UserDataHolderBase(), FileEditor {
    private val widget = if (tab.key == null) JBTerminalWidget(project, JBTerminalSystemSettingsProvider(), this)
        else object : JBTerminalWidget(project, JBTerminalSystemSettingsProvider(), this) {
            override fun createTerminal(display: TerminalDisplay, buffer: TerminalTextBuffer, style: StyleState) =
                AgentTerminal(display, buffer, style)
        }
    private var disposed = false

    fun start(connector: TtyConnector) {
        if (disposed) return connector.close()
        if (connector is Attach) {
            (widget.terminal as AgentTerminal).fits = connector::resize
            fun palette() {
                val scheme = EditorColorsManager.getInstance().globalScheme
                fun hex(color: java.awt.Color) = "#%06x".format(color.rgb and 0xffffff)
                connector.colors(TerminalColors(hex(scheme.defaultForeground), hex(scheme.defaultBackground),
                    hex(scheme.getColor(EditorColors.CARET_COLOR) ?: scheme.defaultForeground)))
            }
            palette()
            ApplicationManager.getApplication().messageBus.connect(this)
                .subscribe(EditorColorsManager.TOPIC, EditorColorsListener { palette() })
        }
        widget.start(connector)
        if (tab.key != null) widget.terminalPanel.transferHandler = TerminalDrop(connector, shiftState())
    }

    // JB-39, TAB-19. MOVE can also mean a plain drag. Never infer Shift from the file operation.
    // On macOS, Finder can own the keyboard for the entire drag. Otherwise use the IDE's
    // modifier tracker, which clears its state on focus loss and supports both Shift keys.
    private fun shiftState(): () -> Boolean {
        if (SystemInfo.isMac) return {
            val shift = 1L shl 17 // NSEventModifierFlagShift
            Foundation.invoke("NSEvent", "modifierFlags").toLong() and shift != 0L
        }
        val keys = KeyboardModifierListener()
        UiNotifyConnector.doWhenFirstShown(widget, { keys.init(widget, this) }, this)
        return { keys.isShiftPressed }
    }

    override fun getFile() = tab
    override fun getComponent(): JComponent = widget
    override fun getPreferredFocusedComponent(): JComponent = widget.terminalPanel
    override fun getName() = "Facade Code"
    override fun isModified() = false
    override fun isValid() = !disposed
    override fun setState(state: FileEditorState) {}
    override fun addPropertyChangeListener(listener: PropertyChangeListener) {}
    override fun removePropertyChangeListener(listener: PropertyChangeListener) {}
    override fun dispose() {
        disposed = true
        if (tab.key != null) widget.terminalPanel.transferHandler = null
    }
}

internal class TerminalDrop(private val connector: TtyConnector, private val shift: () -> Boolean) : TransferHandler() {
    override fun canImport(support: TransferSupport): Boolean {
        if (!support.isDrop || support.sourceDropActions and COPY == 0 || !connector.isConnected ||
            !FileCopyPasteUtil.isFileListFlavorAvailable(support.dataFlavors) || !shift()) return false
        // Never let a file manager delete the originals after a successful Shift-drop.
        support.setDropAction(COPY)
        return true
    }

    override fun importData(support: TransferSupport): Boolean = canImport(support) && insert(support.transferable)

    // One write, no newline and no partial input if any name contains terminal controls.
    internal fun insert(transfer: Transferable): Boolean {
        if (!connector.isConnected || !shift()) return false
        val files = FileCopyPasteUtil.getFiles(transfer) ?: return false
        if (files.isEmpty()) return false
        val paths = files.map { file ->
            val path = file.toAbsolutePath().toString()
            if (path.any(Char::isISOControl)) return false
            if (path.all { it.isLetterOrDigit() || it in "/._-+" }) path
            else "'" + path.replace("'", "'\\''") + "'"
        }
        return try {
            connector.write(paths.joinToString(" "))
            true
        } catch (_: IOException) {
            false
        }
    }
}
