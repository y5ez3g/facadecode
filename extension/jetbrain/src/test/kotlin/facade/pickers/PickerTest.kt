package facade.pickers

import com.intellij.icons.AllIcons
import com.intellij.openapi.util.SystemInfo
import com.intellij.ui.components.JBScrollBar
import com.intellij.ui.components.JBScrollPane
import com.intellij.ui.components.TextComponentEmptyText
import com.intellij.openapi.ui.popup.JBPopup
import facade.drawing.PathHint
import facade.drawing.PathHover
import facade.drawing.RowAction
import facade.drawing.clipped
import facade.drawing.hintOrigin
import facade.drawing.installListScrollBar
import facade.drawing.itemAt
import facade.drawing.pathHint
import facade.drawing.pathText
import facade.drawing.pickerRowHeight
import facade.drawing.px
import facade.framework.Folder
import facade.framework.LocationKind.MAIN
import facade.framework.LocationKind.WORKTREE
import facade.framework.MachineRecord
import facade.framework.MachineState
import facade.framework.AgentRef
import facade.framework.ResumeCandidate
import facade.framework.ResumeTarget
import facade.launch.Catalog
import facade.launch.LaunchPlace
import facade.launch.LocationLabel
import facade.launch.MachineRow
import facade.launch.isAbsolutePath
import facade.launch.place
import facade.panel.model.filterRows
import facade.panel.model.resumeRows
import facade.shared.Words
import org.junit.Assert.*
import org.junit.Test
import java.awt.ActiveEvent
import java.awt.Adjustable
import java.awt.BorderLayout
import java.awt.Container
import java.awt.Dimension
import java.awt.Font
import java.awt.Graphics
import java.awt.Point
import java.awt.Rectangle
import java.awt.Toolkit
import java.awt.event.ActionEvent
import java.awt.event.HierarchyEvent
import java.awt.event.KeyEvent
import java.awt.event.MouseEvent
import java.awt.event.MouseWheelEvent
import java.awt.image.BufferedImage
import java.lang.reflect.Proxy
import java.util.Locale
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import javax.accessibility.Accessible
import javax.accessibility.AccessibleContext
import javax.accessibility.AccessibleRole
import javax.accessibility.AccessibleState
import javax.swing.BorderFactory
import javax.swing.JButton
import javax.swing.JCheckBox
import javax.swing.JComponent
import javax.swing.JLabel
import javax.swing.JList
import javax.swing.JPanel
import javax.swing.JPopupMenu
import javax.swing.JScrollBar
import javax.swing.JScrollPane
import javax.swing.JTextArea
import javax.swing.KeyStroke
import javax.swing.SwingUtilities
import javax.swing.UIManager
import javax.swing.plaf.basic.BasicScrollBarUI

class PickerTest {
    private val english = Words(Locale.ENGLISH)
    @Test fun `JB-15 CLI search matches display or key and leaves activation to the picker`() {
        var launched = false
        val choice = Choice("agy", "Antigravity", search = "agy") { launched = true }
        assertTrue(choice.matches("GRAv"))
        assertTrue(choice.matches(" agy "))
        assertTrue(choice.matches(""))
        assertFalse(choice.matches("claude"))
        assertFalse(launched)
    }

    @Test fun `JB-20 Resume uses one literal path with its checkout icon, even without clipping`() {
        val g = BufferedImage(1, 1, BufferedImage.TYPE_INT_RGB).createGraphics()
        val metrics = try { g.getFontMetrics(Font(Font.SANS_SERIF, Font.PLAIN, 13)) } finally { g.dispose() }
        fun hint(path: String, icon: String) = Choice(1, "Review", "task",
            folder = Folder("host", path), pathIcon = icon) {}.pathHint(metrics, 1200)
        assertEquals(PathHint("folder", "/local/site"), hint("/local/site", "folder"))
        val raw = "/trees/<site> · A & B"
        assertEquals(PathHint("worktree", raw), hint(raw, "worktree"))
        assertNull(hint("", "repo"))
        assertNull(Choice(2, "Auto") {}.pathHint(metrics, 10))
    }

    @Test fun `JB-20 Filter reveals the main checkout only when the name or parent no longer fits`() {
        val g = BufferedImage(1, 1, BufferedImage.TYPE_INT_RGB).createGraphics()
        val metrics = try { g.getFontMetrics(Font(Font.SANS_SERIF, Font.PLAIN, 13)) } finally { g.dispose() }
        val repo = Folder("pc", "/projects/work/website")
        val tree = Folder("pc", "/branches/release")
        val catalog = Catalog(null).apply {
            connected("here")
            machines(listOf(MachineRecord("pc", "Office", MachineState.ONLINE)))
            remember(listOf(place(MAIN, repo), place(WORKTREE, tree)))
        }
        assertEquals("worktree", catalog.place(tree).icon)
        val row = filterRows(catalog, listOf(tree), Words(Locale.ENGLISH)).single()
        val choice = Choice(row.repository, row.label.name, row.label.context, location = row.label,
            folder = row.repository.main, search = row.search) { error("Hovering chose a row") }
        assertTrue(choice.matches("release"))
        val full = metrics.stringWidth("website") + pickerGap + metrics.stringWidth("/projects/work")
        assertNull(choice.pathHint(metrics, full))
        for (width in listOf(full - 1, 90, 10)) {
            assertEquals(PathHint("repo", repo.path), choice.pathHint(metrics, width))
        }
    }

    @Test fun `JB-16 JB-18 the first location caption supplies its own top space`() = ui {
        val list = JBScrollPane().apply { pickerSurface() }
        val option = LocationOption()
        val folder = LaunchPlace(Folder("mac", "/code"), LocationLabel("code", "/", "folder"))
        option.bind(folder, "Mac", divider = false, active = true, action = "New Worktree…")
        option.setSize(px(400), option.preferredSize.height)
        option.doLayout()
        val choice = option.components.filterIsInstance<LocationCell>().single()
        assertEquals(pickerRowHeight(), list.insets.top + choice.y)
        assertEquals(px(8), list.insets.bottom)
    }

    @Test fun `JB-18 JB-19 New Location keeps the native Add icon and the same text origin on selection`() = ui {
        val option = newLocationOption(Words(Locale.ENGLISH))
        assertNull(option.folder)
        assertNull(option.hint(true))
        val row = LocationOption()
        val cell = row.components.filterIsInstance<LocationCell>().single()
        for (active in listOf(false, true, false)) {
            row.bind(option, "", divider = true, active = active, action = "New Worktree…")
            row.setSize(px(400), row.preferredSize.height)
            row.doLayout()
            cell.doLayout()
            val label = cell.components.filterIsInstance<JLabel>().single { it.text == "New Location…" }
            assertSame(AllIcons.General.Add, label.icon)
            assertEquals(px(36), cell.x + label.x + label.icon.iconWidth + label.iconTextGap)
            assertFalse(row.components.filterIsInstance<JLabel>().any { it.isVisible && it.icon != null })
        }
    }

    @Test fun `JB-13 JB-18 Add stays fixed over any count and never refits the text`() = ui {
        val repo = LaunchPlace(Folder("pc", "/src/app"), LocationLabel("app", "/src/" + "path".repeat(20), "repo"))
        val tree = LaunchPlace(Folder("pc", "/trees/topic"), LocationLabel("topic", "app", "worktree"))
        val row = LocationOption()
        val cell = row.components.filterIsInstance<LocationCell>().single()
        val badge = row.components.filterIsInstance<CountBadge>().single()
        fun show(item: LaunchPlace, hover: Boolean = false, hot: Boolean = false): IntArray {
            row.bind(item, "PC", false, true, "New Worktree…", hover, hot)
            row.setSize(px(320), row.preferredSize.height)
            row.doLayout()
            cell.doLayout()
            val image = BufferedImage(row.width, row.height, BufferedImage.TYPE_INT_RGB)
            val g = image.createGraphics()
            try { row.paint(g) } finally { g.dispose() }
            return image.getRGB(0, 0, row.width, row.height, null, 0, row.width)
        }
        var reference: List<Int>? = null
        for (n in listOf(0, 1, 12, 12345)) {
            row.counts = mapOf(requireNotNull(repo.folder) to n, requireNotNull(tree.folder) to 1)
            val rest = show(repo)
            val name = row.accessibleContext.accessibleName
            val text = cell.bounds
            val labels = cell.components.filterIsInstance<JLabel>().map { it.text to it.bounds }
            assertEquals(n > 0, badge.isVisible)
            if (n == 0) {
                assertEquals(row.width - px(24), cell.width)
            } else {
                assertEquals(n.toString(), badge.text)
                assertTrue(name.endsWith("$n New Worktree…"))
                assertEquals(row.width - px(12), badge.x + badge.width)
                assertTrue(cell.x + cell.width < badge.x)
            }
            val hover = show(repo, true)
            assertFalse(badge.isVisible)
            assertEquals(name, row.accessibleContext.accessibleName)
            assertEquals(text, cell.bounds)
            assertEquals(labels, cell.components.filterIsInstance<JLabel>().map { it.text to it.bounds })
            val button = show(repo, true, true)
            val delta = hover.indices.filter { hover[it] != button[it] }
            val left = row.width - px(30)
            val top = pickerRowHeight() + (pickerRowHeight() - px(20)) / 2
            assertTrue(delta.size > px(10) * px(10))
            assertTrue(delta.all { it % row.width in left until left + px(20) &&
                it / row.width in top until top + px(20) })
            if (reference == null) reference = delta else assertEquals(reference, delta)
            assertEquals(text, cell.bounds)
            assertArrayEquals(hover, show(repo, true))
            assertArrayEquals(rest, show(repo))
        }
        assertArrayEquals(show(tree), show(tree, true, true))
        assertEquals("1", badge.text)
        for (item in listOf(tree.copy(branch = "next"), newLocationOption(Words(Locale.ENGLISH)))) {
            assertArrayEquals(show(item), show(item, true, true))
            assertFalse(badge.isVisible)
            assertEquals("", badge.text)
            assertEquals(row.width - px(24), cell.width)
        }
    }

