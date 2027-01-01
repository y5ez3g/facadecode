package facade.panel

import com.intellij.icons.AllIcons
import com.intellij.openapi.actionSystem.ActionToolbar
import com.intellij.openapi.actionSystem.DefaultActionGroup
import com.intellij.openapi.project.DumbAwareAction
import com.intellij.openapi.util.IconLoader
import com.intellij.openapi.wm.ToolWindow
import com.intellij.util.ui.JBDimension
import com.intellij.util.ui.JBUI
import facade.shared.Words
import java.awt.Component
import java.awt.Font
import java.awt.event.ComponentAdapter
import java.awt.event.ComponentEvent
import javax.swing.Icon
import javax.swing.JComponent

// JB-7. A tool window uses the standard action button with a border on both sides.
// The main toolbar has a separate size that grows when IDE compact mode is off.
internal fun headerButtonWidth(): Int {
    val border = JBUI.CurrentTheme.Toolbar.toolbarButtonInsets()
    return JBDimension.create(ActionToolbar.DEFAULT_MINIMUM_BUTTON_SIZE).width() + border.left + border.right
}

// JB-7, JB-12. Options and Hide occupy the last two slots. Restore a hidden action
// after two pixels of slack so one-pixel reversals do not repeatedly rebuild the toolbar.
internal fun headerCapacity(room: Int, buttonWidth: Int, shown: Int): Int =
    (1..3).count { slot ->
        val slack = if (shown in 0 until slot) 2 else 0
        room >= (2 + slot) * buttonWidth + slack
    }

// JB-7. The tool window's native title and Options menu carry the panel's commands.
internal class Header(
    private val window: ToolWindow,
    private val component: JComponent,
    private val words: Words,
    private val execute: (command: String, button: Component?) -> Unit
) {
    // JB-24. Measure the stable tool window title independently of the stripe tooltip.
    private val name = window.stripeTitle
    private var shown = -1

    private fun action(key: String, icon: Icon, label: String = words.command(key).replace("...", "…")) =
        DumbAwareAction.create(label, icon) { event ->
            execute(key, event.inputEvent?.component)
        }

    private fun toolbar(name: String) = IconLoader.getIcon("/icons/$name.svg", javaClass)

    private val primary = listOf(
        action("filter", toolbar("filter")),
        action("resumeAgent", toolbar("resume")),
        action("newAgent", toolbar("newAgent"))
    )
    private val machines = action("manageMachines", AllIcons.Nodes.Desktop)
    private val path = action("installCommand", AllIcons.Actions.Install)
    private val settings = action("openSettings", AllIcons.General.Settings, words.t("Facade Code Settings…"))
    private var offerPath = false

    fun offerInstallation(available: Boolean) {
        if (offerPath == available) return
        offerPath = available
        options()
    }

    private fun options() {
        val more = listOfNotNull(machines, path.takeIf { offerPath }, settings)
        window.setAdditionalGearActions(DefaultActionGroup(primary.dropLast(shown) + more))
    }

    fun install() {
        layout()
        component.addPropertyChangeListener("UI") { layout() }
        component.addComponentListener(object : ComponentAdapter() {
            override fun componentResized(event: ComponentEvent) = layout()
        })
    }

    // Keep New Agent visible longest. The native title and its Options menu share this width.
    private fun layout() {
        // JB-7. The label clips at the toolbar edge. The toolbar already includes its own
        // leading gap, so reserving the label's trailing padding as well hides actions early.
        val title = JBUI.CurrentTheme.ToolWindow.headerFont()
        val font = title.deriveFont(Font.BOLD, title.size + JBUI.CurrentTheme.ToolWindow.overrideHeaderFontSizeOffset())
        val label = component.getFontMetrics(font).stringWidth(name)
        val toolbar = JBUI.CurrentTheme.ToolWindow.headerToolbarLeftRightInsets()
        val fixed = JBUI.CurrentTheme.ToolWindow.headerLabelLeftRightInsets().left + label + toolbar.left + toolbar.right
        val capacity = headerCapacity(component.width - fixed, headerButtonWidth(), shown)
        if (capacity == shown) return
        shown = capacity
        window.setTitleActions(primary.takeLast(shown))
        options()
    }
}
