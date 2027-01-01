package facade.panel

import com.intellij.openapi.actionSystem.KeyboardShortcut
import com.intellij.openapi.actionSystem.ex.ActionUtil
import com.intellij.openapi.util.Disposer
import com.intellij.openapi.util.SystemInfo
import com.intellij.ui.components.JBScrollPane
import facade.drawing.PathHint
import facade.drawing.PathHover
import facade.drawing.RowAction
import facade.drawing.clipped
import facade.drawing.fadeForAction
import facade.drawing.installListScrollBar
import facade.drawing.px
import facade.framework.AgentState
import facade.framework.agent
import facade.panel.model.AgentRow
import facade.panel.model.Alert
import facade.panel.model.Detail
import facade.panel.model.Heading
import facade.panel.model.PanelFixture
import facade.panel.model.PanelModelTest
import facade.panel.model.PanelRow
import facade.pickers.MenuKeys
import facade.shared.Words
import facade.terminal.WorkingLight
import org.junit.Assert.*
import org.junit.Test
import java.awt.Color
import java.awt.Component
import java.awt.Container
import java.awt.Font
import java.awt.Point
import java.awt.event.ActionEvent
import java.awt.event.InputEvent
import java.awt.event.MouseEvent
import java.awt.image.BufferedImage
import java.text.BreakIterator
import java.util.Locale
import javax.accessibility.AccessibleContext
import javax.accessibility.AccessibleState
import javax.swing.JButton
import javax.swing.JList
import javax.swing.JRootPane
import javax.swing.JTextArea
import javax.swing.KeyStroke
import javax.swing.SwingUtilities
import javax.swing.UIManager
import javax.swing.event.ListDataEvent
import javax.swing.event.ListDataListener

class PanelTest {
    private val words = Words(Locale.ENGLISH)
    private fun section() = PanelFixture().show(*PanelModelTest.alerting()).model.state().groups.single()

    @Test fun `JB-53 narrow rows distinguish pinned names and IDs across machines even under More`() {
        SwingUtilities.invokeAndWait {
            val list = JList<PanelRow>().apply {
                font = Font("Dialog", Font.PLAIN, 13)
                foreground = Color.BLACK
                background = Color.WHITE
            }
            val renderer = PanelRenderer(words)
            val machines = listOf("alpha", "beta").flatMap { site ->
                listOf("east", "west").map { "runner-$site-long-shared-machine-prefix-$it-production" }
            } + "other"
            val agents = machines.map { agent("a3", machine = it).copy(name = "Build ".repeat(12)) }
            val fixture = PanelFixture().show(*agents.toTypedArray())
            for (record in agents) fixture.store.pin(record, true)
            val pins = fixture.model.state().groups.single().members
            assertEquals(machines.map { "a3@$it" }.toSet(), pins.map { it.tag }.toSet())
            fun pixels(row: AgentRow, width: Int, hover: Boolean): List<Int> {
                val image = BufferedImage(width, px(26), BufferedImage.TYPE_INT_RGB)
                renderer.hover = if (hover) row.key else null
                val cell = renderer.getListCellRendererComponent(list, row, 0, false, false)
                cell.setSize(width, image.height)
                val g = image.createGraphics()
                try { cell.paint(g) } finally { g.dispose() }
                val room = textEnd(width, true) - px(35) - px(18)
                return image.getRGB(px(35), 0, room, image.height, null, 0, room).toList()
            }
            for (width in listOf(180, 228, 300, 960)) for (hover in listOf(false, true)) {
                for (task in listOf("", "Run tests")) {
                    val sample = pins.map { pixels(it.copy(task = task), px(width), hover) }
                    assertTrue("width=$width hover=$hover task=$task", sample.distinct().size == agents.size)
                }
            }
        }
    }

    @Test fun `JB-12 every one pixel resize preserves the task origin within one pixel`() {
        val g = BufferedImage(2, 2, BufferedImage.TYPE_INT_ARGB).createGraphics()
        try {
            val fm = g.getFontMetrics(Font("Dialog", Font.PLAIN, 13))
            for (name in listOf("Sage", "Agent with a fairly long name in English", "请帮我检查所有长期未解决的问题记录")) {
                val natural = fm.stringWidth(name)
                val sample = ((380 downTo 180) + (181..380)).map { width ->
                    val room = nameSpace(textEnd(width, true) - px(35), natural)
                    assertTrue(fm.stringWidth(clipped(name, fm, room)) <= room)
                    px(35) + room + px(6)
                }
                assertTrue(sample.zipWithNext().all { (a, b) -> kotlin.math.abs(b - a) <= 1 })
                if (name == "Sage") assertEquals(1, sample.distinct().size)
            }
        } finally {
            g.dispose()
        }
    }

    @Test fun `JB-12 clipping keeps whole characters and stops only where the next one no longer fits`() {
        val family = listOf("👨", "👩", "👧", "👦").joinToString("\u200d")
        val g = BufferedImage(2, 2, BufferedImage.TYPE_INT_ARGB).createGraphics()
        try {
            val fm = g.getFontMetrics(Font("Dialog", Font.PLAIN, 13))
            val dots = fm.stringWidth("…")
            for (text in listOf("Fix $family, 🇨🇭 and 👍🏽 in the cafe\u0301", family.repeat(4), "请检查${family}和🇨🇭的结果", "Plain text")) {
                val chars = BreakIterator.getCharacterInstance().apply { setText(text) }
                val starts = generateSequence(0) { chars.next().takeIf { it != BreakIterator.DONE } }.map { text.substring(0, it) }
                val widths = starts.map { it to fm.stringWidth(it) }.toList()
                assertEquals(text, clipped(text, fm, fm.stringWidth(text)))
                for (room in dots until fm.stringWidth(text)) {
                    val shown = clipped(text, fm, room)
                    assertEquals(widths.last { it.second <= room - dots }.first.trimEnd() + "…", shown)
                    if (text.startsWith(family)) assertEquals("…", shown.replace(family, ""))
                }
            }
        } finally {
            g.dispose()
        }
    }