    @Test fun `JB-18 JB-19 hover shows the repository path over Add and skips counts and gaps`() = ui {
        val folder = Folder("pc", "/code/app")
        val repo = LaunchPlace(folder, LocationLabel("app", "/code", "repo"))
        val row = LocationOption()
        val metrics = row.getFontMetrics(row.font)
        // The first faded pixel can obscure the end of an otherwise complete path.
        val iconAndGap = px(24) - LocationCell().textWidth(repo.label, px(24))
        val width = px(12) + px(52) + iconAndGap + LocationText(repo.label.name, repo.label.context).width(metrics)
        assertNull(row.hint(repo, metrics, px(14), width))
        assertEquals(PathHint("repo", folder.path), row.hint(repo, metrics, px(14), width - 1))
        assertEquals(PathHint("repo", folder.path), row.hint(repo, metrics, width - px(16), width))
        // A count wider than the fade can also clip a path that otherwise fits.
        val count = 123456
        assertTrue(CountBadge().columnWidth(count) + pickerGap > px(52) - px(12))
        row.counts = mapOf(folder to count)
        row.bind(repo, "", divider = false, active = true, action = "New Worktree…")
        row.setSize(width, row.preferredSize.height)
        row.doLayout()
        val badge = row.components.filterIsInstance<CountBadge>().single()
        fun tooltip(x: Int) = row.getToolTipText(MouseEvent(row, MouseEvent.MOUSE_MOVED, 0, 0, x, px(14), 0, false))
        assertNull(tooltip(badge.x + badge.width - 1))
        assertNull(tooltip(width - px(16)))
        row.bind(repo, "", false, true, "New Worktree…", hovered = true)
        assertNull(tooltip(width - px(16)))
        assertTrue("New Worktree…" in row.accessibleContext.accessibleName)
        assertNull(tooltip(width - px(39)))
        assertNull(tooltip(width - px(8)))
        val right = badge.x + badge.width
        row.bind(newLocationOption(Words(Locale.ENGLISH)), "", true, false, "New Worktree…")
        assertEquals(PathHint("repo", folder.path), row.hint(repo, metrics, px(14), width))
        assertFalse("New Worktree…" in row.accessibleContext.accessibleName)
        val action = RowAction.WORKTREE
        for (x in listOf(badge.x - px(3), badge.x, action.start(width) - 1, action.end(width), width - 1))
            assertNull(row.hint(repo, metrics, x, width))
        for (x in listOf(action.start(width), right - 1, action.end(width) - 1))
            assertEquals(PathHint("repo", folder.path), row.hint(repo, metrics, x, width))
        val plain = repo.copy(label = repo.label.copy(icon = "folder"))
        assertNull(row.hint(plain, metrics, right - 1, width))
    }

    @Test fun `JB-16 JB-18 a renderer update cannot redirect a badge, Add or caption click`() = ui {
        val repo = LaunchPlace(Folder("pc", "/src"), LocationLabel("src", "/", "repo"))
        val other = repo.copy(folder = Folder("other", "/src"))
        val list = JList(arrayOf(repo, other)).apply {
            fixedCellHeight = 2 * pickerRowHeight()
            fixedCellWidth = px(320)
            setSize(fixedCellWidth, fixedCellHeight * 2)
        }
        val press = LocationPress()
        fun hover() = press.mouseMoved(MouseEvent(list, MouseEvent.MOUSE_MOVED, 0, 0, px(60), px(32), 0, false))
        fun click(x: Int, y: Int = px(32)) {
            press.mousePressed(MouseEvent(list, MouseEvent.MOUSE_PRESSED, 0, 0, x, y, 1, false, MouseEvent.BUTTON1))
        }
        click(list.width - px(16))
        assertEquals(LocationHit.ROW, press.take(repo))
        hover()
        click(list.width - px(42))
        assertEquals(LocationHit.ROW, press.take(repo))
        click(list.width - px(16))
        LocationOption().bind(other, "Other", false, false, "New Worktree…")
        assertEquals(LocationHit.ADD, press.take(repo))
        assertEquals(LocationHit.ROW, press.take(repo))
        click(list.width - px(16), px(4))
        assertEquals(LocationHit.CAPTION, press.take(repo))
        click(list.width - px(16))
        assertEquals(LocationHit.ROW, press.take(other))
        click(list.width - px(16))
        press.clear()
        assertEquals(LocationHit.ROW, press.take(repo))
        // JB-13, JB-18. A wide count cannot turn the text beside Add into a target.
        for (x in listOf(35, 34, 22, 11, 10, 42)) {
            val point = list.width - px(x)
            press.mouseMoved(MouseEvent(list, MouseEvent.MOUSE_MOVED, 0, 0, point, px(32), 0, false))
            assertSame(repo, press.hovered)
            assertEquals(x in 11..34, press.overButton)
            click(point)
            assertEquals(if (x in 11..34) LocationHit.ADD else LocationHit.ROW, press.take(repo))
        }
        press.leave(list)
        click(list.width - px(16))
        assertEquals(LocationHit.ROW, press.take(repo))
    }

    @Test fun `JB-19 launch hints reveal only missing information and never guess a future checkout`() {
        val folder = Folder("pc", "/data/a & b/<test>")
        val place = LaunchPlace(folder, LocationLabel("<test>", "/data/a & b", "folder", "workstation"))
        assertNull(place.hint(false))
        assertEquals(PathHint("folder", folder.path), place.hint(true))
        val tree = LaunchPlace(Folder("local", "/trees/fix"), LocationLabel("fix", "app", "worktree"))
        assertEquals(PathHint("worktree", "/trees/fix"), tree.hint(false))
        val draft = tree.copy(branch = "feature/a&b")
        assertEquals(tree.hint(false), draft.hint(false))
    }

    @Test fun `JB-19 JB-20 paths fit on one line and retain the end on narrow displays`() {
        val g = BufferedImage(1, 1, BufferedImage.TYPE_INT_RGB).createGraphics()
        val metrics = try { g.getFontMetrics(Font(Font.SANS_SERIF, Font.PLAIN, 13)) } finally { g.dispose() }
        for (path in listOf("/data/" + "website/".repeat(25) + "广告与素材",
            "D:\\work\\project\\" + "abcdef".repeat(24))) {
            val clipped = pathText(path, metrics, 180)
            assertTrue(clipped.startsWith("…"))
            assertTrue(path.endsWith(clipped.drop(1)))
            assertTrue(metrics.stringWidth(clipped) <= 180)
            assertEquals(path, pathText(path, metrics, metrics.stringWidth(path)))
        }
    }

    @Test fun `JB-20 path hint fits the pointer screen and clears the hovered row and Apply`() = ui {
        val screen = Rectangle(-1200, 50, 1200, 800)
        val pointer = Point(-50, 300)
        val row = Rectangle(-570, 292, 544, 28)
        fun shown(at: Rectangle, mouse: Point, avoid: Rectangle? = null) =
            Rectangle(hintOrigin(screen, at, mouse, 420, 32, avoid), Dimension(420, 32))
        val below = shown(row, pointer)
        assertTrue(screen.contains(below))
        assertTrue(below.y >= row.y + row.height)
        val flip = shown(row, pointer, Rectangle(-110, 323, 72, 29))
        assertTrue(flip.y + flip.height <= row.y)
        val bottom = shown(Rectangle(-1200, 795, 544, 28), Point(-1199, 808))
        assertTrue(screen.contains(bottom))
        assertTrue(bottom.y + bottom.height <= 795)
    }

    @Test fun `JB-16 compact location preserves complete context when only the primary label needs clipping`() {
        val graphics = BufferedImage(1, 1, BufferedImage.TYPE_INT_RGB).createGraphics()
        val metrics = try { graphics.getFontMetrics(Font(Font.MONOSPACED, Font.PLAIN, 13)) }
            finally { graphics.dispose() }
        val value = LocationLabel("394-agent-list-style", "facadecode", "worktree", "aaron-pc")
        val tail = "facadecode · aaron-pc"
        val (name, context) = value.fit(metrics, metrics.stringWidth("394-agent…" + tail) + pickerGap)
        assertEquals("394-agent…", name)
        assertEquals(tail, context)
        assertEquals("aaron-pc", value.fit(metrics, pickerGap + metrics.stringWidth("394-agent…aaron-pc")).secondary)
        for (room in 0..460) {
            assertTrue(value.fit(metrics, room).width(metrics) <= room)
        }
    }

    @Test fun `JB-7 centered pickers share the same top edge and stay inside small windows`() {
        for (h in listOf(300, 450, 860, 1080)) {
            val frame = Dimension(px(1200), px(h))
            val anchor = pickerOrigin(frame, px(544))
            // A wide picker, a narrow one and the name of an agent.
            for (width in listOf(px(544), px(388), px(310))) {
                val origin = pickerOrigin(frame, width)
                assertEquals(frame.width / 2, origin.x + width / 2)
                assertEquals(anchor.y, origin.y)
            }
            assertTrue(anchor.y >= px(12))
        }
    }

    @Test fun `JB-90 JB-129 an empty history or a failure fits in every language before and after a search`() = ui {
        for (tag in listOf("de", "en", "es", "fr", "ja", "ko", "pl", "pt-BR", "ru", "tr", "zh-CN", "zh-TW")) {
            val words = Words(Locale.forLanguageTag(tag))
            val title = words.t("Resume Agent")
            val messages = listOf(
                words.t("No agents or saved sessions are available to resume. Use New Agent to start one.") to false,
                words.t("No agents or saved sessions to resume here.") to false,
                words.t("Facade Code could not load agents or saved sessions: {0}. Use Resume Agent to try again.",
                    "ssh: connect to host build.example.com port 22: Operation timed out") to true)
            for ((message, failed) in messages) for (width in listOf(1200, 420)) {
                val view = AgentPicker(words, title, PickerKind.RESUME)
                view.results(emptyList(), message, problem = message.takeIf { failed })
                val frame = Dimension(px(width), px(800))
                val viewport = view.layoutList(frame).viewport
                val initial = viewport.size
                fun verify() {
                    assertEquals(initial, view.layoutList(frame).viewport.size)
                    val size = view.list.emptyText.preferredSize
                    assertTrue("$tag $size in " + viewport.size, size.width <= viewport.width && size.height <= viewport.height)
                    assertEquals(message, view.list.accessibleContext.accessibleDescription)
                }
                verify()
                if (failed) {
                    val settings = Choice("settings", words.command("openSettingsFile")) {}
                    val launch = AgentPicker(words, title, PickerKind.LAUNCH).apply { results(emptyList(), action = settings, problem = message) }
                    val room = launch.layoutList(frame).viewport.size
                    val needed = launch.list.emptyText.preferredSize
                    assertTrue("$tag $needed in $room", needed.width <= room.width && needed.height <= room.height)
                    assertTrue(tag, launch.list.emptyText.toString().endsWith(settings.title))
                }
                view.focus.text = "Mars"
                if (failed) verify() else assertEquals(words.t("No matches"), view.list.emptyText.text)
                assertEquals(initial, view.layoutList(frame).viewport.size)
                view.focus.text = ""
                verify()
            }
        }
    }

