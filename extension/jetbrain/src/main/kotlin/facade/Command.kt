package facade

import com.intellij.openapi.actionSystem.ActionUpdateThread
import com.intellij.openapi.actionSystem.AnActionEvent
import com.intellij.openapi.fileEditor.FileEditorManager
import com.intellij.openapi.project.DumbAwareAction
import com.intellij.openapi.project.Project
import com.intellij.openapi.util.Key
import com.intellij.openapi.wm.ToolWindowManager
import com.intellij.openapi.wm.WindowManager
import facade.panel.Commands
import facade.terminal.TerminalFile

// CMD-1. Find Action and custom keymaps use the same pickers as the tool window.
class Command : DumbAwareAction() {
    override fun actionPerformed(event: AnActionEvent) {
        val project = event.project ?: return
        val command = event.actionManager.getId(this)?.substringAfterLast('.') ?: return
        run(project, command)
    }

    companion object {
        internal fun run(project: Project, command: String) {
            val tool = ToolWindowManager.getInstance(project).getToolWindow("Facade Code") ?: return
            tool.activate({
                tool.contentManager.getContent(0)?.getUserData(EXECUTE)?.invoke(command)
            }, true)
        }

        internal val EXECUTE = Key.create<(String) -> Unit>("facade.execute")
    }
}

// JB-38. Resolve the target in the project without activating the tool window or changing focus.
// Asking for Find Action's enabled state must never open a tool window or start a connection.
class AgentCommand : DumbAwareAction() {
    override fun getActionUpdateThread() = ActionUpdateThread.EDT

    private fun action(event: AnActionEvent): (() -> Unit)? {
        val project = event.project ?: return null
        val id = event.actionManager.getId(this)?.substringAfterLast('.') ?: return null
        val tool = ToolWindowManager.getInstance(project).getToolWindow("Facade Code") ?: return null
        val component = tool.contentManagerIfCreated?.getContent(0)?.component ?: return null
        val commands = component.getClientProperty(Commands::class.java) as? Commands ?: return null
        val editor = FileEditorManager.getInstance(project).selectedEditor
        val owner = editor?.component?.takeIf { it.isShowing } ?: WindowManager.getInstance().getFrame(project)?.rootPane
        return commands.agentAction(id, (editor?.file as? TerminalFile)?.key, owner)
    }

    override fun update(event: AnActionEvent) {
        event.presentation.isEnabled = action(event) != null
    }

    override fun actionPerformed(event: AnActionEvent) {
        action(event)?.invoke()
    }
}