    @Test fun `JB-7 JB-12 fit measured header slots without flapping on a one pixel reversal`() {
        for (button in listOf(22, 26, 32)) for (count in 1..3) {
            val required = (count + 2) * button
            assertEquals(count, headerCapacity(required, button, count))
            var visible = count
            for (room in listOf(required - 1, required, required - 1, required + 1)) {
                visible = headerCapacity(room, button, visible)
                assertEquals(count - 1, visible)
            }
            assertEquals(count, headerCapacity(required + 2, button, visible))
        }
    }

    @Test fun `JB-7 the same five title buttons fit at 248 px in both IDEA densities`() {
        // IDEA 2026.3.1 at 1x. Both tool windows use 26 px buttons, even when the main toolbar uses 30.
        val button = headerButtonWidth()
        assertEquals(px(26), button)
        for (title in listOf(76, 83)) {
            val fixed = px(title + 32)
            assertEquals(3, headerCapacity(px(248) - fixed, button, 2))
            val threshold = px(if (title == 76) 238 else 245)
            assertEquals(3, headerCapacity(threshold - fixed, button, 3))
            assertEquals(2, headerCapacity(threshold - fixed - 1, button, 3))
            assertEquals(3, headerCapacity(threshold - fixed + 2, button, 2))
        }
    }

    @Test fun `JB-9 a translucent hover paints the same opaque one pixel gap around every dot`() {
        SwingUtilities.invokeAndWait {
            val list = JList<PanelRow>().apply {
                font = Font("Dialog", Font.PLAIN, 13)
                foreground = Color.WHITE
                background = Color(0x191a1c)
            }
            val renderer = PanelRenderer(words)
            val previous = UIManager.put("Tree.hoverBackground", Color(255, 255, 255, 16))
            try {
                for (member in section().members) {
                    val row = member.copy(icon = "codex")
                    renderer.hover = row.key
                    val cell = renderer.getListCellRendererComponent(list, row, 0, false, false)
                    cell.setSize(px(244), px(26))
                    val scale = 4
                    val image = BufferedImage(scale * cell.width, scale * cell.height, BufferedImage.TYPE_INT_RGB)
                    val g = image.createGraphics()
                    try {
                        g.scale(scale.toDouble(), scale.toDouble())
                        cell.paint(g)
                    } finally {
                        g.dispose()
                    }
                    val fill = image.getRGB(scale * px(8), scale * px(13))
                    assertNotEquals(list.background.rgb, fill)
                    val cx = scale * (px(22) + px(8) / 2)
                    val cy = scale * ((px(26) + px(16)) / 2 - px(7) + px(8) / 2)
                    assertNotEquals(fill, image.getRGB(cx, cy))
                    // Sample inside the ring, away from the two antialiased boundaries.
                    val radius = scale * px(8) / 2
                    for (x in -radius until radius) for (y in -radius until radius) {
                        val d = kotlin.math.hypot(x + 0.5, y + 0.5)
                        if (d in (radius - 2.5)..(radius - 1.5))
                            assertEquals(fill, image.getRGB(cx + x, cy + y))
                    }
                }
            } finally {
                UIManager.put("Tree.hoverBackground", previous)
            }
        }
    }

    @Test fun `JB-8 only the light changes when a task needs attention`() {
        SwingUtilities.invokeAndWait {
            val list = JList<PanelRow>()
            val renderer = PanelRenderer(words)
            val original = section().members.first()
            fun text(row: AgentRow): List<Int> {
                val cell = renderer.getListCellRendererComponent(list, row, 0, false, false)
                val image = BufferedImage(px(350), px(26), BufferedImage.TYPE_INT_RGB)
                cell.setSize(image.width, image.height)
                val g = image.createGraphics()
                try { cell.paint(g) } finally { g.dispose() }
                val x = px(35)
                return image.getRGB(x, 0, image.width - x, image.height, null, 0, image.width - x).toList()
            }
            for (task in listOf(original.task, "")) {
                val idle = original.copy(state = AgentState.IDLE, task = task)
                for (state in listOf(AgentState.WAITING, AgentState.ERROR)) {
                    val alert = idle.copy(state = state, detail = "Permission required")
                    assertTrue(text(idle) == text(alert))
                    assertTrue(text(alert) != text(alert.copy(task = "A new task")))
                }
            }
        }
    }

    @Test fun `JB-8 details choose the final side before showing and fit exactly at either boundary`() {
        assertEquals(130, detailY(99, 26, 70, 200, 5))
        assertEquals(25, detailY(100, 26, 70, 200, 5))
        assertEquals(0, detailY(75, 26, 70, 170, 5))
        assertEquals(105, detailY(74, 26, 70, 170, 5))
        assertEquals(694, detailY(807, 26, 108, 850, 5))
    }