    @Test fun `JB-129 search distinguishes no matches from an empty history and a failure`() = ui {
        val picker = AgentPicker(english, "Resume", PickerKind.RESUME)
        picker.loading()
        picker.focus.text = "Mars"
        assertEquals("", picker.list.emptyText.text)
        picker.results(listOf(Choice(1, "Orion") {}))
        assertEquals("No matches", picker.list.emptyText.text)
        picker.results(emptyList(), "No saved sessions")
        assertEquals("No matches", picker.list.emptyText.text)
        picker.focus.text = ""
        assertEquals("No saved sessions", picker.list.emptyText.text)
        picker.focus.text = "Mars"
        picker.results(emptyList(), problem = "Connection closed")
        assertEquals("Connection closed", picker.list.emptyText.text)
    }

    private fun layoutForm(panel: Container) {
        panel.doLayout()
        panel.components.filterIsInstance<Container>().forEach(::layoutForm)
    }

    @Test fun `JB-67 JB-130 the focused field shows its placeholder only while empty`() = ui {
        for (form in listOf(PickerForm.renameAgent(english, "Orion"), PickerForm.addMachine(english),
            PickerForm.branch(english, "site"), PickerForm.remote(english, "Lab") { _, _ -> })) {
            // JBTextField otherwise hides a placeholder on focus, even when its text is set.
            val field = form.field
            @Suppress("UNCHECKED_CAST")
            val visible = field.getClientProperty(TextComponentEmptyText.STATUS_VISIBLE_FUNCTION)
                as? java.util.function.Predicate<javax.swing.text.JTextComponent>
            assertNotNull(form.title, visible)
            field.text = "Filled"
            assertFalse(visible!!.test(field))
            field.text = ""
            assertTrue(visible.test(field))
        }
    }

    @Test fun `JB-130 all five forms name their actions and fit both buttons in every language`() = ui {
        for (tag in listOf("en", "de", "es", "fr", "ja", "ko", "pl", "pt-BR", "ru", "tr", "zh-CN", "zh-TW")) {
            val words = Words(Locale.forLanguageTag(tag))
            val machine = PickerForm.renameMachine(words, "aaron-pc")
            val add = PickerForm.addMachine(words)
            val folder = PickerForm.remote(words, "Lab") { _, _ -> fail("Inspected an invalid path") }
            val branch = PickerForm.branch(words, "site")
            val forms = listOf(PickerForm.renameAgent(words, "Orion"), machine, add, folder, branch)
            assertEquals(listOf("Rename", "Rename", "Continue in Terminal", "Use Folder", "Use Branch").map { words.t(it) },
                forms.map { it.ok.text })
            assertTrue("a1@aaron-pc" in machine.hint)
            assertEquals(words.t("Enter a new machine name"), machine.field.emptyText.text)
            assertEquals("", add.hint)
            assertTrue("user@host" in add.field.emptyText.text)
            assertTrue("/home/you/project" in folder.field.emptyText.text)
            assertEquals(words.t("Branch name"), branch.field.emptyText.text)
            for (form in forms) {
                // Allow room for a longer IDE translation of Cancel even with the English test platform.
                form.cancel.text = "Abbrechen"
                form.fit(px(400), px(36))
                form.body.size = form.body.preferredSize
                layoutForm(form.body)
                assertTrue(tag + " " + form.ok.text, form.ok.parent.preferredSize.width <= px(390))
                val field = form.field
                val room = field.width - field.insets.left - field.insets.right
                assertTrue(tag + " " + field.emptyText.text, field.getFontMetrics(field.font).stringWidth(field.emptyText.text) <= room)
                assertTrue(form.cancel.x + form.cancel.width < form.ok.x)
                assertEquals(form.ok.preferredSize.width, form.ok.width)
                assertEquals(form.cancel.preferredSize.width, form.cancel.width)
            }
            for (form in forms.drop(1)) {
                form.accept = { fail("Blank required field") }
                form.field.text = ""
                form.field.press("ENTER")
                assertTrue(form.field.accessibleContext.accessibleDescription.isNotEmpty())
                assertTrue(form.ok.isEnabled)
            }
            for (path in listOf("relative", "C:relative", "\\relative", "\\\\server")) {
                folder.field.text = path
                folder.field.press("ENTER")
                assertEquals(path, words.t("Enter an absolute folder path"), folder.field.accessibleContext.accessibleDescription)
            }
            for (path in listOf("/srv/app", "C:\\app", "\\\\server\\share\\app")) assertTrue(path, isAbsolutePath(path))
            var destination = ""
            add.accept = { destination = it }
            add.field.text = "user@host --bidirectional"
            add.field.press("ENTER")
            assertEquals("user@host --bidirectional", destination)
        }
    }

    @Test fun `JB-59 long feedback wraps and stays reachable without moving the controls`() = ui {
        for (tag in listOf("en", "de", "es", "fr", "ja", "ko", "pl", "pt-BR", "ru", "tr", "zh-CN", "zh-TW")) {
            val hint = Words(Locale.forLanguageTag(tag)).t("Agent addresses look like a1@{0}.", "aaron-pc")
            val error = "$hint " + "/long-directory".repeat(50)
            val form = PickerForm("Rename Machine", "Rename", hint, "Test") { _, finish -> finish(error) }
            form.fit(px(202), px(36))
            form.body.size = form.body.preferredSize
            layoutForm(form.body)
            val positions = listOf(form.ok, form.cancel, form.field).map { it.bounds }
            val pane = form.body.components.filterIsInstance<JScrollPane>().single()
            val feedback = pane.viewport.view as JTextArea
            assertEquals(hint, feedback.text)
            assertTrue(feedback.lineWrap && feedback.wrapStyleWord)
            assertTrue(tag, pane.viewport.height >= feedback.getFontMetrics(feedback.font).height)
            form.field.press("ENTER")
            layoutForm(form.body)
            assertEquals(error, form.field.accessibleContext.accessibleDescription)
            assertEquals(error, feedback.text)
            assertFalse(pane.horizontalScrollBar.isVisible)
            assertTrue(tag, pane.verticalScrollBar.isVisible)
            assertEquals(positions, listOf(form.ok, form.cancel, form.field).map { it.bounds })
            form.field.text = "Next"
            layoutForm(form.body)
            assertEquals(hint, feedback.text)
            assertEquals(0, pane.viewport.viewPosition.y)
        }
    }

    @Test fun `JB-7 JB-29 JB-67 five fields share one layout and late validation cannot submit a closed field`() = ui {
        for (tag in listOf("en", "de", "es", "fr", "ja", "ko", "pl", "pt-BR", "ru", "tr", "zh-CN", "zh-TW")) {
            val words = Words(Locale.forLanguageTag(tag))
            val form = PickerForm.renameAgent(words, "Piston")
            assertEquals("", form.hint)
            assertEquals("", form.field.accessibleContext.accessibleDescription)
            assertEquals(words.t("Random name"), form.field.emptyText.text)
            assertEquals(tag, tag == "en", form.field.emptyText.text == "Random name")
            assertEquals("Piston", form.field.selectedText)
            form.fit(px(400), px(36))
            assertEquals(px(400), form.body.preferredSize.width)
            val names = mutableListOf<String>()
            form.accept = { names.add(it) }
            form.field.text = ""
            assertEquals(words.t("Random name"), form.field.accessibleContext.accessibleDescription)
            form.field.press("ENTER")
            form.ok.doClick(0)
            assertEquals(listOf(""), names)
        }
        val calls = mutableListOf<(String?) -> Unit>()
        val form = PickerForm("Path", "Use Folder", required = "Path") { _, settle -> calls.add(settle) }
        form.accept = { fail("Cancelled edit submitted a value") }
        form.fit(px(400), px(36))
        val size = form.body.preferredSize
        form.field.press("ENTER")
        assertTrue(calls.isEmpty())
        form.field.text = "/remote"
        form.field.press("ENTER")
        form.field.press("ENTER")
        calls.single()("Invalid path")
        assertEquals(size, form.body.preferredSize)
        assertTrue(form.ok.isEnabled)
        form.field.press("ENTER")
        assertEquals(2, calls.size)
        form.close()
        calls.last()(null)
    }

    @Test fun `JB-7 speed search indexes the full location and session even for shortened labels`() {
        val directory = "/workspace/" + "repository/".repeat(5) + "backend"
        val item = Row("Review " + "component ".repeat(6), directory, preferred = true, search = "a9", hint = "session notes")
        val step = Choices(null, listOf(Row("First"), item, Row("Last"))) {}
        assertTrue(step.isSpeedSearchEnabled)
        assertEquals(1, step.defaultOptionIndex)
        assertTrue(step.getTextFor(item).length <= 40)
        assertTrue(step.getSecondaryTextFor(item)!!.length <= 32)
        for (term in listOf(directory, item.title, "a9", "session notes"))
            assertTrue(step.getIndexedString(item).contains(term))
    }

