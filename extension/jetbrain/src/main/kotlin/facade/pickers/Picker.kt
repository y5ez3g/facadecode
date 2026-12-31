package facade.pickers

import com.intellij.openapi.project.Project
import com.intellij.openapi.ui.popup.JBPopup
import com.intellij.openapi.ui.popup.JBPopupFactory
import com.intellij.openapi.ui.popup.JBPopupListener
import com.intellij.openapi.ui.popup.LightweightWindowEvent
import com.intellij.openapi.ui.popup.ListPopupStepEx
import com.intellij.openapi.ui.popup.ListSeparator
import com.intellij.openapi.ui.popup.PopupStep
import com.intellij.openapi.ui.popup.util.BaseListPopupStep
import com.intellij.openapi.util.text.StringUtil
import com.intellij.ui.JBColor
import com.intellij.ui.awt.RelativePoint
import com.intellij.util.ui.JBUI
import com.intellij.util.ui.StatusText
import facade.drawing.clipped
import facade.drawing.px
import facade.framework.Folder
import facade.shared.Post
import java.awt.Color
import java.awt.Component
import java.awt.Font
import java.awt.Graphics
import java.awt.Point
import java.awt.event.ComponentAdapter
import java.awt.event.ComponentEvent
import java.awt.event.MouseAdapter
import java.awt.event.MouseEvent
import javax.swing.Icon
import javax.swing.JComponent
import javax.swing.JLayeredPane
import javax.swing.SwingUtilities

internal class Row(
    val title: String,
    val detail: String = "",
    val icon: Icon? = null,
    val preferred: Boolean = false,
    val search: String = "",
    val hint: String = "",
    val separator: Boolean = false,
    val children: (() -> List<Row>)? = null,
    val run: () -> Unit = {}
) {
    val index get() = "$title $detail $search $hint".trim()
}

// JB-7. Use the IDE's menu renderer, navigation, nested steps and speed search.
internal class Choices(
    title: String?,
    rows: List<Row>,
    private val chosen: (Row) -> Unit
) : BaseListPopupStep<Row>(title, rows), ListPopupStepEx<Row> {
    init {
        rows.indexOfFirst { it.preferred }.takeIf { it >= 0 }?.let { defaultOptionIndex = it }
    }

    override fun getTextFor(value: Row) = StringUtil.shortenTextWithEllipsis(value.title, 40, 8)
    override fun getIconFor(value: Row) = value.icon
    override fun getSecondaryTextFor(value: Row) = value.detail.takeIf { it.isNotEmpty() }?.let {
        StringUtil.shortenTextWithEllipsis(it, 32, 16)
    }
    override fun getTooltipTextFor(value: Row): String? = value.hint.ifBlank {
        if (value.title.length > 40 || value.detail.length > 32)
            listOf(value.title, value.detail).filter { it.isNotEmpty() }.joinToString(" · ")
        else null
    }
    override fun setEmptyText(emptyText: StatusText) = Unit
    override fun getSeparatorAbove(value: Row) = if (value.separator) ListSeparator() else null
    override fun isSpeedSearchEnabled() = values.size > 2
    override fun getIndexedString(value: Row) = value.index
    override fun hasSubstep(selectedValue: Row) = selectedValue.children != null
    override fun onChosen(selectedValue: Row, finalChoice: Boolean): PopupStep<*>? {
        val children = selectedValue.children
        if (children != null) return Choices(null, children(), chosen)
        return doFinalStep { chosen(selectedValue) }
    }
}

/** Opens the pickers of one panel in its window, one at a time. A new one replaces the last. */
internal class Popups(
    val project: Project, val panel: JComponent, val post: Post, val changed: () -> Unit
) {
    val hasPopup get() = active?.hasPopup == true
    private var active: Picker? = null

    fun begin(button: Component? = null, point: Point? = null): Picker {
        close()
        return Picker(this, button, point).also { active = it }
    }

    fun close() {
        active?.close()
        active = null
    }

    fun locationsChanged() = active?.locationsChanged?.invoke()
}