    @Test fun `JB-97 only a scrolling details card leaves space for a bar that stays in view`() {
        SwingUtilities.invokeAndWait {
            for (track in listOf(0, px(14))) {
                val card = DetailFacts { track }
                val width = px(200)
                val inner = width - card.insets.left - card.insets.right
                for (n in listOf(1, 100, 1)) {
                    card.update(listOf(Detail("tag", "a1@machine".repeat(n), "Agent reference")), width)
                    assertEquals(width, card.popupSize.width)
                    assertEquals(n > 1, card.preferredSize.height > card.popupSize.height)
                    assertEquals(if (n > 1) inner - track else inner, card.getComponent(0).preferredSize.width)
                }
            }
        }
    }

    @Test fun `JB-72 clipped details reveal the icon and value without the accessible prefix`() {
        SwingUtilities.invokeAndWait {
            val card = DetailFacts()
            val session = "Session title ".repeat(5)
            val facts = listOf(Detail("talk", session, "Session: $session"),
                Detail("clock", "Started 12 minutes ago", "Started 12 minutes ago"),
                Detail("folder", "app", "Path: /long/path/app", "/long/path", "/long/path/app"))
            card.update(facts, px(99))
            fun fields(c: Component): List<JTextArea> = when (c) {
                is JTextArea -> listOf(c)
                is Container -> c.components.flatMap(::fields)
                else -> emptyList()
            }
            val values = fields(card)
            assertEquals(PathHint("talk", session), facts[0].hint(values[0].text, ""))
            assertEquals(PathHint("clock", facts[1].text), facts[1].hint(values[1].text, ""))
            assertEquals(PathHint("folder", facts[2].path), facts[2].hint(values[2].text, "…"))
            for (fact in facts) assertNull(fact.hint(fact.text, fact.context))
            assertEquals(facts.map { it.label }, values.map { it.accessibleContext.accessibleName })
            for (value in values) {
                assertNull(value.toolTipText)
                assertEquals(1, value.mouseListeners.filterIsInstance<PathHover>().size)
            }
        }
    }

    private fun text(component: Component): JTextArea? = when (component) {
        is JTextArea -> component
        is Container -> component.components.firstNotNullOfOrNull { text(it) }
        else -> null
    }

    @Test fun `JB-8 a time update keeps the address selection and card dimensions`() {
        SwingUtilities.invokeAndWait {
            val card = DetailFacts()
            val address = Detail("tag", "a1@local", "Agent reference")
            val clock = Detail("clock", "Started just now", "Time")
            card.update(listOf(address, clock), px(240))
            val size = card.popupSize
            val value = requireNotNull(text(card))
            value.selectAll()
            card.update(listOf(address, clock.copy(text = "Started 1 minute ago")), px(240))
            assertEquals(size, card.popupSize)
            assertSame(value, text(card))
            assertEquals(address.text, value.selectedText)
            card.update(listOf(address), px(240))
            assertTrue(card.popupSize.height < size.height)
        }
    }

    @Test fun `JB-13 a light row uses the theme inactive tree selection without losing the active agent`() {
        SwingUtilities.invokeAndWait {
            val list = JList<PanelRow>().apply { background = Color.WHITE }
            val renderer = PanelRenderer(words)
            val row = section().members.first()
            val theme = Color(0xe9eaee)
            val previous = UIManager.put("Tree.selectionInactiveBackground", theme)
            try {
                fun fill(): Int {
                    val cell = renderer.getListCellRendererComponent(list, row, 0, false, false)
                    cell.setSize(px(226), px(26))
                    val image = BufferedImage(cell.width, cell.height, BufferedImage.TYPE_INT_RGB)
                    val g = image.createGraphics()
                    try { cell.paint(g) } finally { g.dispose() }
                    return image.getRGB(px(8), px(13))
                }
                assertEquals(Color.WHITE.rgb, fill())
                renderer.hover = row.key
                assertEquals(theme.rgb, fill())
                renderer.activeId = row.key
                assertNotEquals(theme.rgb, fill())
            } finally {
                UIManager.put("Tree.selectionInactiveBackground", previous)
            }
        }
    }

    @Test fun `JB-13 JB-28 text fades smoothly before the action while the rest of the row stays sharp`() {
        val image = BufferedImage(px(140), px(28), BufferedImage.TYPE_INT_RGB)
        val g = image.createGraphics()
        try {
            g.color = Color.WHITE
            g.fillRect(0, 0, image.width, image.height)
            fadeForAction(g, px(98), px(120), px(2), px(24), Color.BLACK, px(13))
        } finally {
            g.dispose()
        }
        fun gray(x: Int, y: Int = px(14)) = image.getRGB(x, y) and 255
        assertEquals(255, gray(px(79)))
        val ramp = (px(80)..px(98)).map { gray(it) }
        assertTrue(ramp.zipWithNext().all { (a, b) -> a >= b })
        assertTrue(ramp.distinct().size >= 12)
        assertEquals(0, gray(px(99)))
        assertEquals(0, gray(px(110)))
        assertEquals(255, gray(px(110), 0))
        assertEquals(255, gray(px(120)))
    }

