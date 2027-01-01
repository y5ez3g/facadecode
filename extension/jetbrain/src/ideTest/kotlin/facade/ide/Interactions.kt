package facade.ide

import com.intellij.openapi.options.ShowSettingsUtil
import com.intellij.openapi.options.advanced.AdvancedSettings
import com.intellij.openapi.project.DumbService
import com.intellij.openapi.ui.TextFieldWithBrowseButton
import com.intellij.openapi.wm.ToolWindowManager
import com.intellij.openapi.wm.WindowManager
import com.intellij.ui.components.fields.ExtendableTextField
import com.intellij.util.ui.UIUtil
import facade.Command
import facade.FacadeSettings
import facade.framework.Decode
import facade.framework.Folder
import facade.framework.rows
import facade.ide.Service.now
import facade.launch.LaunchPlace
import facade.launch.machineRows
import facade.panel.Commands
import facade.panel.DetailFacts
import facade.panel.model.AgentRow
import facade.pickers.Choice
import facade.pickers.Row
import facade.workspace.FilterMode
import java.awt.Component
import java.awt.KeyboardFocusManager
import java.awt.Toolkit
import java.awt.event.FocusEvent
import java.awt.event.InputEvent
import java.awt.event.KeyEvent
import java.awt.event.MouseEvent
import java.nio.file.Files
import java.nio.file.Path
import javax.swing.JButton
import javax.swing.JComboBox
import javax.swing.JComponent
import javax.swing.JDialog
import javax.swing.JList
import javax.swing.JTextField
import javax.swing.RootPaneContainer
import javax.swing.SwingUtilities
import javax.swing.text.JTextComponent

/**
 * JB-43. Only the isolated IDE receives these synthetic key and mouse events. Its event
 * queue routes each key through the focused component, popups and the IDE keymap.
 */
internal object Interactions {
    private val window get() = Window.current
    // In a background IDE the OS can leave focusOwner null. Use the focus target recorded
    // by AWT for each window without bringing the IDE to the front.
    private fun windows() = java.awt.Window.getWindows().filter { it.isShowing && it.isFocusableWindow }
    private val focus get() = windows().lastOrNull()?.mostRecentFocusOwner

    private inline fun <reified T : JComponent> showing(): List<T> =
        java.awt.Window.getWindows().filter { it.isShowing }.flatMap {
            UIUtil.findComponentsOfType((it as? RootPaneContainer)?.rootPane, T::class.java).filter { component -> component.isShowing }
        }

    private fun diagnostics() = listOf("focus=${focus?.javaClass?.name}",
        "windows=" + windows().map { it.javaClass.simpleName + "=" + it.mostRecentFocusOwner?.javaClass?.name },
        "lists=" + showing<JList<*>>().map { it.accessibleContext.accessibleName to it.selectedIndex },
        "fields=" + showing<JTextField>().map { it.accessibleContext.accessibleName },
        "dialogs=" + showing<JButton>().map { it.text }.filterNotNull().filter(String::isNotBlank),
        window.notices())

    private val keyboard get() = KeyboardFocusManager.getCurrentKeyboardFocusManager()

    private fun giveFocus(owner: Component) {
        if (!owner.hasFocus()) keyboard.dispatchEvent(FocusEvent(owner, FocusEvent.FOCUS_GAINED))
    }

    private fun key(code: Int, typed: Char = KeyEvent.CHAR_UNDEFINED, held: Int = 0) = edt {
        val owner = checkNotNull(focus) { diagnostics() }
        giveFocus(owner)
        val queue = Toolkit.getDefaultToolkit().systemEventQueue
        fun send(type: Int, key: Int) {
            queue.postEvent(KeyEvent(owner, type, System.currentTimeMillis(), held, key, typed))
        }
        send(KeyEvent.KEY_PRESSED, code)
        if (typed != KeyEvent.CHAR_UNDEFINED) send(KeyEvent.KEY_TYPED, KeyEvent.VK_UNDEFINED)
        send(KeyEvent.KEY_RELEASED, code)
        // A background window does not always receive the OS focus event after Tab.
        // Supply it using the popup's actual traversal order, with no target supplied by the test.
        if (code == KeyEvent.VK_TAB) SwingUtilities.invokeLater {
            if (focus !== owner) return@invokeLater
            val root = owner.focusCycleRootAncestor ?: return@invokeLater
            val policy = root.focusTraversalPolicy
            val next = policy.getComponentAfter(root, owner) ?: policy.getDefaultComponent(root) ?: return@invokeLater
            keyboard.dispatchEvent(FocusEvent(next, FocusEvent.FOCUS_GAINED, false, owner, FocusEvent.Cause.TRAVERSAL_FORWARD))
        }
    }

