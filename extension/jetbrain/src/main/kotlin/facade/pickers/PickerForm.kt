package facade.pickers

import com.intellij.CommonBundle
import com.intellij.ui.DocumentAdapter
import com.intellij.ui.JBColor
import com.intellij.ui.components.JBScrollPane
import com.intellij.ui.components.JBTextField
import com.intellij.ui.components.TextComponentEmptyText
import com.intellij.util.ui.JBUI
import com.intellij.util.ui.UIUtil
import facade.drawing.matchSurface
import facade.drawing.px
import facade.launch.isAbsolutePath
import facade.shared.Words
import java.awt.BorderLayout
import java.awt.Dimension
import java.awt.Point
import javax.swing.BorderFactory
import javax.swing.JPanel
import javax.swing.JTextArea
import javax.swing.event.DocumentEvent

// JB-67, JB-130. These popups focus their fields immediately. Keep the example until the first character.
internal fun inputField(prompt: String, value: String = "") = JBTextField(value).apply {
    emptyText.text = prompt
    TextComponentEmptyText.setupPlaceholderVisibility(this)
}

// JB-29. All five editors use the same field, feedback and action area. Let the IDE
// supply its own title bar, borders, fonts, buttons and keyboard mnemonics.
internal class PickerForm(
    val title: String,
    action: String,
    val hint: String = "",
    value: String = "",
    private val required: String = "",
    private val prompt: String = required,
    private val validate: (String, (String?) -> Unit) -> Unit = { _, finish -> finish(null) }
) {
    // JB-67, JB-130. An example describes an empty field. Only a required field rejects blank input.
    companion object {
        fun renameAgent(words: Words, name: String) = PickerForm(words.t("Rename Agent"), words.t("Rename"),
            value = name, prompt = words.t("Random name"))

        fun renameMachine(words: Words, name: String) = PickerForm(words.t("Rename Machine"), words.t("Rename"),
            hint = words.t("Agent addresses look like a1@{0}.", name), value = name,
            required = words.t("Enter a new machine name"))

        fun addMachine(words: Words) = PickerForm(words.t("Add Machine"), words.t("Continue in Terminal"),
            prompt = words.t("SSH destination, such as user@host"), required = words.t("Enter an SSH destination"))

        fun remote(words: Words, machine: String, inspect: (String, (String?) -> Unit) -> Unit): PickerForm {
            val error = words.t("Enter an absolute folder path")
            return PickerForm(words.t("New Location") + " · " + machine, words.t("Use Folder"),
                prompt = words.t("Folder path, such as /home/you/project"), required = error) { path, finish ->
                if (isAbsolutePath(path)) inspect(path, finish) else finish(error)
            }
        }

        fun branch(words: Words, folder: String) = PickerForm(words.t("New Worktree · {0}", folder),
            words.t("Use Branch"), prompt = words.t("Branch name"), required = words.t("Enter a name for the new branch"))
    }

    val field = inputField(prompt, value).apply {
        getAccessibleContext().accessibleName = title
        selectAll()
    }
    val ok = nativeButton(action)
    val cancel = nativeButton(CommonBundle.getCancelButtonText())
    // JB-59. Errors can include an unbroken absolute path. Wrap at the viewport
    // width and let the IDE scroll only the feedback when even two lines cannot fit.
    private val feedback = JTextArea(hint).apply {
        isEditable = false
        isOpaque = false
        isFocusable = false
        lineWrap = true
        wrapStyleWord = true
        font = JBUI.Fonts.smallFont()
        border = JBUI.Borders.empty(0, 8)
    }
    private val messages = object : JBScrollPane(feedback) {
        override fun doLayout() {
            super.doLayout()
            val metrics = feedback.getFontMetrics(feedback.font)
            val single = metrics.stringWidth(feedback.text) <= viewport.width - px(16) && '\n' !in feedback.text
            val top = if (single) ((viewport.height - metrics.height) / 2).coerceAtLeast(0) else 0
            if (feedback.insets.top != top) feedback.border = BorderFactory.createEmptyBorder(top, px(8), 0, px(8))
            feedback.isFocusable = verticalScrollBar.isVisible
        }
    }.apply {
        border = JBUI.Borders.empty()
        matchSurface(JBUI.CurrentTheme.Popup.BACKGROUND)
    }
    private val controls = JPanel(BorderLayout(px(6), 0)).apply {
        isOpaque = false
        add(cancel, BorderLayout.WEST)
        add(ok, BorderLayout.EAST)
    }
    val body = JPanel(BorderLayout()).apply {
        background = JBUI.CurrentTheme.Popup.BACKGROUND
        add(JPanel(BorderLayout()).apply {
            background = JBUI.CurrentTheme.Popup.BACKGROUND
            border = JBUI.Borders.empty(6, 5, 0, 5)
            add(field)
        }, BorderLayout.NORTH)
        add(messages)
        add(JPanel(BorderLayout()).apply {
            isOpaque = false
            border = JBUI.Borders.compound(
                JBUI.Borders.customLine(JBUI.CurrentTheme.Popup.separatorColor(), 1, 0, 0, 0),
                JBUI.Borders.empty(5, 5, 5, 5))
            add(controls, BorderLayout.EAST)
        }, BorderLayout.SOUTH)
    }

    private var checking = false
    private var closed = false
    private var error = false
    var accept: (String) -> Unit = {}
    var dismiss: () -> Unit = {}

    init {
        field.bindKey("ENTER", ::submit)
        ok.bindKey("ENTER", ::submit)
        cancel.bindKey("ENTER") { dismiss() }
        ok.addActionListener { submit() }
        cancel.addActionListener { dismiss() }
        field.document.addDocumentListener(object : DocumentAdapter() {
            override fun textChanged(e: DocumentEvent) {
                if (error) feedback(null) else describe()
            }
        })
        feedback(null)
    }

    // Measure with the actual popup title at the current density. Larger fonts may require
    // more space. Validation never causes the popup to pack a second time.
    fun fit(width: Int, titleHeight: Int) {
        val metrics = feedback.getFontMetrics(feedback.font)
        val lines = if (width < px(400) || metrics.stringWidth(hint) > width - px(16)) 2 else 1
        val required = body.layout.preferredLayoutSize(body).height - messages.preferredSize.height +
            maxOf(px(22), metrics.height * lines)
        body.preferredSize = Dimension(width, maxOf(required, px(148) - titleHeight))
    }

    private fun feedback(message: String?) {
        error = message != null
        feedback.text = message ?: hint
        feedback.caretPosition = 0
        messages.viewport.viewPosition = Point()
        feedback.foreground = if (error) JBColor.RED else UIUtil.getContextHelpForeground()
        field.putClientProperty("JComponent.outline", if (error) "error" else null)
        describe()
        field.repaint()
    }

    private fun describe() {
        field.accessibleContext.accessibleDescription = feedback.text.ifEmpty {
            if (field.text.isEmpty()) prompt else ""
        }
    }

    fun close() { closed = true }

    private fun submit() {
        if (closed || checking) return
        val value = field.text.trim()
        if (value.isEmpty() && required.isNotBlank()) {
            feedback(required)
            field.requestFocusInWindow()
            return
        }
        checking = true
        ok.isEnabled = false
        field.isEditable = false
        validate(value) { problem ->
            if (closed || !checking) return@validate
            if (problem == null) {
                closed = true
                accept(value)
            } else {
                checking = false
                ok.isEnabled = true
                field.isEditable = true
                feedback(problem)
                field.requestFocusInWindow()
            }
        }
    }
}