    @Test fun `JB-9 JB-13 JB-14 only the trailing text gives up space to visible row actions`() {
        SwingUtilities.invokeAndWait {
            val list = JList<PanelRow>().apply {
                font = Font("Dialog", Font.PLAIN, 13)
                foreground = Color.BLACK
                background = Color.WHITE
            }
            val renderer = PanelRenderer(words)
            val section = section()
            val head = section.heading.copy(name = "A long folder name that always needs clipping".repeat(3))
            val row = section.members.first().copy(task = "中英文 mixed summary 需要固定的截断位置 ".repeat(4))
            fun paint(item: PanelRow, width: Int): BufferedImage {
                val cell = renderer.getListCellRendererComponent(list, item, 0, false, false)
                cell.setSize(width, px(26))
                val image = BufferedImage(width, cell.height, BufferedImage.TYPE_INT_RGB)
                val g = image.createGraphics()
                try { cell.paint(g) } finally { g.dispose() }
                return image
            }
            for (width in listOf(px(218), px(290), px(380))) {
                fun bounds(image: BufferedImage): IntRange {
                    val xs = (0 until width).filter { image.getRGB(it, px(13)) != list.background.rgb }
                    return xs.first()..xs.last()
                }
                fun ink(image: BufferedImage, start: Int, end: Int): List<Int> {
                    val background = image.getRGB(px(8), px(13))
                    return (start until end).filter { x ->
                        // The rounded corners at the top and bottom are outside the text band.
                        (px(4) until image.height - px(4)).any { y -> image.getRGB(x, y) != background }
                    }
                }
                val end = textEnd(width, true)
                renderer.hover = null
                renderer.activeId = null
                val rest = textEnd(width, false)
                assertEquals(width - px(13), rest)
                val task = ink(paint(row, width), px(35), rest)
                val label = ink(paint(head, width), px(8), rest)
                assertTrue(task.last() >= end && label.last() >= end)
                val nameOnly = row.copy(name = "Long agent name ".repeat(6), tag = "", task = "")
                assertTrue(ink(paint(nameOnly, width), px(35), rest).last() >= end)
                renderer.hover = head.key
                val folder = paint(head, width)
                val expanded = ink(folder, px(8), end)
                val prefix = end - px(38)
                assertEquals(label.takeWhile { it < prefix }, expanded.takeWhile { it < prefix })
                assertTrue(expanded.last() < label.last())
                // JB-13. Only the button may change when crossing its edge within a folder.
                renderer.overButton = true
                val button = paint(head, width)
                val left = RowAction.PANEL.left(width)
                assertArrayEquals(folder.getRGB(0, 0, left, folder.height, null, 0, left),
                    button.getRGB(0, 0, left, button.height, null, 0, left))
                assertNotEquals(folder.getRGB(left + px(2), px(13)), button.getRGB(left + px(2), px(13)))
                renderer.overButton = false
                renderer.menu = head.key
                renderer.hover = row.key
                assertEquals(expanded, ink(paint(head, width), px(8), end))
                renderer.menu = null
                assertEquals(label, ink(paint(head, width), px(8), rest))
                renderer.hover = head.key
                val folded = head.copy(folded = true)
                assertEquals(label.takeWhile { it < prefix }, ink(paint(folded, width), px(8), prefix))
                // No dot or reserved gap on folded headings, including when the label is clipped.
                fun pixels(item: Heading) = paint(item, width).getRGB(0, 0, width, px(26), null, 0, width)
                for (title in listOf("demo", head.name)) {
                    val plain = folded.copy(name = title, alert = Alert.NONE)
                    for (alert in listOf(Alert.ATTENTION, Alert.ERROR))
                        assertArrayEquals(pixels(plain), pixels(plain.copy(alert = alert)))
                }
                renderer.hover = row.key
                val hover = paint(row, width)
                assertEquals(px(5) until width - px(5), bounds(folder))
                assertEquals(bounds(folder), bounds(hover))
                assertEquals(task.takeWhile { it < end - px(26) }, ink(hover, px(35), end - px(26)))
                assertTrue(ink(hover, end, RowAction.PANEL.left(width)).isEmpty())
                renderer.activeId = row.key
                renderer.hover = null
                val selected = paint(row, width)
                assertEquals(bounds(hover), bounds(selected))
                assertNotEquals(hover.getRGB(px(8), px(13)), selected.getRGB(px(8), px(13)))
                renderer.menu = row.key
                val menu = paint(row, width)
                for (x in 0 until end - px(26)) for (y in 0 until menu.height)
                    assertEquals(selected.getRGB(x, y), menu.getRGB(x, y))
                assertTrue(ink(selected, end, rest).isNotEmpty())
                renderer.menu = null
                renderer.hover = row.key
                assertArrayEquals(menu.getRGB(0, 0, end, menu.height, null, 0, end),
                    paint(row, width).getRGB(0, 0, end, menu.height, null, 0, end))
                renderer.hover = null
                renderer.menu = null
                // JB-13, JB-97. The entire target stays left of the strip that belongs to the scroll bar.
                assertEquals(width - px(32), end)
                val target = (0 until width).filter { RowAction.PANEL.hit(it, width) }
                assertEquals((end until width - px(8)).toList(), target)
                assertTrue(target.size >= px(24))
                assertTrue(target.containsAll((RowAction.PANEL.left(width) until RowAction.PANEL.left(width) + px(20)).toList()))
            }
        }
    }