    private fun tab() = key(KeyEvent.VK_TAB, typed = '\t')
    private fun space() = key(KeyEvent.VK_SPACE, typed = ' ')
    private fun enter() = key(KeyEvent.VK_ENTER, typed = '\n')
    private fun escape() = key(KeyEvent.VK_ESCAPE)
    private fun type(text: String) {
        for (c in text) key(KeyEvent.getExtendedKeyCodeForChar(c.code), typed = c)
    }

    private fun open(id: String) = edt { Command.run(window.project, id) }

    private fun search(title: String) = await("search in $title", seen = ::diagnostics) {
        (focus as? ExtendableTextField)?.takeIf { it.accessibleContext.accessibleName == title }
    }

    private fun list(title: String) = await(title, seen = ::diagnostics) {
        showing<JList<*>>().find { it.accessibleContext.accessibleName == title && it.model.size > 0 }
    }

    private fun branchField() = await("the branch name", seen = ::diagnostics) {
        (focus as? JTextField)?.takeIf { it.accessibleContext.accessibleName.orEmpty().startsWith("New Worktree") }
    }

    private class Launch(val search: JTextField, val location: JComboBox<*>, val choices: JList<*>)

    // JB-18, JB-102, JB-128. From the Find Action command onward use only keys.
    private fun launch(): Launch {
        window.awaitService()
        open("newAgent")
        val search = search("New Agent")
        val choices = list("New Agent")
        val location = await("the project repository", seen = ::diagnostics) {
            showing<JComboBox<*>>().find { (it.selectedItem as? LaunchPlace)?.label?.icon == "repo" }
        }
        tab()
        awaitTrue("Tab reaches Location", seen = ::diagnostics) { focus === location }
        return Launch(search, location, choices)
    }

    private fun Launch.branch(): JTextField {
        space()
        awaitTrue("Location opens", seen = ::diagnostics) { location.isPopupVisible }
        key(KeyEvent.VK_RIGHT)
        return branchField()
    }

    fun back() = with(launch()) {
        tab()
        awaitTrue("Tab reaches Name", seen = ::diagnostics) { (focus as? JTextField)?.accessibleContext?.accessibleName == "Name" }
        tab()
        awaitTrue("Tab returns to search", seen = ::diagnostics) { focus === search }
        tab()
        awaitTrue("Location is reachable again", seen = ::diagnostics) { focus === location }
        val field = branch()
        type("discard")
        awaitTrue("the draft branch name") { field.text == "discard" }
        escape()
        awaitTrue("Escape leaves the original Location", seen = ::diagnostics) {
            !field.isShowing && search.isShowing && focus === location && (location.selectedItem as? LaunchPlace)?.branch == ""
        }
        space()
        awaitTrue("Location reopens") { location.isPopupVisible }
        escape()
        awaitTrue("Escape closes only the dropdown", seen = ::diagnostics) {
            search.isShowing && !location.isPopupVisible && focus === location
        }
        escape()
        awaitTrue("Escape dismisses New Agent", seen = ::diagnostics) { !search.isShowing }
        assertEquals("no launch on cancellation", emptySet<String>(), Service.running().keys)
        check(!Files.exists(folder.resolve(".git/worktrees")))
    }

    /** While the Location list is open, [change] adds a folder. The list takes it after the person has closed it. */
    fun openLocations(change: () -> Folder) = with(launch()) {
        fun folders() = edt { (0 until location.itemCount).mapNotNull { (location.getItemAt(it) as? LaunchPlace)?.folder } }
        space()
        awaitTrue("Location opens", seen = ::diagnostics) { location.isPopupVisible }
        val before = folders()
        val added = change()
        check(edt { location.isPopupVisible }) { "the open list closed" }
        assertEquals("the open list", before, folders())
        escape()
        awaitTrue("the closed Location offers the new folder", seen = { folders() }) { added in folders() }
        escape()
        awaitTrue("Escape dismisses New Agent", seen = ::diagnostics) { !search.isShowing }
    }