    @Test fun `JB-7 only a leaf choice commits the selected action`() {
        var chosen: Row? = null
        val backend = Row("backend")
        val location = Row("Location", children = { listOf(backend) }, separator = true)
        val step = Choices(null, listOf(Row("CLI"), location)) { chosen = it }
        assertTrue(step.hasSubstep(location))
        assertNotNull(step.getSeparatorAbove(location))
        val nested = step.onChosen(location, true) as Choices
        assertFalse(nested.isSpeedSearchEnabled)
        assertNull(chosen)
        assertNull(step.finalRunnable)
        assertFalse(nested.hasSubstep(backend))
        nested.onChosen(backend, true)
        assertNull(chosen)
        requireNotNull(nested.finalRunnable).run()
        assertSame(backend, chosen)
    }

    /** A popup without a window. [accepted] tells how it closed. */
    private class Shown(view: AgentPicker) {
        var accepted: Boolean? = null
        init {
            view.popup = Proxy.newProxyInstance(JBPopup::class.java.classLoader, arrayOf(JBPopup::class.java)) { _, method, _ ->
                when (method.name) {
                    "isVisible" -> accepted == null
                    "closeOk" -> { accepted = true; null }
                    "cancel" -> { accepted = false; null }
                    "pack", "setCaption" -> null
                    else -> error(method.name)
                }
            } as JBPopup
        }
    }

    private fun JComponent.press(key: String) =
        getActionForKeyStroke(KeyStroke.getKeyStroke(key)).actionPerformed(ActionEvent(this, 0, key))
    private fun AgentPicker.selected() = list.selectedValue?.id
    private fun AgentPicker.click(index: Int, during: () -> Unit = {}) {
        list.setSize(px(500), px(800))
        val cell = list.getCellBounds(index, index)
        fun event(id: Int) = MouseEvent(list, id, 0, MouseEvent.BUTTON1_DOWN_MASK,
            px(60), cell.y + cell.height - px(6), 1, false, MouseEvent.BUTTON1)
        // Swing's own listener needs a desktop. The picker's listener decides what a click does.
        val listener = list.mouseListeners.single { it.javaClass.name.startsWith("facade.") && it !is PathHover }
        listener.mousePressed(event(MouseEvent.MOUSE_PRESSED))
        during()
        listener.mouseReleased(event(MouseEvent.MOUSE_RELEASED))
    }
    private fun buttons(root: Container): List<JButton> =
        root.components.flatMap { listOfNotNull(it as? JButton) + if (it is Container) buttons(it) else emptyList() }

    private fun ui(test: () -> Unit) {
        var failure: Throwable? = null
        SwingUtilities.invokeAndWait { failure = runCatching(test).exceptionOrNull() }
        failure?.let { throw it }
    }

    @Test fun `JB-16 the first match keeps its caption and machines with equal names stay separate`() = ui {
        fun item(id: String, machine: String) = Choice(id, id, group = "Studio", folder = Folder(machine, "/$id")) {}
        for (kind in listOf(PickerKind.FILTER, PickerKind.RESUME)) {
            val view = AgentPicker(english, "Test", kind)
            view.results(listOf(item("first", "a"), item("second", "a"), item("third", "b")))
            val row = pickerRowHeight()
            val first = 2 * row
            fun heights(): List<Int> {
                view.fit(Dimension(px(1200), px(900)))
                val list = view.list
                list.setSize(px(400), px(300))
                return (0 until list.model.size).map { list.getCellBounds(it, it).height }
            }
            assertEquals(listOf(first, row, first), heights())
            val height = view.body.preferredSize.height
            view.focus.text = "second"
            assertEquals(listOf(first), heights())
            assertEquals(height, view.body.preferredSize.height)
            view.focus.text = ""
            assertEquals(listOf(first, row, first), heights())
            assertEquals(height, view.body.preferredSize.height)
        }
        fun saved(id: String) = Choice(ResumeTarget.Session(id, "cli", id, "/app"), id,
            group = "Saved CLI Sessions", folder = Folder(id, "/app")) {}
        assertFalse(saved("second").startsGroup(saved("first")))
    }

    private fun AgentPicker.layoutList(frame: Dimension): JBScrollPane {
        fit(frame)
        body.size = body.preferredSize
        body.doLayout()
        return body.components.filterIsInstance<JBScrollPane>().single().also { it.doLayout() }
    }

    @Test fun `JB-7 JB-16 the last result clears a footer or edge by eight at the top and bottom of a scroll`() = ui {
        for (kind in PickerKind.entries) {
            val view = AgentPicker(english, "Test", kind)
            view.results(List(4) { Choice(it, it.toString()) {} })
            val frame = Dimension(px(1200), px(900))
            val pane = view.layoutList(frame)
            assertEquals(4 * pickerRowHeight(), pane.viewport.height)
            assertEquals(view.list.background, pane.viewport.background)
            assertEquals(view.list.background, pane.background)
            assertEquals(view.list.background, pane.verticalScrollBar.background)
            fun gap(): Int {
                val footer = (view.body.layout as BorderLayout).getLayoutComponent(BorderLayout.SOUTH)
                return (footer?.y ?: view.body.height) - pane.y - pane.viewport.y - pane.viewport.height
            }
            assertEquals(px(8), gap())
            val height = view.body.height
            view.results(List(22) { Choice(it, it.toString()) {} })
            view.layoutList(frame)
            view.list.ensureIndexIsVisible(21)
            assertEquals(px(8), gap())
            assertEquals(height, view.body.height)
        }
    }

    @Test fun `JB-97 a persistent scroll bar takes space from the rows only while they overflow`() = ui {
        val frame = Dimension(px(1120), px(800))
        for (kind in PickerKind.entries) for (persistent in listOf(true, false)) {
            val picker = AgentPicker(english, "Test", kind)
            for (count in listOf(4, 25, 1)) {
                picker.results(List(count) { Choice(it, "Item $it") {} })
                val pane = picker.layoutList(frame)
                val bar = macBar(pane, persistent) as JBScrollBar
                assertTrue(pane.isOverlappingScrollBar)
                assertFalse(bar.isThin)
                assertEquals(count > 4, bar.isVisible)
                if (bar.isVisible) assertEquals(bar.preferredSize.width, bar.width)
                val track = if (persistent && bar.isVisible) bar.width else 0
                assertEquals(pane.width - track, pane.viewport.width)
                assertEquals(pane.viewport.width, picker.list.getCellBounds(0, 0).width)
            }
        }
    }

    @Test fun `JB-16 repeated Location openings keep the native UI, model, position and one wheel listener`() = ui {
        val pane = JBScrollPane()
        val original = pane.verticalScrollBar
        val model = original.model
        model.setRangeProperties(42, 20, 0, 500, false)
        pane.pickerSurface()
        val bar = pane.verticalScrollBar
        val delegate = bar.ui
        val opaque = bar.isOpaque
        assertEquals(original.ui.javaClass, delegate.javaClass)
        assertNotSame(model, original.model)
        val listeners = pane.mouseWheelListeners.size
        repeat(2) {
            pane.pickerSurface()
            assertSame(bar, pane.verticalScrollBar)
            assertSame(delegate, bar.ui)
            assertSame(model, bar.model)
            assertEquals(42, bar.value)
            assertEquals(opaque, bar.isOpaque)
            assertEquals(listeners, pane.mouseWheelListeners.size)
        }
    }

    // A basic UI registers the mouse listeners Swing needs to deliver motion
    // events. Count paint calls independently of the IDE's animation clock.
    private fun paintProbe(bar: JScrollBar): () -> Boolean {
        var paints = 0
        bar.setUI(object : BasicScrollBarUI() {
            override fun paint(g: Graphics, c: JComponent) { paints++ }
        })
        return {
            assertTrue(bar.isVisible)
            val image = BufferedImage(bar.width, bar.height, BufferedImage.TYPE_INT_ARGB)
            val g = image.createGraphics()
            val before = paints
            try { bar.paint(g) } finally { g.dispose() }
            paints != before
        }
    }

    // Give the list the bar that a Mac shows for either choice in its settings, on any machine.
    private fun macBar(pane: JBScrollPane, always: Boolean = false, action: RowAction? = null): JScrollBar {
        pane.mouseWheelListeners.filter { it.javaClass.name.startsWith("facade.") }.forEach(pane::removeMouseWheelListener)
        val model = pane.verticalScrollBar.model
        pane.verticalScrollBar = JBScrollBar(Adjustable.VERTICAL).apply { this.model = model }
        pane.installListScrollBar(action, mac = true) { always }
        // The IDE asks for this style while a mouse is connected.
        pane.verticalScrollBar.isOpaque = true
        pane.doLayout()
        pane.viewport.doLayout()
        return pane.verticalScrollBar
    }

    @Test fun `JB-18 Location reopens at the same width after the IDE removes its popup border`() = ui {
        val menu = JPopupMenu()
        val width = px(454)
        fun open(): Int {
            menu.prepareLocationSize()
            return width - menu.insets.left - menu.insets.right
        }
        for (side in listOf(1, 3, 0)) {
            val theme = BorderFactory.createEmptyBorder(0, side, 0, side)
            menu.border = theme
            val first = open()
            assertEquals(width - 2 * side, first)
            repeat(3) {
                menu.border = null
                assertEquals(first, open())
                assertSame(theme, menu.border)
            }
        }
        val other = JPopupMenu().apply { border = null }
        other.prepareLocationSize()
        assertNull(other.border)
    }

    @Test fun `JB-16 Location can measure its border before the combo popup has a component`() = ui {
        for (always in listOf(true, false)) {
            val pane = JBScrollPane(JList(arrayOf("project", "folder")))
            val bar = macBar(pane, always)
            // BasicComboPopup passes null when computing the popup height.
            val margin = pane.viewportBorder.getBorderInsets(null)
            assertEquals(0, margin.top + margin.bottom + margin.left)
            assertEquals(if (always) bar.preferredSize.width else 0, margin.right)
        }
    }