    /** The panel without a window. [asked] lists what each gesture asked for. */
    private inner class Shown(activity: () -> Unit = {}) {
        val asked = mutableListOf<String>()
        var save: (Set<String>) -> Boolean = { true }
        val panel = Panel(Disposer.newDisposable(), words, WorkingLight(reduced = true), activity).apply {
            actions = object : PanelActions {
                override fun activate(row: AgentRow) { asked.add("open " + row.key) }
                override fun menu(row: PanelRow, anchor: Point) { asked.add("menu " + row.key) }
                override fun rename(row: AgentRow) { asked.add("rename " + row.key) }
                override fun closePicker() = Unit
                override fun showAll() = error("Show all")
                override fun saveFolded(keys: Set<String>) = save(keys)
                override fun execute(command: String, button: Component?) = error(command)
            }
            show(PanelFixture().show(*PanelModelTest.alerting()).model.state())
            list.setSize(px(300), px(160))
        }
        val list = panel.list
        val name = px(60)
        val more = RowAction.PANEL.left(list.width) + px(10)
        fun key(index: Int) = list.model.getElementAt(index).key

        fun mouse(id: Int, index: Int, x: Int, button: Int = MouseEvent.NOBUTTON, held: Int = 0, popup: Boolean = false) {
            val y = list.getCellBounds(index, index).centerY.toInt()
            list.dispatchEvent(MouseEvent(list, id, 0, held, x, y, 1, popup, button))
        }
        fun click(index: Int, x: Int, button: Int = MouseEvent.BUTTON1, held: Int = 0, popupOn: Int = 0) {
            for (id in listOf(MouseEvent.MOUSE_PRESSED, MouseEvent.MOUSE_RELEASED, MouseEvent.MOUSE_CLICKED)) {
                val down = if (id == MouseEvent.MOUSE_PRESSED) InputEvent.getMaskForButton(button) else 0
                mouse(id, index, x, button, held or down, popup = id == popupOn)
            }
        }
        fun press(key: String) {
            val stroke = KeyStroke.getKeyStroke(key)
            val menu = ActionUtil.getActions(list).filterIsInstance<MenuKeys>()
                .find { KeyboardShortcut(stroke, null) in it.shortcutSet.shortcuts }
            menu?.open?.invoke() ?: list.getActionForKeyStroke(stroke).actionPerformed(ActionEvent(list, 0, key))
        }
        fun picture(): List<Int> {
            val image = BufferedImage(list.width, list.height, BufferedImage.TYPE_INT_RGB)
            val g = image.createGraphics()
            try { list.paint(g) } finally { g.dispose() }
            return image.getRGB(0, 0, image.width, image.height, null, 0, image.width).toList()
        }
    }

    @Test fun `JB-97 the rows of a short and a long panel keep equal margins under a floating bar`() {
        SwingUtilities.invokeAndWait {
            for (always in listOf(false, true)) {
                val list = Shown().list
                val pane = JBScrollPane(list).apply {
                    border = null
                    setOverlappingScrollBar(true)
                    installListScrollBar(RowAction.PANEL, mac = true) { always }
                }
                // The IDE asks for this style while a mouse is connected.
                pane.verticalScrollBar.isOpaque = true
                // How much of the panel's width the rows leave free on their right. They always start at its left edge.
                fun free(spare: Int): Int {
                    pane.setSize(px(300), list.preferredSize.height + spare)
                    pane.doLayout()
                    pane.viewport.doLayout()
                    assertEquals(spare < 0, pane.verticalScrollBar.isVisible)
                    assertEquals(0, pane.viewport.x)
                    return pane.width - list.width
                }
                assertEquals(0, free(0))
                assertEquals(if (always) pane.verticalScrollBar.preferredSize.width else 0, free(-1))
                assertEquals(0, free(px(40)))
            }
        }
    }

    @Test fun `JB-97 More has the same gap above, below and beside it within the highlight`() {
        SwingUtilities.invokeAndWait {
            val view = Shown()
            view.mouse(MouseEvent.MOUSE_MOVED, 1, view.more)
            val row = view.list.getCellBounds(1, 1)
            val image = BufferedImage(view.list.width, view.list.height, BufferedImage.TYPE_INT_RGB)
            image.createGraphics().apply { view.list.paint(this); dispose() }
            val middle = row.y + row.height / 2
            val clear = view.more - px(8)
            val button = image.getRGB(clear, middle)
            val highlight = image.getRGB(clear, row.y + 1)
            assertNotEquals(highlight, button)
            fun gap(colors: List<Int>) = colors.dropWhile { it != highlight }.takeWhile { it == highlight }.size
            val above = gap((row.y until middle).map { image.getRGB(clear, it) })
            val below = gap((row.y + row.height - 1 downTo middle).map { image.getRGB(clear, it) })
            val beside = gap((view.list.width - 1 downTo view.more).map { image.getRGB(it, middle) })
            assertEquals(listOf(px(3), px(3), px(3)), listOf(above, below, beside))
        }
    }

    @Test fun `JB-5 a title that no row shows repaints nothing and still reaches the details`() {
        val rows = Rows()
        val repainted = mutableListOf<IntRange>()
        rows.addListDataListener(object : ListDataListener {
            override fun contentsChanged(event: ListDataEvent) { repainted.add(event.index0..event.index1) }
            override fun intervalAdded(event: ListDataEvent) = Unit
            override fun intervalRemoved(event: ListDataEvent) = Unit
        })
        val members = section().members
        rows.replace(members)
        val titled = members.map { it.copy(session = "Step 2") }
        rows.replace(titled)
        assertEquals(titled, rows.entries)
        assertEquals(emptyList<IntRange>(), repainted)
        // A fallback title is still visible while the light is yellow.
        val last = titled.lastIndex
        val alert = titled.dropLast(1) + titled.last().copy(state = AgentState.WAITING, offline = false)
        rows.replace(alert)
        rows.replace(alert.dropLast(1) + alert.last().copy(session = "Step 3", task = "Step 3"))
        assertEquals(List(2) { last..last }, repainted)
        rows.replace(alert.dropLast(1) + alert.last().copy(state = AgentState.IDLE, task = "Step 3"))
        rows.replace(alert.dropLast(1) + alert.last().copy(state = AgentState.IDLE, task = "Step 4"))
        assertEquals(List(4) { last..last }, repainted)
    }

