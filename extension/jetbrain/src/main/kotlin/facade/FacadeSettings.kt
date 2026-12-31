package facade

import com.intellij.CommonBundle
import com.intellij.DynamicBundle
import com.intellij.ide.DataManager
import com.intellij.ide.util.PropertiesComponent
import com.intellij.openapi.actionSystem.CommonDataKeys
import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.fileChooser.FileChooserDescriptorFactory
import com.intellij.openapi.options.Configurable
import com.intellij.openapi.options.ConfigurationException
import com.intellij.openapi.options.newEditor.SettingsDialog
import com.intellij.openapi.ui.ComboBox
import com.intellij.openapi.ui.DialogWrapper
import com.intellij.openapi.ui.MessageDialogBuilder
import com.intellij.openapi.ui.TextFieldWithBrowseButton
import com.intellij.ui.dsl.builder.AlignX
import com.intellij.ui.dsl.builder.LabelPosition
import com.intellij.ui.dsl.builder.panel
import com.intellij.ui.dsl.listCellRenderer.textListCellRenderer
import com.intellij.util.ui.UIUtil
import facade.shared.Words
import facade.workspace.StopOnClose
import java.nio.file.InvalidPathException
import java.nio.file.Path
import javax.swing.Action
import javax.swing.JButton
import javax.swing.JComponent

// JB-25. The literal spelling of the path identifies a Framework instance. Do not
// normalize an absolute path, resolve symlinks or migrate any data on Apply.
internal fun resolvedHome(setting: String?, environment: String?, home: String): String? {
    fun absolute(value: String?) = try {
        value?.takeIf { Path.of(it).isAbsolute }
    } catch (_: InvalidPathException) {
        null
    }
    if (setting.isNullOrBlank()) return absolute(environment) ?: Path.of(home, ".facade").toString()
    return absolute(if (setting.startsWith("~/")) home + setting.drop(1) else setting)
}

internal fun facadeHome(home: String): String {
    val env = System.getenv("FACADE_HOME")
    return resolvedHome(PropertiesComponent.getInstance().getValue(HOME_KEY), env, home)
        ?: requireNotNull(resolvedHome(null, env, home))
}

private const val HOME_KEY = "com.facadecode.jetbrains.home"
private const val STOP_KEY = "com.facadecode.jetbrains.stopOnClose"

/** JB-31. What the person chose for every project, or the same default as VS Code. */
internal fun stopOnClose(): StopOnClose {
    val saved = PropertiesComponent.getInstance().getValue(STOP_KEY)
    return StopOnClose.entries.find { it.saved == saved } ?: StopOnClose.DESCENDANTS
}

// JB-25. IDE-wide, machine-local preference. Each project captures its home once.
class FacadeSettings : Configurable {
    private val words = Words(DynamicBundle.getLocale())
    private val properties get() = PropertiesComponent.getInstance()
    private val saved get() = properties.getValue(HOME_KEY).orEmpty()
    private var field: TextFieldWithBrowseButton? = null
    private var stop: ComboBox<StopOnClose>? = null

    override fun getDisplayName() = "Facade Code"

    override fun createComponent(): JComponent {
        val path = TextFieldWithBrowseButton().apply {
            addBrowseFolderListener(null, FileChooserDescriptorFactory.createSingleFolderDescriptor())
            text = saved
        }
        field = path
        val choice = ComboBox(StopOnClose.entries.toTypedArray()).apply {
            renderer = textListCellRenderer { it?.let { choice -> words.stopOnClose(choice.saved) } }
            selectedItem = stopOnClose()
        }
        stop = choice
        return panel {
            // JB-60. Give translated options the full settings width, even at high zoom.
            row {
                cell(path).label(words.t("Facade home"), LabelPosition.TOP).align(AlignX.FILL).resizableColumn()
                    .comment(words.homeDescription(), 42)
            }
            row {
                cell(choice).label(words.t("When a project closes"), LabelPosition.TOP)
                    .comment(words.t("Restarting the IDE keeps agents running. Pinned agents return when you reopen the project."), 42)
            }
            row {
                link(words.t("Edit facade.json")) { edit(path) }
            }
        }
    }

    // An editor tab cannot receive focus behind the modal Settings window. Leave
    // uncommitted changes on other pages alone unless the user explicitly applies them.
    // JB-127. Apply and Open saves the draft. Cancel leaves the dialog and its changes in place.
    private fun edit(component: JComponent) {
        val data = DataManager.getInstance().getDataContext(component)
        val project = CommonDataKeys.PROJECT.getData(data) ?: return
        val dialog = DialogWrapper.findInstance(component) as? SettingsDialog
        if (dialog != null) {
            if (isModified || unsaved(dialog)) {
                if (!MessageDialogBuilder.okCancel(displayName, words.t("Apply changes and open the active facade.json?"))
                        .yesText(words.t("Apply and Open")).ask(component)) return
            }
            dialog.doOKAction()
            if (dialog.isShowing) return
        }
        ApplicationManager.getApplication().invokeLater {
            if (!project.isDisposed) Command.run(project, "openSettingsFile")
        }
    }

    // The IDE enables Apply exactly while a page has changes. Ask if there is no such button to tell.
    private fun unsaved(dialog: DialogWrapper) = UIUtil.findComponentsOfType(dialog.rootPane, JButton::class.java)
        .find { it.action?.getValue(Action.NAME) == CommonBundle.getApplyButtonText() }?.isEnabled != false

    override fun getPreferredFocusedComponent() = field?.textField
    override fun isModified() = field?.let { it.text.trim() != saved } == true || stop?.let { it.item != stopOnClose() } == true
    override fun reset() {
        field?.text = saved
        stop?.item = stopOnClose()
    }

    override fun apply() {
        val value = field?.text?.trim() ?: return
        if (resolvedHome(value, null, System.getProperty("user.home")) == null)
            throw ConfigurationException(words.homePattern())
        properties.setValue(HOME_KEY, value.ifBlank { null })
        stop?.let { properties.setValue(STOP_KEY, it.item.saved) }
    }

    override fun disposeUIResources() {
        field?.dispose()
        field = null
        stop = null
    }
}