    @Test fun `JB-16 a persistent thumb paints immediately and live style changes keep the viewport and selection`() = ui {
        val picker = AgentPicker(english, "Resume", PickerKind.RESUME)
        picker.results(List(50) { Choice(it, "Agent $it") {} })
        val pane = picker.layoutList(Dimension(px(1120), px(800)))
        val bar = macBar(pane, always = true)
        val paints = paintProbe(bar)
        assertTrue(paints())
        picker.list.selectedIndex = 12
        pane.viewport.viewPosition = Point(0, px(112))
        val position = pane.viewport.viewPosition
        assertTrue(position.y > 0)
        for (opaque in listOf(false, true, false)) {
            bar.isOpaque = opaque
            pane.pickerSurface()
            pane.doLayout()
            pane.viewport.doLayout()
            assertSame(bar, pane.verticalScrollBar)
            assertEquals(opaque, bar.isOpaque)
            assertEquals(opaque, paints())
            assertEquals(pane.width - if (opaque) bar.preferredSize.width else 0, pane.viewport.width)
            if (opaque) assertEquals(pane.viewport.width, bar.x)
            assertEquals(position, pane.viewport.viewPosition)
            assertEquals(12, picker.list.selectedIndex)
            bar.dispatchEvent(MouseEvent(bar, MouseEvent.MOUSE_MOVED, 0, 0, 4, 5, 0, false))
            assertTrue(paints())
        }
    }

    @Test fun `JB-16 Page Down scrolls and reveals the thumb on the first keystroke`() {
        val done = CountDownLatch(1)
        var failure: Throwable? = null
        ui {
            val picker = AgentPicker(english, "Resume", PickerKind.RESUME)
            picker.results(List(40) { Choice(it, "Agent $it") {} })
            val pane = picker.layoutList(Dimension(px(1120), px(800)))
            pane.viewport.doLayout()
            val bar = macBar(pane)
            val paintsBar = paintProbe(bar)
            assertFalse(paintsBar())
            // Deliver the real binding on a key event without needing a desktop focus owner.
            val key = object : KeyEvent(picker.focus, KeyEvent.KEY_PRESSED, 0, 0,
                KeyEvent.VK_PAGE_DOWN, KeyEvent.CHAR_UNDEFINED), ActiveEvent {
                override fun dispatch() {
                    failure = runCatching {
                        picker.focus.press("PAGE_DOWN")
                        assertTrue(pane.viewport.viewPosition.y > 0)
                        assertTrue(paintsBar())
                    }.exceptionOrNull()
                    done.countDown()
                }
            }
            Toolkit.getDefaultToolkit().systemEventQueue.postEvent(key)
        }
        assertTrue(done.await(5, TimeUnit.SECONDS))
        failure?.let { throw it }
    }

    @Test fun `JB-16 initial paint, late rows and selection placement wait for the first scroll`() = ui {
        val picker = AgentPicker(english, "Resume", PickerKind.RESUME)
        fun rows(count: Int) = List(count) { Choice(it, "Agent $it", group = "Local") {} }
        picker.results(rows(30))
        val pane = picker.layoutList(Dimension(px(1120), px(800)))
        pane.viewport.doLayout()
        val bar = macBar(pane)
        val paintsBar = paintProbe(bar)
        assertFalse(paintsBar())
        picker.update(rows(500))
        pane.viewport.doLayout()
        pane.viewport.viewPosition = Point(0, px(64))
        assertFalse(paintsBar())
        fun mouse(kind: Int) = bar.dispatchEvent(MouseEvent(bar, kind, 0, 0, 4, 5, 0, false))
        mouse(MouseEvent.MOUSE_ENTERED)
        assertFalse(paintsBar())
        val wheel = MouseWheelEvent(pane, MouseEvent.MOUSE_WHEEL, 0, 0, 40, 20, 0, false,
            MouseWheelEvent.WHEEL_UNIT_SCROLL, 3, 1)
        pane.mouseWheelListeners.single { it.javaClass.name.startsWith("facade.") }.mouseWheelMoved(wheel)
        assertFalse(wheel.isConsumed)
        assertTrue(paintsBar())
        bar.dispatchEvent(HierarchyEvent(bar, HierarchyEvent.HIERARCHY_CHANGED,
            bar, pane, HierarchyEvent.SHOWING_CHANGED.toLong()))
        assertFalse(paintsBar())
        mouse(MouseEvent.MOUSE_MOVED)
        assertTrue(paintsBar())
    }

    @Test fun `JB-97 the last pixel of each action belongs to the row throughout a long list`() = ui {
        val view = AgentPicker(english, "Resume", PickerKind.RESUME)
        view.results(List(500) { Choice(it, "Agent $it", group = "Here") {} })
        val pane = view.layoutList(Dimension(px(1120), px(800)))
        for (action in RowAction.entries) {
            val bar = macBar(pane, action = action)
            assertTrue(bar.maximum > bar.visibleAmount * 20)
            for (value in listOf(0, bar.maximum / 2, bar.maximum)) {
                bar.value = value
                val width = view.list.width
                assertEquals(pane.width, width)
                val end = action.end(width)
                assertEquals(px(24), end - action.start(width))
                assertTrue(action.hit(end - 1, width))
                assertFalse(action.hit(end, width))
                val middle = bar.y + bar.height / 2
                fun at(x: Int) = SwingUtilities.getDeepestComponentAt(pane, x, middle)
                fun pointer(id: Int) = bar.dispatchEvent(MouseEvent(bar, id, 0, 0, bar.width - 1, middle, 0, false))
                assertSame(view.list, at(end - 1))
                assertSame(bar, at(end))
                // The thumb widens under the pointer. All of it can then be dragged.
                pointer(MouseEvent.MOUSE_ENTERED)
                assertSame(bar, at(bar.x))
                assertSame(view.list, at(bar.x - 1))
                pointer(MouseEvent.MOUSE_EXITED)
                assertSame(view.list, at(end - 1))
            }
        }
    }

    @Test fun `JB-96 other systems keep the style that the IDE asks for`() = ui {
        val pane = JBScrollPane(JList(arrayOf("project")))
        pane.installListScrollBar(mac = false) { error("only macOS has this setting") }
        for (opaque in listOf(true, false)) {
            pane.verticalScrollBar.isOpaque = opaque
            assertEquals(opaque, pane.verticalScrollBar.isOpaque)
        }
    }

    @Test fun `JB-97 the machine and worktree buttons have equal gaps within their highlight`() = ui {
        val previous = UIManager.get("List.rowHeight")
        try {
            for ((theme, gap) in listOf(24 to 4, 28 to 6)) {
                UIManager.put("List.rowHeight", theme)
                assertEquals(px(20 + 2 * gap), pickerRowHeight())
                equalGaps(px(gap))
            }
        } finally {
            UIManager.put("List.rowHeight", previous)
        }
    }

    private fun equalGaps(expected: Int) {
        val height = pickerRowHeight()
        fun check(row: JComponent, action: RowAction) {
            val width = px(400)
            row.setSize(width, height)
            row.doLayout()
            val image = BufferedImage(width, height, BufferedImage.TYPE_INT_RGB)
            image.createGraphics().apply { row.paint(this); dispose() }
            val clear = action.left(width) + px(2)
            val highlight = image.getRGB(clear, 1)
            assertNotEquals(highlight, image.getRGB(clear, height / 2))
            fun gap(colors: List<Int>) = colors.dropWhile { it != highlight }.takeWhile { it == highlight }.size
            val above = gap((0 until height / 2).map { image.getRGB(clear, it) })
            val below = gap((height - 1 downTo height / 2).map { image.getRGB(clear, it) })
            val beside = gap((width - 1 downTo clear).map { image.getRGB(it, height / 2) })
            assertEquals(listOf(expected, expected, expected), listOf(above, below, beside))
        }
        val repository = LaunchPlace(Folder("mac", "/code"), LocationLabel("code", "/", "repo"))
        check(LocationOption().apply {
            bind(repository, "", divider = false, active = true, action = "New Worktree…", hovered = true, hot = true)
        }, RowAction.WORKTREE)
        val machine = MachineRow("mac", "Studio", false, "dev@office", "Online", null, true)
        val list = MachinePicker("Machines", listOf(machine), "mac", Words(Locale.ENGLISH), {}) {}.list
        list.setSize(px(400), px(90))
        list.dispatchEvent(MouseEvent(list, MouseEvent.MOUSE_MOVED, 0, 0, RowAction.MACHINE.left(list.width), px(10), 0, false))
        check(list.cellRenderer.getListCellRendererComponent(list, list.model.getElementAt(0), 0, true, false) as JComponent,
            RowAction.MACHINE)
    }

    private fun JList<*>.pointAt(index: Int, x: Int = px(63), caption: Boolean = false) {
        val row = getCellBounds(index, index)
        val y = if (caption) row.y + px(3) else row.y + row.height - px(12)
        dispatchEvent(MouseEvent(this, MouseEvent.MOUSE_MOVED, 0, 0, x, y, 0, false))
    }

    private fun JList<Choice>.rowPixels(index: Int): IntArray {
        val cell = cellRenderer.getListCellRendererComponent(this, model.getElementAt(index), index,
            selectedIndex == index, false) as JComponent
        cell.setSize(width, cell.preferredSize.height)
        cell.doLayout()
        val image = BufferedImage(width, cell.height, BufferedImage.TYPE_INT_RGB)
        val graphics = image.createGraphics()
        try { cell.paint(graphics) } finally { graphics.dispose() }
        return image.getRGB(0, 0, width, cell.height, null, 0, width)
    }

