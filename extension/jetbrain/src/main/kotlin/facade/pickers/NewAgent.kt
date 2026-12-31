package facade.pickers

import com.intellij.openapi.fileChooser.FileChooser
import com.intellij.openapi.fileChooser.FileChooserDescriptorFactory
import com.intellij.openapi.project.Project
import com.intellij.openapi.ui.ComboBox
import com.intellij.openapi.vfs.LocalFileSystem
import com.intellij.ui.ListFocusTraversalPolicy
import com.intellij.ui.components.JBLabel
import com.intellij.ui.components.JBScrollPane
import com.intellij.util.ui.JBUI
import facade.drawing.PathHover
import facade.drawing.RowAction
import facade.drawing.itemAt
import facade.drawing.pickerRowHeight
import facade.drawing.px
import facade.framework.Folder
import facade.launch.Catalog
import facade.launch.LaunchDraft
import facade.launch.LaunchPlace
import facade.launch.Launcher
import facade.launch.LocationLabel
import facade.launch.launchPlaces
import facade.launch.machineRows
import facade.panel.model.PanelModel
import facade.shared.Words
import java.awt.BorderLayout
import java.awt.GridLayout
import javax.swing.DefaultComboBoxModel
import javax.swing.Icon
import javax.swing.JComponent
import javax.swing.JList
import javax.swing.JPanel
import javax.swing.JPopupMenu
import javax.swing.ListCellRenderer
import javax.swing.SwingUtilities
import javax.swing.border.Border
import javax.swing.event.PopupMenuEvent
import javax.swing.event.PopupMenuListener

// JB-18. The IDE can remove the border after measuring a rounded combo popup.
// Restore it before the next measurement, keeping each menu's own theme border.
private val locationBorder = Any()

internal fun JPopupMenu.prepareLocationSize() {
    val current = border
    if (current != null) putClientProperty(locationBorder, current)
    else (getClientProperty(locationBorder) as? Border)?.let { border = it }
}

// JB-18. One action in the same icon and text columns as the folders above it.
internal fun newLocationOption(words: Words) =
    LaunchPlace(null, LocationLabel(words.t("New Location...").replace("...", "…"), "", "add"))