    fun worktree() = with(launch()) {
        val field = branch()
        type("review")
        awaitTrue("the name reaches the input") { field.text == "review" }
        enter()
        awaitTrue("the proposed branch and the CLI are ready", seen = ::diagnostics) {
            (location.selectedItem as? LaunchPlace)?.branch == "review" &&
                (choices.selectedValue as? Choice)?.id == "claude" && focus === search
        }
        check(!Files.exists(folder.resolve(".git/worktrees")))
        enter()
        val agent = await("the agent in its worktree", seen = ::diagnostics) { window.roster.all.singleOrNull() }
        window.awaitTab(agent.display)
        val checkout = Path.of(agent.folder.path)
        check(checkout != folder && Files.isRegularFile(checkout.resolve(".git"))) { checkout }
        check(Files.readString(checkout.resolve("Notes.txt")) == Files.readString(folder.resolve("Notes.txt")))
        val metadata = checkout.resolve(Files.readString(checkout.resolve(".git")).removePrefix("gitdir: ").trim()).normalize()
        check(metadata.startsWith(folder.resolve(".git/worktrees"))) { metadata }
        assertEquals("checked out branch", "ref: refs/heads/review", Files.readString(metadata.resolve("HEAD")).trim())
    }

    private fun click(target: JComponent, x: Int, y: Int) {
        val queue = Toolkit.getDefaultToolkit().systemEventQueue
        for (id in listOf(MouseEvent.MOUSE_PRESSED, MouseEvent.MOUSE_RELEASED, MouseEvent.MOUSE_CLICKED)) {
            val down = if (id == MouseEvent.MOUSE_PRESSED) InputEvent.BUTTON1_DOWN_MASK else 0
            queue.postEvent(MouseEvent(target, id, System.currentTimeMillis(), down, x, y, 1, false, MouseEvent.BUTTON1))
        }
    }

    // A new project brings up the IDE's own windows one after the other. Each takes the focus, which closes a popup.
    private fun settle() {
        awaitIdle()
        val tools = ToolWindowManager.getInstance(window.project)
        var before: Any? = null
        var since = 0L
        awaitTrue("the IDE's own windows are up", 60, ::diagnostics) {
            val now = focus to tools.toolWindowIds.filter { tools.getToolWindow(it)?.isVisible == true }
            if (now != before || DumbService.isDumb(window.project)) {
                before = now
                since = System.nanoTime()
            }
            System.nanoTime() - since > 3_000_000_000
        }
    }

    // JB-82. Reopen Filter to check the saved mode after each way of dismissing it.
    fun discardFilter() {
        window.awaitService()
        settle()
        val initial = await("the project window") { WindowManager.getInstance().getFrame(window.project)?.mostRecentFocusOwner }
        edt { giveFocus(initial) }
        fun filter(edit: Boolean): JList<*> {
            open("filter")
            val rows = list("Filter Agents")
            val all = edt { rows.model.getElementAt(0) as Choice }
            val auto = edt { rows.model.getElementAt(1) as Choice }
            assertEquals("first choice", FilterMode.ALL, all.id)
            assertEquals("second choice", FilterMode.AUTO, auto.id)
            assertEquals("saved mode is Auto", true, edt { auto.checked?.invoke() })
            if (edit) {
                edt { rows.getCellBounds(0, 0).let { click(rows, it.width / 2, it.centerY.toInt()) } }
                awaitTrue("only All is checked", seen = ::diagnostics) {
                    rows.isShowing && all.checked?.invoke() == true && auto.checked?.invoke() == false
                }
            }
            return rows
        }
        fun outside(rows: JList<*>) {
            edt { click(window.tool.contentManager.getContent(0)!!.component, 3, 3) }
            awaitTrue("an outside click closes Filter", seen = ::diagnostics) { !rows.isShowing }
        }
        val first = filter(true)
        open("newAgent")
        val other = search("New Agent")
        check(edt { !first.isShowing })
        outside(filter(true))
        check(edt { !other.isShowing })
        outside(filter(false))
    }

    private fun menu(item: String) = await("selected action $item", seen = ::diagnostics) {
        showing<JList<*>>().find { (it.selectedValue as? Row)?.title == item }
    }

    fun details() {
        window.awaitService()
        if (edt { window.roster.all.isEmpty() }) {
            window.start("Echo")
            window.awaitTab("Echo")
        }
        edt {
            window.tool.activate(null)
            val panel = window.tool.contentManager.getContent(0)!!.component
            (panel.getClientProperty(Commands::class.java) as Commands).closePicker()
        }
        val rows = list("Agents")
        edt { giveFocus(rows) }
        awaitTrue("the panel owns focus", seen = ::diagnostics) { focus === rows }
        if (edt { rows.selectedIndex > 0 }) key(KeyEvent.VK_UP)
        awaitTrue("the first heading", seen = ::diagnostics) { rows.selectedIndex == 0 }
        key(KeyEvent.VK_DOWN)
        val row = await("an agent row", seen = ::diagnostics) { rows.selectedValue as? AgentRow }
        key(KeyEvent.VK_CONTEXT_MENU)
        menu("Show Agent Details")
        enter()
        val card = await("the selected agent's details", seen = ::diagnostics) {
            showing<DetailFacts>().find { details ->
                UIUtil.findComponentsOfType(details, JTextComponent::class.java).any { it.text == row.address }
            }
        }
        escape()
        awaitTrue("the same list row has focus after Details", seen = ::diagnostics) {
            !card.isShowing && focus === rows && (rows.selectedValue as? AgentRow)?.run == row.run
        }
    }