    @Test fun `JB-13 JB-16 picker hover follows the pointer without moving the selection or checks`() = ui {
        for (kind in PickerKind.entries) {
            val view = AgentPicker(english, "Picker", kind)
            val grouped = kind == PickerKind.RESUME || kind == PickerKind.FILTER
            val filter = kind == PickerKind.FILTER
            val rows = List(20) { i -> Choice(i, "Row $i", group = if (grouped) "Machine $i" else "",
                checked = if (filter) ({ i == 0 }) else null, count = if (filter) 2 else 0) { error("Hover activated a row") } }
            view.results(rows)
            val pane = view.layoutList(Dimension(px(1200), px(900)))
            pane.viewport.doLayout()
            val list = view.list
            val selected = list.rowPixels(0)
            val idle = list.rowPixels(1)
            val second = list.rowPixels(2)
            list.pointAt(1)
            assertEquals(0, view.selected())
            assertArrayEquals(selected, list.rowPixels(0))
            assertArrayEquals(second, list.rowPixels(2))
            val painted = list.rowPixels(1)
            val changes = idle.indices.filter { idle[it] != painted[it] }
            assertTrue(kind.name, changes.isNotEmpty())
            assertTrue(changes.all { it % list.width in px(8) until list.width - px(8) &&
                it >= idle.size - list.width * pickerRowHeight() })
            if (grouped) {
                list.pointAt(1, caption = true)
                assertArrayEquals(idle, list.rowPixels(1))
                list.pointAt(1)
            }
            pane.viewport.viewPosition = Point(0, list.getCellBounds(1, 1).height)
            assertEquals(0, view.selected())
            assertArrayEquals(idle, list.rowPixels(1))
            assertFalse(second.contentEquals(list.rowPixels(2)))
            view.focus.press("DOWN")
            assertEquals(1, view.selected())
            assertArrayEquals(second, list.rowPixels(2))
            list.pointAt(2)
            list.dispatchEvent(MouseEvent(list, MouseEvent.MOUSE_EXITED, 0, 0, -1, 0, 0, false))
            assertArrayEquals(second, list.rowPixels(2))
            list.pointAt(2)
            view.focus.text = "Row"
            assertArrayEquals(second, list.rowPixels(2))
            if (filter) assertEquals(listOf(0), rows.filter { it.checked?.invoke() == true }.map { it.id })
        }
    }

    @Test fun `JB-16 JB-28 hovering machines does not retarget Enter and clicking chooses the pointed row`() = ui {
        for (manage in listOf(false, true)) {
            val choices = mutableListOf<String>()
            val machines = listOf("local", "builder").map { MachineRow(it, it, it == "local", "", "Online", null, true) }
            val view = MachinePicker("Machines", machines, "local", Words(Locale.ENGLISH),
                if (manage) ({ choices.add("add") }) else null) { choices.add(it.id) }
            val list = view.list
            list.setSize(px(490), px(140))
            val first = list.rowPixels(0)
            val next = list.rowPixels(1)
            list.pointAt(1)
            assertArrayEquals(first, list.rowPixels(0))
            assertFalse(next.contentEquals(list.rowPixels(1)))
            assertEquals(0, list.selectedIndex)
            list.press("ENTER")
            assertEquals(listOf("local"), choices)
            val bounds = list.getCellBounds(1, 1)
            for (type in listOf(MouseEvent.MOUSE_PRESSED, MouseEvent.MOUSE_RELEASED)) {
                list.dispatchEvent(MouseEvent(list, type, 0, 0, px(36), bounds.y + px(6), 1, false, MouseEvent.BUTTON1))
            }
            assertEquals(listOf("local", "builder"), choices)
            assertEquals(1, list.selectedIndex)
            if (manage) {
                val add = list.rowPixels(2)
                list.pointAt(2, caption = true)
                assertArrayEquals(add, list.rowPixels(2))
                list.pointAt(2)
                assertFalse(add.contentEquals(list.rowPixels(2)))
            }
        }
    }

    @Test fun `JB-27 opening rows include fixed controls and adapt to short IDE windows without cutting a CLI`() = ui {
        val row = pickerRowHeight()
        fun launch() = AgentPicker(english, "New", PickerKind.LAUNCH).apply {
            body.add(JPanel().apply { preferredSize = Dimension(px(400), px(80)) }, BorderLayout.SOUTH)
            loading()
        }
        val normal = Dimension(px(1200), px(900))
        val short = Dimension(px(420), px(300))
        val opened = launch()
        val viewport = opened.layoutList(normal).viewport
        assertEquals(8 * row, viewport.height)
        opened.results(List(14) { Choice(it, it.toString()) {} })
        assertEquals(8 * row, opened.layoutList(normal).viewport.height)
        val compact = launch()
        val smaller = compact.layoutList(short).viewport.height
        assertTrue(smaller in row until 8 * row)
        assertEquals(0, smaller % row)
        assertTrue(compact.body.width < short.width)
        assertTrue(compact.body.height + pickerOrigin(short, compact.body.width).y < short.height)
        val resume = AgentPicker(english, "Resume", PickerKind.RESUME).apply { loading() }
        assertEquals(11 * row, resume.layoutList(normal).viewport.height)
        val known = AgentPicker(english, "Resume", PickerKind.RESUME).apply { results(List(7) { Choice(it, "Agent $it") {} }) }
        Shown(known)
        val initial = known.layoutList(normal).viewport.height
        assertEquals(7 * row, initial)
        for (query in listOf("Agent 6", "Missing", "")) {
            known.focus.text = query
            assertEquals(initial, known.layoutList(normal).viewport.height)
        }
    }

    @Test fun `JB-27 a quick reply sizes the first frame and a late reply never reopens or resizes it`() {
        val firstFrame = CountDownLatch(1)
        val frame = Dimension(px(1200), px(900))
        val openings = mutableListOf<Int>()
        val rows = List(3) { Choice(it, "CLI $it") {} }
        lateinit var delayed: AgentPicker
        fun open(view: AgentPicker, slow: Boolean) {
            view.loading()
            view.whenReady {
                openings.add(view.layoutList(frame).viewport.height)
                if (slow) firstFrame.countDown()
            }
        }
        ui {
            val quick = AgentPicker(english, "Quick", PickerKind.LAUNCH)
            open(quick, false)
            quick.results(rows)
            assertEquals(listOf(3 * pickerRowHeight()), openings)
            quick.results(rows + Choice(4, "Late") {})
            delayed = AgentPicker(english, "Slow", PickerKind.LAUNCH)
            open(delayed, true)
        }
        assertTrue(firstFrame.await(5, TimeUnit.SECONDS))
        ui {
            delayed.results(rows)
            val row = pickerRowHeight()
            assertEquals(listOf(3 * row, 8 * row), openings)
            assertEquals(8 * row, delayed.layoutList(frame).viewport.height)
        }
    }

    @Test fun `JB-16 JB-27 JB-28 dividers and captions never split the last visible choice`() = ui {
        val row = pickerRowHeight()
        val frame = Dimension(px(1200), px(900))
        fun machine(n: Int) = MachineRow("pc$n", "Studio $n", false, "", "Online", null, true)
        for (count in listOf(1, 9, 10, 16)) {
            val picker = MachinePicker("Machines", List(count, ::machine), "pc0", Words(Locale.ENGLISH), {}) {}
            picker.fit(frame)
            val body = picker.body
            body.size = body.preferredSize
            body.doLayout()
            val visible = if (count < 10) (count + 1) * row + px(9) else 10 * row
            assertEquals(visible, body.viewport.height)
            assertEquals(px(8), body.insets.bottom)
            assertEquals(picker.list.background, body.verticalScrollBar.background)
        }
        val filter = AgentPicker(english, "Filter", PickerKind.FILTER)
        filter.results(List(24) { Choice(it, "Folder $it", group = "Machine $it") {} })
        val height = filter.layoutList(frame).viewport.height
        assertEquals(0, height % (2 * row))
        assertTrue(height >= 2 * row)
        assertTrue(filter.body.height <= pickerLimits(frame).height)
    }

    @Test fun `JB-10 JB-16 counts reserve one column and captions meet the same trailing edge`() = ui {
        val view = AgentPicker(english, "Filter", PickerKind.FILTER)
        val list = view.list
        val options = listOf(103, 1, 0).map { n ->
            Choice(n, "Choice $n", "Some very long text ".repeat(6), checked = { false },
                group = "Mac", count = n) {}
        }
        view.results(options)
        val renderer = list.cellRenderer.getListCellRendererComponent(list,
            list.model.getElementAt(0), 0, false, false) as ChoiceRenderer
        fun render(index: Int): List<JLabel> {
            val item = list.model.getElementAt(index)
            renderer.getListCellRendererComponent(list, item, index, index == 0, false)
            renderer.setSize(px(400), renderer.preferredSize.height)
            renderer.doLayout()
            return renderer.components.filterIsInstance<JLabel>().filter { it.isVisible }
        }
        val right = px(400) - px(16)
        fun JLabel.end() = x + width
        val first = render(0)
        val checkbox = renderer.components.filterIsInstance<JCheckBox>().single()
        val visibleLeft = checkbox.x + ((checkbox.width - px(16)) / 2).coerceAtLeast(0)
        val badge = first.single { it.text == "103" }
        assertEquals(visibleLeft, renderer.width - badge.end())
        assertEquals((checkbox.y + checkbox.height / 2), badge.y + badge.height / 2)
        assertEquals(right, badge.end())
        assertEquals(right, first.single { it.text == "Mac" }.end())
        val edge = first.single { it.text.startsWith("Some") }.end()
        assertTrue(edge < first.single { it.text == "103" }.x)
        assertTrue(renderer.accessibleContext.accessibleName.endsWith("103"))
        assertFalse(render(2).any { it.text == "0" })
        assertFalse(renderer.accessibleContext.accessibleName.endsWith(" · 0"))
        view.focus.text = "Choice 1 "
        assertEquals(right, render(1).single { it.text == "1" }.end())
        assertEquals(edge, render(1).single { it.text.startsWith("Some") }.end())
        view.focus.text = "Choice 0"
        assertEquals(edge, render(0).single { it.text.startsWith("Some") }.end())
        assertEquals(right, render(0).single { it.text == "Mac" }.end())
    }

    @Test fun `JB-20 caption, count, checkbox and spare space never borrow the nearby path`() = ui {
        val view = AgentPicker(english, "Filter", PickerKind.FILTER)
        val list = view.list
        val label = LocationLabel("app", "/users/" + "x".repeat(52) + "/px", "folder")
        val location = Choice(1, label.name, group = "PC", location = label, count = 13,
            checked = { false }, folder = Folder("pc", label.context + "/app")) {}
        view.results(listOf(location))
        val renderer = list.cellRenderer.getListCellRendererComponent(list,
            list.model.getElementAt(0), 0, false, false) as ChoiceRenderer
        val metrics = list.getFontMetrics(list.font)
        val width = px(310)
        list.setSize(width, px(100))
        assertEquals(-1, list.itemAt(Point(px(40), px(9)), pickerRowHeight()))
        assertEquals(0, list.itemAt(Point(px(40), px(32)), pickerRowHeight()))
        assertEquals(-1, list.itemAt(Point(px(40), px(80)), pickerRowHeight()))
        for (x in listOf(px(20), px(240), width - px(20)))
            assertNull("Pointer x=$x", renderer.hint(location, metrics, x, width))
        assertEquals(PathHint("folder", label.context + "/app"), renderer.hint(location, metrics, px(60), width))
        assertNull(renderer.hint(location, metrics, px(60), px(1000)))
    }