    @Test fun `JB-54 accessible children expose folds and complete agent facts`() {
        SwingUtilities.invokeAndWait {
            val view = Shown()
            val agent = agent("a3", "/work/really long folder", "gpu").copy(
                name = "Atlas", cli = "claude", title = "Review", started = "2026-01-01T00:00:00Z")
            val fixture = PanelFixture().show(agent)
            fixture.store.pin(agent, true)
            val state = fixture.model.state()
            view.panel.show(state)
            val list = view.list.accessibleContext
            fun child(index: Int) = list.getAccessibleChild(index).accessibleContext
            val expanded = child(0).accessibleStateSet
            assertTrue(expanded.contains(AccessibleState.EXPANDABLE))
            assertTrue(expanded.contains(AccessibleState.EXPANDED))
            val row = state.groups.single().members.single()
            val name = child(1).accessibleName
            for (text in listOf("Atlas", "a3@gpu", "Pinned", "Claude Code", "Review", row.status(words)))
                assertTrue("$text in $name", text in name)
            val facts = child(1).accessibleDescription
            assertTrue(row.details(words).all { it.label in facts })
            assertTrue("Path: /work/really long folder" in facts)
            assertFalse(child(1).accessibleStateSet.contains(AccessibleState.EXPANDABLE))
            fixture.roster.update(agent.copy(state = AgentState.WAITING, message = "Confirm access"))
            view.panel.show(fixture.model.state())
            assertTrue("Confirm access" in child(1).accessibleName)
            assertFalse("Confirm access" in child(1).accessibleDescription)
            view.panel.show(state.copy(folded = setOf(Heading.PINNED)))
            assertTrue(child(0).accessibleStateSet.contains(AccessibleState.COLLAPSED))
            assertFalse(child(0).accessibleStateSet.contains(AccessibleState.EXPANDED))
        }
    }

    @Test fun `JB-55 only changes in status words produce a single accessibility event`() {
        SwingUtilities.invokeAndWait {
            val view = Shown()
            val spoken = mutableListOf<String>()
            view.list.accessibleContext.addPropertyChangeListener {
                if (it.propertyName == AccessibleContext.ACCESSIBLE_VISIBLE_DATA_PROPERTY && it.newValue is String)
                    spoken.add(it.newValue.toString())
            }
            val record = agent("a3").copy(name = "Atlas", state = AgentState.WAITING, message = "Review?")
            fun show(detail: String, name: String = record.name, started: String = record.started) =
                view.panel.show(PanelFixture().show(record.copy(message = detail, name = name, started = started)).model.state())
            show("Review?")
            show("Review?", "New name")
            assertTrue(spoken.isEmpty())
            show("Retry?")
            show("Retry?")
            view.picture()
            show("Another run?", started = "later")
            assertEquals(listOf("Atlas · Action required: Retry?"), spoken)
        }
    }

    @Test fun `JB-58 the task is quieter than the name where the row's surface leaves it readable`() {
        SwingUtilities.invokeAndWait {
            val list = JList<PanelRow>().apply {
                font = Font("Dialog", Font.PLAIN, 13)
                foreground = Color.BLACK
            }
            val renderer = PanelRenderer(words)
            val row = section().members.first().copy(name = "A", tag = "", task = "MMMMMM",
                state = AgentState.IDLE, offline = false)
            val keys = listOf("Tree.selectionBackground", "Tree.selectionForeground")
            val theme = keys.map(UIManager::get)
            // Whether the task has the color of the name on a row with this surface.
            fun loud(surface: Color, active: Boolean): Boolean {
                list.background = surface
                UIManager.put(keys[0], surface)
                UIManager.put(keys[1], list.foreground)
                renderer.activeId = if (active) row.key else null
                val cell = renderer.getListCellRendererComponent(list, row, 0, active, false)
                val image = BufferedImage(px(260), px(26), BufferedImage.TYPE_INT_RGB)
                cell.setSize(image.width, image.height)
                val g = image.createGraphics()
                try { cell.paint(g) } finally { g.dispose() }
                return list.foreground.rgb in image.getRGB(px(60), 0, px(52), image.height, null, 0, px(52))
            }
            try {
                assertEquals(listOf(false, true), listOf(Color.WHITE, Color(0xbcbcbc)).map { loud(it, false) })
                assertEquals(listOf(false, true), listOf(Color(0xd4e2ff), Color(0x7a7a7a)).map { loud(it, true) })
            } finally {
                keys.zip(theme).forEach { (key, value) -> UIManager.put(key, value) }
            }
        }
    }

    @Test fun `JB-50 a refresh during a row popup keeps the keyboard on its original agent`() {
        SwingUtilities.invokeAndWait {
            val view = Shown()
            val active = view.key(1)
            val target = view.key(2)
            val state = view.panel.state
            val section = state.groups.single()
            val reordered = state.copy(groups = listOf(section.copy(members = section.members.drop(1) + section.members.first())))
            view.panel.highlight(active)
            view.panel.show(state)
            assertEquals(active, view.list.selectedValue.key)

            view.list.selectedIndex = 2
            view.press("shift F10")
            view.panel.show(reordered)
            assertEquals(target, view.list.selectedValue.key)
            val close = view.panel.hold(target)
            view.panel.menuClosed()
            view.panel.show(state)
            assertEquals(target, view.list.selectedValue.key)
            close()
            view.press("ENTER")
            assertEquals(listOf("menu $target", "open $target"), view.asked)

            view.press("F2")
            val dismiss = view.panel.hold(target)
            view.panel.show(reordered)
            dismiss()
            view.press("ENTER")
            assertEquals(listOf("rename $target", "open $target"), view.asked.takeLast(2))
        }
    }