    fun settings() {
        window.awaitService()
        val project = window.project
        write { AdvancedSettings.setBoolean("ide.ui.non.modal.settings.window", false) }
        fun openPage(): JButton {
            edt { SwingUtilities.invokeLater { ShowSettingsUtil.getInstance().showSettingsDialog(project, FacadeSettings::class.java) } }
            return await("the settings page", seen = ::diagnostics) {
                showing<JButton>().find { it.text == "Edit facade.json" }
            }
        }
        fun homeField(link: JButton) = edt {
            val root = SwingUtilities.getRootPane(link)
            UIUtil.findComponentsOfType(root, TextFieldWithBrowseButton::class.java)
                .single { it.isShowing }.textField
        }
        fun cancel(link: JButton) {
            edt {
                val button = UIUtil.findComponentsOfType(link.rootPane, JButton::class.java).single { it.isShowing && it.text == "Cancel" }
                SwingUtilities.invokeLater { button.doClick(0) }
            }
            awaitTrue("Settings close") { !link.isShowing }
        }

        val link = openPage()
        val field = homeField(link)
        val old = edt { field.text }
        val other = run.resolve("unapplied").toString()
        edt { field.text = other }
        awaitTrue("the new path is in the field") { field.text == other }
        edt { SwingUtilities.invokeLater { link.doClick(0) } }
        val cancelButton = await("the confirmation to open facade.json", seen = ::diagnostics) {
            java.awt.Window.getWindows().filterIsInstance<JDialog>().filter { it.isShowing }.firstNotNullOfOrNull { dialog ->
                if (UIUtil.findComponentsOfType(dialog.rootPane, JTextComponent::class.java).none { "Apply changes and open" in it.text })
                    null else UIUtil.findComponentsOfType(dialog.rootPane, JButton::class.java).find { it.text == "Cancel" }
            }
        }
        edt { cancelButton.doClick(0) }
        awaitTrue("the edit remains unsaved in Settings") { !cancelButton.isShowing && field.isShowing && field.text == other }
        check(edt { window.editors.openFiles.none { it.name == "facade.json" } })
        cancel(link)
        val next = openPage()
        val restored = homeField(next)
        assertEquals("saved Facade home", old, edt { restored.text })
        check(!Files.exists(Path.of(other)))
        cancel(next)
    }

    fun removal() {
        window.awaitService()
        fun peer() = window.catalog.machineRows(window.words).singleOrNull { !it.local && it.saved }
        val saved = await("the saved connection", seen = { window.text("Add Machine") }) { peer() }
        open("manageMachines")
        val rows = list("Manage Machines")
        awaitTrue("the machine list takes focus", seen = ::diagnostics) { focus === rows }
        key(KeyEvent.VK_DOWN)
        awaitTrue("the saved row", seen = ::diagnostics) { (rows.selectedValue as? Choice)?.id == saved.id }
        key(KeyEvent.VK_F10, held = InputEvent.SHIFT_DOWN_MASK)
        menu("Rename…")
        key(KeyEvent.VK_DOWN)
        menu("Remove…")
        enter()
        val dialog = await("the removal question", seen = ::diagnostics) {
            java.awt.Window.getWindows().filterIsInstance<JDialog>().find { d ->
                d.isShowing && UIUtil.findComponentsOfType(d.rootPane, JButton::class.java).any { it.text == "Remove Both Connections" }
            }
        }
        assertEquals("default action", "Cancel", edt { dialog.rootPane.defaultButton?.text })
        awaitTrue("focus inside the removal dialog") { focus?.let { SwingUtilities.getWindowAncestor(it) === dialog } == true }
        enter()
        awaitTrue("Enter exits the question", seen = ::diagnostics) { !dialog.isShowing && rows.isShowing }
        assertEquals("the connection after Enter", saved.id, edt { peer()?.id })
        awaitTrue("focus returns to the list") { focus === rows }
        escape()
        awaitTrue("the machines picker closes") { !rows.isShowing }
        // Check the service independently of the picker's last snapshot.
        Service.use { link, local ->
            val own = link.now("machine.list").rows("machines").map(Decode::machine).single { it.id == local }
            check(own.connections.any { it.initiator == local && it.machine == saved.id }) { own }
        }
    }
}