// JB-15, JB-18. The CLIs above, the Location and the Name below. The launcher decides what can start.
internal class NewAgent(
    private val picker: Picker,
    private val launcher: Launcher,
    private val draft: LaunchDraft,
    private val catalog: Catalog,
    private val model: PanelModel,
    private val order: List<Folder>,
    private val project: Project,
    private val words: Words,
    private val icon: (cli: String) -> Icon,
    private val settings: () -> Unit
) {
    val view = AgentPicker(words, words.t("New Agent"), PickerKind.LAUNCH).apply {
        placeholder(words.t("Search CLIs"))
        loading()
    }
    private val nameField = inputField(words.t("Random name"))
    private val selectedCell = LocationCell()
    private val option = LocationOption()
    private var running = model.runningFolders()
    private val location = object : ComboBox<LaunchPlace>() {
        override fun getMinimumPopupWidth() = width
    }
    private val footer = JPanel(BorderLayout(px(16), 0))
    private var updating = false

    init {
        val labels = JPanel(GridLayout(2, 1, 0, px(5))).apply { isOpaque = false }
        val fields = JPanel(GridLayout(2, 1, 0, px(5))).apply { background = view.body.background }
        fun field(key: String, component: JComponent) {
            labels.add(JBLabel(words.t(key)).apply { labelFor = component })
            fields.add(component)
        }
        field("Location", location)
        field("Name", nameField)
        footer.apply {
            isOpaque = false
            border = JBUI.Borders.compound(
                JBUI.Borders.customLine(JBUI.CurrentTheme.Popup.separatorColor(), 1, 0, 0, 0),
                JBUI.Borders.empty(5, 16, 5, 5))
            add(labels, BorderLayout.WEST)
            add(fields, BorderLayout.CENTER)
        }

        view.body.add(footer, BorderLayout.SOUTH)
        // JB-128. The popup's default Tab cycle contains only the search field.
        view.body.isFocusCycleRoot = true
        view.body.focusTraversalPolicy = ListFocusTraversalPolicy(listOf(view.focus, location, nameField))

        // JB-18, JB-19. Use the repository path on hover and the action name for assistive technology.
        val press = LocationPress()
        val standard = location.renderer
        val create = words.t("New Worktree...").replace("...", "…")
        location.setSwingPopup(true)
        location.renderer = ListCellRenderer { list, place, index, selected, focused ->
            if (place == null || index < 0) {
                val native = standard.getListCellRendererComponent(list, place, index, selected, focused)
                if (place == null) return@ListCellRenderer native
                selectedCell.border = (native as? JComponent)?.border
                selectedCell.background = native.background
                selectedCell.isOpaque = native.isOpaque
                selectedCell.bind(place.label, native.font, native.foreground, selected)
                return@ListCellRenderer selectedCell
            }
            val previous = if (index > 0) location.getItemAt(index - 1).folder else null
            val folder = place.folder
            val group = if (folder != null && previous?.machine != folder.machine)
                catalog.machineCaption(folder.machine, words) else ""
            val divider = previous != null && (folder == null || catalog.repository(previous) != catalog.repository(folder))
            option.font = list.font
            option.bind(place, group, divider, selected, create, press.hovered == place, press.overButton)
            option
        }
        val fieldHint = PathHover(location) {
            if (location.isPopupVisible) null else (location.selectedItem as? LaunchPlace)?.hint(selectedCell.truncated)
        }
        var hintList: JList<*>? = null
        var optionHint: PathHover? = null
        location.addKeyListener(object : java.awt.event.KeyAdapter() {
            override fun keyPressed(e: java.awt.event.KeyEvent) { hintList?.let(press::leave) }
        })
        location.addPopupMenuListener(object : PopupMenuListener {
            override fun popupMenuWillBecomeVisible(e: PopupMenuEvent) {
                fieldHint.hide()
                // JB-18. Refresh on each opening. Late catalog facts still use these same runs.
                val latest = model.runningFolders()
                if (latest != running) {
                    running = latest
                    showLocations()
                }
                val popup = location.popup ?: return
                if (popup is JPopupMenu) popup.prepareLocationSize()
                val list = popup.list
                if (hintList !== list) {
                    hintList?.removeMouseListener(press)
                    hintList?.removeMouseMotionListener(press)
                    hintList = list
                    list.keepLocationSelection()
                    list.addMouseListener(press)
                    list.addMouseMotionListener(press)
                    optionHint = PathHover(list) { point ->
                        val row = list.itemAt(point, pickerRowHeight())
                        if (row < 0) return@PathHover null
                        val item = list.model.getElementAt(row) as? LaunchPlace ?: return@PathHover null
                        option.hint(item, list.getFontMetrics(list.font), point.x, list.width)
                    }
                }
                // JB-18. The first machine caption already occupies a full row.
                (SwingUtilities.getAncestorOfClass(JBScrollPane::class.java, list) as? JBScrollPane)
                    ?.pickerSurface(action = RowAction.WORKTREE)
            }
            override fun popupMenuWillBecomeInvisible(e: PopupMenuEvent) {
                press.clear()
                hintList?.let(press::leave)
                optionHint?.hide()
                SwingUtilities.invokeLater { if (view.open) locationsChanged() }
            }
            override fun popupMenuCanceled(e: PopupMenuEvent) { press.clear(); hintList?.let(press::leave); optionHint?.hide() }
        })
        showLocations()
        // JB-128. ComboBox normally passes a second Escape to a DialogWrapper.
        // Here the parent is a JBPopup, which needs the cancellation itself.
        location.bindKey("ESCAPE") {
            if (location.isPopupVisible) location.hidePopup() else view.popup?.cancel()
        }
        location.bindKey("RIGHT") {
            val list = location.popup?.list ?: return@bindKey
            if (!location.isPopupVisible) return@bindKey
            val choice = list.selectedValue as? LaunchPlace ?: return@bindKey
            if (choice.label.icon != "repo") return@bindKey
            location.hidePopup()
            SwingUtilities.invokeLater { if (view.open) branch(requireNotNull(choice.folder)) }
        }
        location.addActionListener {
            if (updating) return@addActionListener
            val choice = location.selectedItem as? LaunchPlace ?: return@addActionListener
            val folder = choice.folder
            val hit = press.take(choice)
            if (hit == LocationHit.CAPTION || folder == null || (hit == LocationHit.ADD && choice.label.icon == "repo")) {
                // Neither a caption nor an auxiliary command selects a new launch destination.
                showLocations()
                if (hit != LocationHit.CAPTION) SwingUtilities.invokeLater {
                    if (view.open) {
                        if (folder == null) addLocation() else branch(folder)
                    }
                }
            } else if (folder != draft.folder || choice.branch != draft.branch) {
                draft.select(folder, choice.branch)
                showLocations()
                load()
                view.focus.requestFocusInWindow()
            }
        }
        nameField.bindKey("ENTER") { view.focus.requestFocusInWindow() }
    }

    private fun machineName(id: String) = catalog.machineName(id, words)

    /** JB-18. A new list would close the one that is open. It follows once the person is done with that one. */
    fun locationsChanged() { if (!location.isPopupVisible) showLocations() }

    private fun showLocations() {
        option.counts = model.launchCounts(running)
        val places = catalog.launchPlaces(draft, model.usedFolders(running), order, ::machineName) +
            newLocationOption(words)
        val current = places.first { it.folder == catalog.resolve(draft.folder) && it.branch == draft.branch }
        if (location.selectedItem == current && location.itemCount == places.size &&
            places.indices.all { location.getItemAt(it) == places[it] }) return
        updating = true
        try {
            location.model = DefaultComboBoxModel(places.toTypedArray()).apply { selectedItem = current }
        } finally {
            updating = false
        }
    }

    private fun selectLocation(folder: Folder, branch: String = "") {
        draft.select(folder, branch)
        showLocations()
        load()
        view.focus.requestFocusInWindow()
    }

    fun load() {
        view.loading()
        launcher.clis(draft) { list ->
            // JB-27. The first reply may arrive before the popup is visible.
            if (!picker.current) return@clis
            view.results(list.clis.map { cli ->
                Choice(cli.id, cli.name, icon = icon(cli.id), search = cli.id) {
                    launcher.start(draft, list, cli, nameField.text)
                }
            }, problem = list.problem.ifEmpty { null },
                action = if (list.offerSettings) Choice("settings", words.command("openSettingsFile"), choose = settings) else null)
        }
    }

    // JB-18, JB-28. Only the child changes when the user switches machines.
    private fun addLocation() {
        val rows = catalog.machineRows(words)
        if (rows.size <= 1) {
            val folder = browse(location)
            if (folder == null) location.requestFocusInWindow() else selectFolder(folder)
            return
        }
        val choices = LocationPicker(words.t("New Location"), rows, draft.folder.machine, words, ::browse, ::remote)
        picker.location(choices, back = {
            location.requestFocusInWindow()
            location.showPopup()
            location.popup?.list?.apply {
                selectedIndex = model.size - 1
                ensureIndexIsVisible(selectedIndex)
            }
        }, submit = ::selectFolder)
    }

    private fun selectFolder(folder: Folder) {
        selectLocation(folder)
        if (folder.machine == catalog.local) {
            launcher.inspect(folder, failed = {}) { if (view.open) locationsChanged() }
        }
    }

    private fun browse(owner: JComponent): Folder? {
        val initial = draft.folder.takeIf { it.machine == catalog.local }?.path ?: project.basePath
        val start = initial?.let { LocalFileSystem.getInstance().findFileByPath(it) }
        val descriptor = FileChooserDescriptorFactory.createSingleFolderDescriptor().withTitle(words.t("Select Folder"))
        view.choosingFolder = true
        val file = try {
            FileChooser.chooseFile(descriptor, owner, project, start)
        } finally {
            view.choosingFolder = false
        }
        if (file == null || project.isDisposed || !view.open) return null
        return Folder(catalog.local, file.path)
    }

    // JB-29. Closing the path field also invalidates any outstanding inspection.
    private fun remote(machine: String) = PickerForm.remote(words, machineName(machine)) { path, finish ->
        launcher.inspect(Folder(machine, path), failed = finish) { finish(null) }
    }

    private fun branch(folder: Folder) {
        val form = PickerForm.branch(words, folder.name)
        picker.edit(form, cancel = { location.requestFocusInWindow() }) { selectLocation(folder, it) }
    }
}