    @Test fun `JB-5 mouse and keyboard folds survive reload without dropping absent keys or showing a failed save`() {
        SwingUtilities.invokeAndWait {
            val first = Shown()
            val records = PanelModelTest.alerting()
            val fixture = PanelFixture().show(*records)
            fixture.store.pin(records.first(), true)
            fixture.store.saveFolded(setOf("absent"))
            first.panel.show(fixture.model.state())
            first.save = { fixture.store.saveFolded(it); true }
            first.click(0, first.name)
            assertTrue((first.list.model.getElementAt(0) as Heading).folded)
            first.list.selectedIndex = 1
            first.press("LEFT")
            val folded = first.panel.state.folded
            assertEquals(3, folded.size)
            assertTrue("absent" in folded && Heading.PINNED in folded)
            val reopened = PanelFixture(storage = fixture.storage).show(*records)
            val view = Shown()
            view.panel.show(reopened.model.state())
            assertEquals(2, view.list.model.size)
            assertEquals(folded, view.panel.state.folded)
            view.save = { false }
            view.list.selectedIndex = 0
            view.press("RIGHT")
            assertEquals(2, view.list.model.size)
            assertEquals(folded, view.panel.state.folded)
            view.save = { reopened.store.saveFolded(it); true }
            view.press("RIGHT")
            assertEquals(3, view.list.model.size)
            assertEquals(folded - Heading.PINNED, reopened.store.folded)
        }
    }

    @Test fun `JB-37 pending commands expire even when a delayed timer loses the race with the snapshot`() {
        var now = 0L
        val wait = CommandWait { now }
        wait.replace("filter")
        now = 29_999_999_999L
        wait.replace("newAgent")
        now += 29_999_999_999L
        assertEquals("newAgent", wait.take())
        assertNull(wait.take())
        wait.replace("resumeAgent")
        now += 30_000_000_000L
        assertTrue(wait.expired)
        assertNull(wait.take())
        assertNull(wait.take())
    }

    @Test fun `JB-85 only the first empty panel action uses the primary button style`() {
        SwingUtilities.invokeAndWait {
            val view = Shown()
            val root = JRootPane()
            val existing = JButton("Existing")
            root.defaultButton = existing
            root.contentPane.add(view.panel.component)
            fun buttons(c: Component): List<JButton> = when {
                !c.isVisible -> emptyList()
                c is JButton -> listOf(c)
                c is Container -> c.components.flatMap(::buttons)
                else -> emptyList()
            }
            val empty = PanelFixture().show().model.state()
            for (hidden in listOf(0, 1, 3, 0)) {
                view.panel.show(empty.copy(hidden = hidden))
                val actions = buttons(view.panel.component)
                assertEquals(if (hidden == 0) listOf("New Agent", "Resume Agent") else listOf("Show All Agents", "New Agent"),
                    actions.map { it.text })
                assertEquals(listOf(true, false), actions.map { it.isDefaultButton })
                assertSame(existing, root.defaultButton)
            }
        }
    }

    @Test fun `JB-37 connection feedback replaces blank space and then shares the panel with cached rows`() {
        SwingUtilities.invokeAndWait {
            fun message(c: Component): String? = when {
                !c.isVisible -> null
                c is JTextArea -> c.text
                c is Container -> c.components.firstNotNullOfOrNull(::message)
                else -> null
            }
            fun buttons(c: Component): Int = when {
                !c.isVisible -> 0
                c is javax.swing.JButton -> 1
                c is Container -> c.components.sumOf(::buttons)
                else -> 0
            }
            val parent = Disposer.newDisposable()
            val panel = Panel(parent, words, WorkingLight(reduced = true))
            val fixture = PanelFixture()
            assertEquals("Connecting…", message(panel.component))
            assertEquals(0, buttons(panel.component))
            panel.waitFor("filter")
            panel.waitFor("newAgent")
            assertEquals("New Agent · Connecting…", message(panel.component))
            fixture.roster.disconnected("Permission denied")
            panel.show(fixture.model.state())
            assertEquals("New Agent · Connecting…\nError: Permission denied", message(panel.component))
            assertEquals("newAgent", panel.takeWaiting())
            assertNull(panel.takeWaiting())
            panel.show(fixture.show().model.state())
            assertEquals(2, buttons(panel.component))
            panel.show(fixture.show(*PanelModelTest.alerting()).model.state())
            assertNull(message(panel.component))
            val count = panel.list.model.size
            fixture.roster.disconnected("")
            panel.show(fixture.model.state())
            assertEquals(count, panel.list.model.size)
            assertEquals("Reconnecting…", message(panel.component))
            panel.waitFor("filter")
            Disposer.dispose(parent)
            assertNull(panel.takeWaiting())
        }
    }

    @Test fun `JB-5 JB-13 refreshing the UI restores scaled row height around More`() {
        SwingUtilities.invokeAndWait {
            val list = Shown().list
            assertEquals(px(26), list.fixedCellHeight)
            list.fixedCellHeight = px(20)
            list.updateUI()
            assertEquals(px(26), list.fixedCellHeight)
            assertEquals(px(26), list.getCellBounds(1, 1).height)
        }
    }