    @Test fun `JB-56 the search field reports the current choice and toggles without taking list focus`() = ui {
        val view = AgentPicker(english, "Filter", PickerKind.FILTER)
        val changes = mutableListOf<Pair<String, Boolean>?>()
        var checked = false
        view.focus.accessibleContext.addPropertyChangeListener {
            if (it.propertyName == AccessibleContext.ACCESSIBLE_ACTIVE_DESCENDANT_PROPERTY) {
                val item = (it.newValue as? Accessible)?.accessibleContext
                changes.add(item?.let { it.accessibleName to it.accessibleStateSet.contains(AccessibleState.CHECKED) })
            }
        }
        val rows = listOf(Choice("all", "All", checked = { !checked }) { checked = false },
            Choice("shop", "Shop", checked = { checked }) { checked = !checked })
        view.results(rows)
        Shown(view)
        view.focus.press("DOWN")
        view.focus.press("SPACE")
        view.update(rows)
        view.focus.press("SPACE")
        assertFalse(view.list.isFocusable)
        val child = view.list.accessibleContext.getAccessibleChild(1).accessibleContext
        assertEquals(AccessibleRole.CHECK_BOX, child.accessibleRole)
        assertFalse(child.accessibleStateSet.contains(AccessibleState.CHECKED))
        assertEquals(listOf("All" to true, "Shop" to false, "Shop" to true, "Shop" to false), changes)
        view.focus.text = "no such row"
        assertNull(changes.last())
    }

    @Test fun `JB-57 Resume matches words across hidden and visible fields`() = ui {
        // A machine is known by an ID that nobody types.
        val machine = "7c9e6679-7425-40de-944b-e07fc1f90ae7"
        val catalog = Catalog("/src").apply {
            connected("local")
            machines(listOf(MachineRecord(machine, "gpu", MachineState.ONLINE)))
        }
        val words = Words(Locale.ENGLISH)
        val ref = AgentRef(machine, "a3")
        val candidate = ResumeCandidate(ResumeTarget.Agent(ref), "kimi", Folder(machine, "/work/services"), "session-id",
            name = "Nova", title = "Suite", summary = "Fix flaky tests")
        val row = resumeRows(listOf(candidate), catalog, words).single()
        val choice = Choice(candidate.target, row.title, row.detail, search = row.search, group = row.group) {}
        val view = AgentPicker(english, "Agents", PickerKind.RESUME)
        view.results(listOf(choice))
        for (query in listOf("a3@gpu flaky", "  FLAKY   a3@gpu ", "code  /work  KIMI Suite", "Nova gpu flaky", "session-id")) {
            view.focus.text = query
            assertEquals(query, candidate.target, view.selected())
        }
        view.focus.text = "a3@gpu missing"
        assertNull(view.selected())
    }

    @Test fun `JB-10 checks change in place and only Enter or the visible button accepts them`() = ui {
        for (accept in listOf<(AgentPicker) -> Unit>({ it.focus.press("ENTER") }, { buttons(it.body).single().doClick(0) })) {
            val checks = mutableSetOf<String>()
            val view = AgentPicker(english, "Filter", PickerKind.FILTER)
            view.results(listOf("shop", "api").map { name ->
                Choice(name, name, checked = { name in checks }) { if (!checks.add(name)) checks.remove(name) }
            })
            val popup = Shown(view)
            view.focus.press("SPACE")
            view.click(1)
            assertEquals(setOf("shop", "api"), checks)
            view.focus.text = "nothing matches"
            view.focus.press("SPACE")
            assertNull(popup.accepted)
            accept(view)
            assertEquals(true, popup.accepted)
            assertEquals(setOf("shop", "api"), checks)
        }
    }

    @Test fun `JB-15 a row runs once, never while its list is loading and only for the record under the click`() = ui {
        val chosen = mutableListOf<Any>()
        fun rows(vararg names: String) = names.map { Choice(it, it) { chosen.add(it) } }
        val view = AgentPicker(english, "Resume Agent", PickerKind.RESUME)
        val popup = Shown(view)
        view.loading()
        view.focus.press("ENTER")
        view.results(emptyList(), "Nothing", waiting = true)
        view.focus.press("ENTER")
        assertNull(popup.accepted)
        view.results(rows("a", "b"), waiting = true)
        // Another machine answers between press and release.
        view.click(0) { view.results(rows("late", "a", "b")) }
        assertTrue(chosen.isEmpty())
        view.click(1)
        view.focus.press("ENTER")
        assertEquals(listOf<Any>("a"), chosen)
        assertEquals(true, popup.accepted)
    }

    @Test fun `JB-15 JB-17 late results keep the query and follow the selected record`() = ui {
        fun row(id: Any, name: String = id.toString()) = Choice(id, name) {}
        val view = AgentPicker(english, "Filter", PickerKind.FILTER)
        Shown(view)
        view.results(listOf(row("one"), row("tree"), row("two")), waiting = true)
        view.focus.text = "t"
        view.focus.press("DOWN")
        assertEquals("two", view.selected())
        view.results(listOf(row("three"), row("tree"), row("late"), row("two")))
        assertEquals("t", view.focus.text)
        assertEquals("two", view.selected())
        view.focus.press("UP")
        view.focus.press("UP")
        assertEquals("tree", view.selected())
        view.update(listOf(row("three"), row("repository"))) { if (it == "tree") "repository" else it }
        assertEquals("repository", view.selected())
    }

    @Test fun `JB-15 JB-18 New Agent returns to the first CLI and its footer never moves again`() = ui {
        val view = AgentPicker(english, "New Agent", PickerKind.LAUNCH)
        Shown(view)
        fun clis(count: Int) = (1..count).map { Choice(it, "CLI $it") {} }
        fun height(): Int {
            view.fit(Dimension(px(1200), px(900)))
            return view.body.preferredSize.height
        }
        view.loading()
        view.focus.text = "CLI 4"
        view.results(clis(5))
        assertEquals(4, view.selected())
        val height = height()
        view.focus.text = ""
        assertEquals(1, view.selected())
        view.focus.press("DOWN")
        view.loading()
        assertEquals(height, height())
        view.results(clis(2))
        assertEquals(1, view.selected())
        assertEquals(height, height())
        view.results(emptyList(), "No CLI is available")
        assertEquals(height, height())
        view.results(clis(9))
        assertEquals(height, height())
    }

    @Test fun `JB-51 PICK-33 late results preserve a scrolled row after the pointer leaves the list`() = ui {
        val picker = AgentPicker(english, "Resume", PickerKind.RESUME)
        Shown(picker)
        val rows = List(60) { Choice(it, "Agent $it", group = "Local") {} }
        picker.results(rows, waiting = true)
        val pane = picker.layoutList(Dimension(px(1120), px(800)))
        pane.viewport.doLayout()
        val list = picker.list
        val bar = pane.verticalScrollBar
        val height = pickerRowHeight()
        for (drag in listOf(false, true)) {
            val extra = if (drag) 6 else 3
            val offset = if (drag) 24 else 13
            if (drag) bar.valueIsAdjusting = true
            bar.value = offset * height + px(7)
            if (drag) bar.valueIsAdjusting = false
            val first = list.firstVisibleIndex
            assertTrue(first > 0)
            val id = list.model.getElementAt(first).id
            val y = list.getCellBounds(first, first).y - pane.viewport.viewPosition.y
            val batch = List(extra) { Choice("late-$it", "Peer $it", group = "Peer") {} }
            picker.results(batch + rows)
            pane.viewport.doLayout()
            val visible = list.firstVisibleIndex
            assertEquals(id, list.model.getElementAt(visible).id)
            assertEquals(y, list.getCellBounds(visible, visible).y - pane.viewport.viewPosition.y)
            assertEquals(0, picker.selected())
        }
    }

    @Test fun `JB-27 Resume keeps its opening viewport through batches, empty searches and clearing`() = ui {
        val view = AgentPicker(english, "Resume", PickerKind.RESUME)
        val popup = Shown(view)
        val frame = Dimension(px(1200), px(900))
        fun size(): Dimension { view.fit(frame); return view.body.preferredSize }
        view.loading()
        val opening = size()
        val rows = List(22) { Choice(it, "Record $it", group = if (it < 5) "Mac" else "Studio") {} }
        view.results(rows.take(3), waiting = true)
        assertEquals(opening, size())
        view.focus.text = "Record 2"
        view.results(rows)
        assertEquals(2, view.selected())
        assertEquals(opening, size())
        view.focus.text = "unmatched"
        assertEquals(0, view.list.model.size)
        assertEquals(opening, size())
        view.focus.text = ""
        assertEquals(22, view.list.model.size)
        assertEquals(opening, size())
        assertNull(popup.accepted)
    }

    @Test fun `JB-18 JB-28 JB-29 New Location switches only the child and discards a cancelled path`() = ui {
        val local = MachineRow("mac", "Mac", true, "Local", "Online", null, true)
        val peers = List(12) { local.copy(id = "build$it", name = "Build $it", local = false) }
        val replies = mutableListOf<(String?) -> Unit>()
        val result = mutableListOf<Folder>()
        val chooser = LocationPicker("New Location", listOf(local) + peers, "build9", Words(Locale.ENGLISH),
            browse = { fail("Unexpected local path"); null }) { id ->
            PickerForm(id, "Use Folder", required = "Path") { _, finish -> replies.add(finish) }
        }
        val machines = chooser.machines
        val frame = Dimension(px(1120), px(800))
        machines.fit(frame)
        chooser.titleHeight = px(36)
        chooser.accept = { result.add(it) }
        var escaped = false
        chooser.escape = { escaped = true }
        val listSize = chooser.body.preferredSize
        assertEquals(inputWidth(frame), listSize.width)
        assertEquals(px(400), listSize.width)
        machines.list.press("ENTER")
        val first = requireNotNull(chooser.form)
        assertEquals("build9", first.title)
        assertEquals(listSize.width, chooser.body.preferredSize.width)
        first.field.text = "/old"
        first.field.press("ENTER")
        chooser.body.press("ESCAPE")
        assertSame(machines.body, chooser.body.components.single())
        assertEquals(listSize, chooser.body.preferredSize)
        assertEquals("build9", machines.list.selectedValue.id)
        assertFalse(escaped)
        machines.list.selectedIndex = 2
        machines.list.press("ENTER")
        val second = requireNotNull(chooser.form)
        replies.single()(null)
        assertTrue(result.isEmpty())
        second.field.text = "/work"
        second.field.press("ENTER")
        replies.last()(null)
        assertEquals(listOf(Folder("build1", "/work")), result)
    }