// JB-7. One invocation owns its anchor, even across asynchronous lookups and nested choices.
// Discard a late response if another command took its place or the panel was hidden.
internal class Picker(
    private val host: Popups,
    private val button: Component? = null,
    private val point: Point? = null
) {
    val hasPopup get() = popup != null
    private var popup: JBPopup? = null
        set(value) {
            field = value
            host.changed()
        }
    private var child: JBPopup? = null
    private var closed = false
    private var centered = false
    private var afterChoice: (() -> Unit)? = null
    private val panel get() = host.panel

    /** Runs when folders, checkouts or machines are read again while this picker is open. */
    var locationsChanged: (() -> Unit)? = null

    /** A centered picker belongs to the IDE window, so it outlives a tool window that hides itself. */
    val current get() = !closed && (centered || panel.isShowing)

    fun close() {
        closed = true
        locationsChanged = null
        child?.cancel()
        popup?.cancel()
        popup = null
        releaseRow()
    }

    private fun releaseRow() {
        val release = afterChoice
        afterChoice = null
        release?.invoke()
    }

    private fun track(next: JBPopup, onClose: (Boolean) -> Unit) {
        popup = next
        next.addListener(object : JBPopupListener {
            override fun onClosed(event: LightweightWindowEvent) {
                if (popup === next) popup = null
                onClose(event.isOk)
            }
        })
    }

    private fun show(next: JBPopup) {
        when {
            point != null -> next.show(RelativePoint(panel, Point(
                point.x.coerceIn(0, panel.width), point.y.coerceIn(0, panel.height))))
            button != null && button.isShowing &&
                SwingUtilities.getWindowAncestor(button) === SwingUtilities.getWindowAncestor(panel) ->
                next.showUnderneathOf(button)
            else -> next.show(RelativePoint(panel, Point(JBUI.scale(6), 0)))
        }
    }

    // JB-7. Everything that opens in the middle of the IDE shares one center and top edge.
    private fun center(next: JBPopup, frame: JComponent, width: Int) {
        centered = true
        next.show(RelativePoint(frame, pickerOrigin(frame.size, width)))
    }

    private fun rowMenu(step: Choices) = JBPopupFactory.getInstance().createListPopup(step, 12).apply {
        setHandleAutoSelectionBeforeShow(false)
        setMinimumSize(JBUI.size(208, 0))
    }

    // JB-28. Nested actions share their owner's lifetime. A close from a replaced picker
    // cannot send a pending edit or resurrect the old list.
    fun menu(owner: JComponent, right: Point, rows: List<Row>, onClose: () -> Unit) {
        if (!current || !owner.isShowing) return onClose()
        child?.cancel()
        val menu = rowMenu(Choices(null, rows) { row ->
            host.post.run { if (current && child == null) row.run() }
        })
        child = menu
        menu.addListener(object : JBPopupListener {
            override fun onClosed(event: LightweightWindowEvent) {
                if (child === menu) child = null
                onClose()
            }
        })
        val width = maxOf(px(208), menu.content.preferredSize.width)
        menu.show(RelativePoint(owner, Point(right.x - width, right.y)))
    }

    fun machines(title: String, view: MachinePicker) {
        if (!current) return
        val frame = SwingUtilities.getRootPane(panel) ?: return
        view.fit(frame.size)
        val next = JBPopupFactory.getInstance().createComponentPopupBuilder(view.body, view.list)
            .setProject(host.project).setTitle(title).setRequestFocus(true)
            .setCancelCallback { child == null || closed }.setCancelOnOtherWindowOpen(false)
            .setCancelKeyEnabled(true).setCancelOnClickOutside(true).createPopup()
        track(next) {
            locationsChanged = null
            closed = true
            child?.cancel()
        }
        center(next, frame, view.body.preferredSize.width)
        view.reveal()
    }

    fun pick(title: String?, rows: List<Row>, onClose: () -> Unit = {}) {
        if (!current || rows.isEmpty()) return onClose()
        val step = Choices(title, rows) { row ->
            host.post.run {
                try {
                    if (current) row.run()
                } finally {
                    releaseRow()
                }
            }
        }
        val list = rowMenu(step)
        // JB-13. IntelliJ closes the list before invoking its final action. Keep the row
        // highlighted until details can take ownership, including across an EDT repaint.
        track(list) { accepted ->
            if (accepted && !closed) afterChoice = onClose else onClose()
        }
        show(list)
    }

    // JB-7, JB-27. Measure the opening viewport against the IDE frame before showing it.
    // JB-10. [accepted] runs once, only after Enter or the confirmation button. Escape, a click
    // outside and another picker all cancel.
    fun centered(view: AgentPicker, accepted: () -> Unit = {}) {
        if (!current) return
        val frame = SwingUtilities.getRootPane(panel) ?: return
        view.fit(frame.size)
        val title = clipped(view.title, panel.getFontMetrics(JBUI.Fonts.label().deriveFont(Font.BOLD)),
            view.body.preferredSize.width - JBUI.scale(52))
        val next = JBPopupFactory.getInstance().createComponentPopupBuilder(view.body, view.focus)
            .setProject(host.project).setTitle(title).setRequestFocus(true)
            .setCancelCallback { closed || (!view.choosingFolder && child == null) }
            .setCancelOnOtherWindowOpen(view.kind != PickerKind.LAUNCH)
            .setCancelKeyEnabled(view.kind != PickerKind.LAUNCH).setCancelOnClickOutside(true).createPopup()
        popup = next
        view.popup = next
        next.addListener(object : JBPopupListener {
            override fun onClosed(event: LightweightWindowEvent) {
                if (popup !== next) return
                popup = null
                locationsChanged = null
                val replaced = closed
                closed = true
                child?.cancel()
                if (event.isOk && !replaced) accepted()
            }
        })
        center(next, frame, view.body.preferredSize.width)
        view.revealSelection()
    }

    // JB-29. Block only the parent popup. The IDE owns its glass pane and the child
    // popup's window. Do not change either or let a dismissing click start a CLI.
    private fun shield(owner: JComponent, edit: JBPopup): () -> Unit {
        val layers = owner.rootPane?.layeredPane ?: return {}
        val shade = object : JComponent() {
            private val tint = JBColor(Color(26, 34, 44, 29), Color(12, 13, 17, 102))
            override fun paintComponent(g: Graphics) {
                g.color = tint
                g.fillRect(0, 0, width, height)
            }
        }
        fun align() { shade.bounds = SwingUtilities.convertRectangle(owner, owner.visibleRect, layers) }
        val resize = object : ComponentAdapter() {
            override fun componentResized(event: ComponentEvent) = align()
        }
        owner.addComponentListener(resize)
        align()
        shade.addMouseListener(object : MouseAdapter() {
            override fun mousePressed(event: MouseEvent) {
                event.consume()
                if (!edit.isDisposed) edit.cancel()
            }
        })
        shade.addMouseWheelListener { it.consume() }
        layers.add(shade, JLayeredPane.MODAL_LAYER, 0)
        shade.repaint()
        return {
            owner.removeComponentListener(resize)
            layers.remove(shade)
            layers.repaint(shade.bounds)
        }
    }

    private fun inputTitle(title: String, width: Int) =
        clipped(title, panel.getFontMetrics(JBUI.Fonts.label().deriveFont(Font.BOLD)), width - px(36))

    // JB-29. The IDE can drop the outer border when installing the window.
    // Only the caption shares the 148 px interior with the form.
    private fun captionHeight(content: JComponent, body: JComponent) =
        content.preferredSize.height - content.insets.top - content.insets.bottom - body.preferredSize.height

    private fun showChild(next: JBPopup, owner: JComponent, width: Int) {
        next.show(RelativePoint(owner, inputOrigin(owner.width, width)))
    }

    // JB-18, JB-28, JB-29. Keep the same window and shade for the entire choice.
    // Only Escape from the list reopens the dropdown. An outside click just dismisses.
    fun location(view: LocationPicker, back: () -> Unit, submit: (Folder) -> Unit) {
        val parent = popup ?: return
        if (!current || child != null) return
        val frame = SwingUtilities.getRootPane(panel) ?: return
        view.machines.fit(frame.size)
        val width = view.machines.body.preferredSize.width
        val next = JBPopupFactory.getInstance().createComponentPopupBuilder(view.body, view.machines.list)
            .setProject(host.project).setRequestFocus(true).setTitle(inputTitle(view.title, width))
            .setCancelCallback { closed || !view.browsing }.setCancelOnOtherWindowOpen(false)
            .setCancelKeyEnabled(false).setCancelOnClickOutside(true).createPopup()
        view.titleHeight = captionHeight(next.content, view.body)
        view.changed = {
            val form = view.form
            next.setCaption(inputTitle(form?.title ?: view.title, width))
            next.pack(false, true)
            val focus = form?.field ?: view.machines.list
            val root = SwingUtilities.getRootPane(view.body)
            if (root != null && root !== frame) root.defaultButton = form?.ok
            SwingUtilities.invokeLater { if (focus.isShowing) focus.requestFocusInWindow() }
        }
        var answer: Folder? = null
        var returnToList = false
        view.escape = {
            returnToList = true
            next.cancel()
        }
        view.accept = {
            if (current && !next.isDisposed) {
                answer = it
                next.closeOk(null)
            }
        }
        child = next
        val uncover = shield(parent.content, next)
        next.addListener(object : JBPopupListener {
            override fun onClosed(event: LightweightWindowEvent) {
                view.close()
                uncover()
                if (child === next) child = null
                host.post.run {
                    if (current && popup === parent && child == null) {
                        val folder = answer
                        if (event.isOk && folder != null) submit(folder) else if (returnToList) back()
                    }
                }
            }
        })
        showChild(next, parent.content, width)
        view.machines.reveal()
    }

    // JB-7, JB-29. Rename Agent is independent. A machine or launch editor is owned by
    // the existing popup, whose input and selection stay alive until that edit finishes.
    fun edit(form: PickerForm, onClose: () -> Unit = {}, cancel: () -> Unit = {},
             editor: JComponent? = null, submit: (String) -> Unit) {
        // JB-38. A shortcut in an agent tab can open Rename while the panel is closed.
        val owner = editor?.takeIf { it.isShowing } ?: panel
        if (owner !== panel) centered = true
        val frame = SwingUtilities.getRootPane(owner)
        if (!current || frame == null || child != null) return onClose()
        val parent = popup
        val width = inputWidth(frame.size)
        val title = inputTitle(form.title, width)
        val edit = JBPopupFactory.getInstance().createComponentPopupBuilder(form.body, form.field)
            .setProject(host.project).setRequestFocus(true).setTitle(title)
            .setCancelKeyEnabled(true).setCancelOnClickOutside(true).createPopup()
        form.fit(width, captionHeight(edit.content, form.body))
        var answer: String? = null
        form.accept = { value ->
            if (current && !edit.isDisposed) {
                answer = value
                edit.closeOk(null)
            }
        }
        form.dismiss = { edit.cancel() }
        if (parent == null) popup = edit else child = edit
        val uncover = parent?.let { shield(it.content, edit) }
        edit.addListener(object : JBPopupListener {
            override fun onClosed(event: LightweightWindowEvent) {
                form.close()
                uncover?.invoke()
                if (parent == null && popup === edit) popup = null
                if (child === edit) child = null
                host.post.run {
                    onClose()
                    if (current && popup === parent) {
                        val value = answer
                        if (event.isOk && value != null) submit(value) else cancel()
                    }
                }
            }
        })
        if (parent == null) center(edit, frame, width) else showChild(edit, parent.content, width)
        val root = SwingUtilities.getRootPane(form.body)
        if (root != null && root !== frame) root.defaultButton = form.ok
    }
}