    @Test fun `JB-6 JB-23 Pinned offers only Stop and Unpin Agents`() {
        SwingUtilities.invokeAndWait {
            var stops = 0
            val menu = groupMenu(words, pinned = true, stop = { stops++ }) { error("No folder choices") }
            assertEquals("Stop and Unpin Agents", menu.single().title)
            assertFalse(menu.single().separator)
            assertEquals(0, stops)
            menu.single().run()
            assertEquals(1, stops)
            val pin = agent("a")
            val fixture = PanelFixture().show(pin)
            fixture.store.pin(pin, true)
            val state = fixture.model.state()
            for (folded in listOf(emptySet(), setOf(Heading.PINNED))) {
                val view = Shown()
                view.panel.show(state.copy(folded = folded))
                assertEquals("Pinned", state.groups.single().heading.title(words))
                view.click(0, view.more)
                view.list.selectedIndex = 0
                view.press("shift F10")
                assertEquals(listOf("menu pinned", "menu pinned"), view.asked)
                assertEquals(if (folded.isEmpty()) 2 else 1, view.list.model.size)
            }
        }
    }

    @Test fun `JB-23 only More and the keyboard open a menu while a right click or macOS Ctrl-click does nothing`() {
        SwingUtilities.invokeAndWait {
            val view = Shown()
            val size = view.list.model.size
            view.mouse(MouseEvent.MOUSE_MOVED, 2, view.name)
            val before = view.picture()
            val current = view.list.selectedIndex
            for (index in 0 until size) for (x in listOf(view.name, view.more)) {
                // macOS and Linux ask for a menu on the press, Windows on the release.
                view.click(index, x, MouseEvent.BUTTON3, popupOn = MouseEvent.MOUSE_PRESSED)
                view.click(index, x, MouseEvent.BUTTON3, popupOn = MouseEvent.MOUSE_RELEASED)
                view.click(index, x, held = InputEvent.CTRL_DOWN_MASK, popupOn = MouseEvent.MOUSE_PRESSED)
                if (SystemInfo.isMac) view.click(index, x, held = InputEvent.CTRL_DOWN_MASK)
                view.click(index, x, MouseEvent.BUTTON2)
            }
            assertEquals(emptyList<String>(), view.asked)
            assertEquals(size to current, view.list.model.size to view.list.selectedIndex)
            assertTrue(before == view.picture())
            // A right click in the middle of a left one leaves that one alone too.
            view.mouse(MouseEvent.MOUSE_PRESSED, 1, view.name, MouseEvent.BUTTON1, InputEvent.BUTTON1_DOWN_MASK)
            view.click(1, view.name, MouseEvent.BUTTON3, InputEvent.BUTTON1_DOWN_MASK, MouseEvent.MOUSE_PRESSED)
            assertEquals(emptyList<String>(), view.asked)
            view.mouse(MouseEvent.MOUSE_RELEASED, 1, view.name, MouseEvent.BUTTON1)
            view.click(1, view.more)
            view.click(0, view.more)
            view.list.selectedIndex = 1
            for (key in listOf("shift F10", "CONTEXT_MENU", "F2")) view.press(key)
            val (folder, agent) = view.key(0) to view.key(1)
            assertEquals(listOf("open $agent", "menu $agent", "menu $folder", "menu $agent", "menu $agent", "rename $agent"), view.asked)
            view.click(0, view.name)
            assertEquals(1, view.list.model.size)
        }
    }

    @Test fun `JB-24 the stripe follows a pending tab and never drops during a row menu handoff`() {
        SwingUtilities.invokeAndWait {
            val changes = mutableListOf<Boolean>()
            lateinit var view: Shown
            view = Shown { changes.add(view.panel.hasActiveRow) }
            view.mouse(MouseEvent.MOUSE_MOVED, 1, view.name)
            view.click(1, view.more, MouseEvent.BUTTON3)
            assertTrue(changes.isEmpty())
            view.panel.highlight(view.key(1))
            assertEquals(listOf(true), changes)
            view.panel.highlight(null)
            assertFalse(changes.last())
            changes.clear()
            view.click(1, view.more)
            assertEquals(listOf(true), changes)
            val close = view.panel.hold(view.key(1))
            view.panel.menuClosed()
            assertTrue(changes.all { it })
            close()
            assertFalse(changes.last())
        }
    }

    @Test fun `JB-13 a row keeps its highlight from the menu until the popup that follows it closes`() {
        SwingUtilities.invokeAndWait {
            val view = Shown()
            val plain = view.picture()
            fun pointAt(index: Int) = view.mouse(MouseEvent.MOUSE_MOVED, index, view.name)
            pointAt(1)
            val row = view.picture()
            pointAt(3)
            val other = view.picture()
            assertEquals(3, setOf(plain, row, other).size)
            // Opened by a key. The pointer rests on another row and gets nothing it did not have.
            val released = view.panel.hold(view.key(1))
            assertTrue(row == view.picture())
            released()
            assertTrue(other == view.picture())
            // Opened by the pointer. The menu closes first, and a late release cannot end the next popup.
            view.click(1, view.more)
            val release = view.panel.hold(view.key(1))
            view.panel.menuClosed()
            pointAt(3)
            assertTrue(row == view.picture())
            view.panel.hold(view.key(3))
            release()
            assertTrue(other == view.picture())
            view.panel.hold(view.key(1))()
            assertTrue(plain == view.picture())
        }
    }
}