    @Test fun `JB-18 JB-28 local browsing returns to the same list and Escape backs out once`() = ui {
        val local = MachineRow("mac", "Mac", true, "Local", "Online", null, true)
        val rows = listOf(local, local.copy(local = false, id = "pc"))
        var file: Folder? = null
        var selected: Folder? = null
        var escapes = 0
        lateinit var chooser: LocationPicker
        chooser = LocationPicker("New Location", rows, "mac", Words(Locale.ENGLISH), browse = { owner ->
            assertSame(chooser.machines.list, owner)
            assertTrue(chooser.browsing)
            chooser.body.press("ESCAPE")
            file
        }) { id ->
            assertEquals("pc", id)
            PickerForm("Path", "Use Folder")
        }
        chooser.escape = { escapes++ }
        chooser.accept = { selected = it }
        chooser.machines.list.press("ENTER")
        assertFalse(chooser.browsing)
        assertNull(selected)
        assertNull(chooser.form)
        assertEquals(0, escapes)
        chooser.machines.list.selectedIndex = 1
        chooser.machines.list.press("ENTER")
        requireNotNull(chooser.form).cancel.doClick(0)
        assertEquals(1, chooser.machines.list.selectedIndex)
        assertEquals(0, escapes)
        chooser.machines.list.selectedIndex = 0
        file = Folder("mac", "/project")
        chooser.machines.list.press("ENTER")
        assertEquals(file, selected)
        chooser.body.press("ESCAPE")
        assertEquals(1, escapes)
    }

    @Test fun `JB-131 both machine lists reveal only a clipped name and its own icon`() = ui {
        val local = MachineRow("local", "Developer workstation – 東京", true, "Local", "Online", null, false)
        val peer = MachineRow("gpu", "Remote GPU workstation", false, "", "Sign-in required", null, true)
        val machines = listOf(local, peer, peer.copy(id = "lab", name = "Lab", detail = "user@host".repeat(20)))
        for (manage in listOf(true, false)) {
            val add: (() -> Unit)? = if (manage) ({}) else null
            val picker = MachinePicker("Machines", machines, "local", english, add) {}
            val list = picker.list
            list.font = list.font.deriveFont(if (manage) 13f else 18f)
            fun row(index: Int, width: Int): JLabel {
                list.setSize(width, px(200))
                val entry = list.model.getElementAt(index)
                val cell = list.cellRenderer.getListCellRendererComponent(list, entry, index, false, false) as Container
                cell.setSize(width, pickerRowHeight())
                cell.doLayout()
                return cell.components.filterIsInstance<JLabel>().single { it.text == entry.title }
            }
            fun at(index: Int, x: Int): PathHint? {
                val bounds = list.getCellBounds(index, index)
                return picker.nameHint(Point(x, bounds.y + bounds.height - px(10)))
            }
            for (index in 0..1) {
                // Find the actual pixel at which the rendered name stops fitting.
                var low = px(150)
                var high = px(1600)
                while (high - low > 1) {
                    val width = (low + high) / 2
                    val name = row(index, width)
                    if (name.width < name.preferredSize.width) low = width else high = width
                }
                val fits = row(index, high)
                assertEquals(fits.preferredSize.width, fits.width)
                assertNull(at(index, fits.x))
                val clipped = row(index, low)
                assertTrue(clipped.width < clipped.preferredSize.width)
                val start = clipped.x
                val end = start + clipped.width
                val expected = PathHint(clipped.icon, machines[index].name)
                // Render another row before measuring the target under the pointer.
                row(2, low)
                assertEquals(expected, at(index, start))
                assertEquals(expected, at(index, end - 1))
                assertNull(at(index, start - 1))
                assertNull(at(index, end))
                assertNull(at(index, low - px(24)))
                assertNull(at(2, start))
                if (manage) assertNull(at(3, start))
            }
            assertNull(picker.nameHint(Point(px(30), px(180))))
            assertEquals(0, list.selectedIndex)
        }
    }

    @Test fun `JB-131 machine name hints follow pointer events and clear on menu and model changes`() = ui {
        val machine = MachineRow("mac", "Studio ".repeat(18), false, "dev@office", "Online", null, true)
        val picker = MachinePicker("Machines", listOf(machine), "mac", english, {}) {}
        val list = picker.list
        list.setSize(px(400), px(90))
        val viewport = picker.body.viewport
        // A pending hint watches the viewport so that scrolling can dismiss it.
        fun move(x: Int) {
            list.dispatchEvent(MouseEvent(list, MouseEvent.MOUSE_MOVED, 0, 0, x, px(12), 0, false))
        }
        val idle = viewport.changeListeners.size
        move(px(380))
        val row = viewport.changeListeners.size
        move(px(60))
        assertEquals(row + 1, viewport.changeListeners.size)
        move(px(380))
        assertEquals(row, viewport.changeListeners.size)
        move(px(60))
        picker.menu { _, _, close ->
            move(px(60))
            assertEquals(idle, viewport.changeListeners.size)
            close()
        }
        move(px(60))
        assertEquals(row + 1, viewport.changeListeners.size)
        picker.update(listOf(machine.copy(name = "Studio")))
        assertEquals(row, viewport.changeListeners.size)
        list.dispatchEvent(MouseEvent(list, MouseEvent.MOUSE_EXITED, 0, 0, 0, 0, 0, false))
        assertEquals(idle, viewport.changeListeners.size)
    }

    @Test fun `JB-28 the machine action leaves name, destination and state in place`() = ui {
        val machine = MachineRow("mac", "Studio", false, "dev@office", "Online", null, true)
        val selected = mutableListOf<String>()
        val picker = MachinePicker("Machines", listOf(machine), "mac", Words(Locale.ENGLISH),
            { selected.add("add") }) { selected.add(it.id) }
        val list = picker.list
        list.setSize(px(544), px(90))
        fun render(): Container {
            val cell = list.cellRenderer.getListCellRendererComponent(list, list.model.getElementAt(0), 0, true, false) as Container
            cell.setSize(list.width, pickerRowHeight())
            cell.doLayout()
            return cell
        }
        fun text() = render().components.filterIsInstance<JLabel>()
            .filter { it.isVisible && !it.text.isNullOrBlank() }.associate { it.text to it.bounds }
        val idle = text()
        assertEquals(setOf("Studio", "dev@office", "Online"), idle.keys)
        val right = idle.getValue("Online")
        assertEquals(list.width - px(16), right.x + right.width)
        fun pixels(): IntArray {
            val cell = render()
            assertTrue(cell.accessibleContext.accessibleName.endsWith("Online"))
            val image = BufferedImage(cell.width, cell.height, BufferedImage.TYPE_INT_RGB)
            val graphics = image.createGraphics()
            try { cell.paint(graphics) } finally { graphics.dispose() }
            return image.getRGB(0, 0, cell.width, cell.height, null, 0, cell.width)
        }
        val before = pixels()
        list.dispatchEvent(MouseEvent(list, MouseEvent.MOUSE_MOVED, 0, 0, px(60), px(10), 0, false))
        assertEquals(idle, text())
        val during = pixels()
        val changed = before.indices.filter { before[it] != during[it] }.map { it % list.width }
        assertTrue(changed.isNotEmpty())
        assertTrue(changed.all { it >= list.width - px(54) })

        // JB-13, JB-28. Enter the dots without changing rows. The existing label fade
        // and glyph stay put. Only the 20 px backing rectangle can change.
        fun move(x: Int) {
            list.dispatchEvent(MouseEvent(list, MouseEvent.MOUSE_MOVED, 0, 0, x, px(14), 0, false))
        }
        val left = list.width - px(32)
        move(left)
        val button = pixels()
        assertEquals(idle, text())
        val top = (pickerRowHeight() - px(20)) / 2
        val delta = during.indices.filter { during[it] != button[it] }
        assertTrue(delta.size > px(10) * px(10))
        assertTrue(delta.all { it % list.width in left until left + px(20) &&
            it / list.width in top until top + px(20) })
        for (x in listOf(left - px(4), left + px(20) - 1)) {
            move(x)
            assertArrayEquals(button, pixels())
        }
        for (x in listOf(left - px(4) - 1, left + px(20), px(60))) {
            move(x)
            assertArrayEquals(during, pixels())
        }
        assertTrue(selected.isEmpty())
        move(left)
        list.dispatchEvent(MouseEvent(list, MouseEvent.MOUSE_EXITED, 0, 0, 0, 0, 0, false))
        assertArrayEquals(before, pixels())
        list.press("ENTER")
        list.selectedIndex = 1
        list.press("ENTER")
        assertEquals(listOf("mac", "add"), selected)
        val peer = machine.copy(id = "pc", name = "Builder")
        list.selectedIndex = 0
        picker.update(listOf(peer, machine.copy(name = "Workstation")))
        assertEquals(1, list.selectedIndex)
        assertEquals("Workstation", list.selectedValue.title)
        picker.update(listOf(peer))
        assertEquals("pc", list.selectedValue.id)
        assertEquals(0, list.selectedIndex)
        val choose = MachinePicker("Location", listOf(machine), "mac", Words(Locale.ENGLISH)) {}
        assertFalse(choose.list.model.getElementAt(0).more)
        assertEquals(1, choose.list.model.size)
    }
}
