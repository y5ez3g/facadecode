package facade.ide

import com.intellij.ide.AppLifecycleListener
import com.intellij.ide.DataManager
import com.intellij.ide.util.PropertiesComponent
import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.fileEditor.impl.FileEditorManagerImpl
import com.intellij.openapi.options.ShowSettingsUtil
import com.intellij.openapi.options.advanced.AdvancedSettings
import com.intellij.openapi.options.ex.Settings
import com.intellij.openapi.ui.DialogWrapper
import com.intellij.openapi.vfs.LocalFileSystem
import com.intellij.openapi.vfs.VirtualFile
import com.intellij.openapi.wm.WindowManager
import com.intellij.util.ui.UIUtil
import com.jetbrains.jsonSchema.ide.JsonSchemaService
import facade.FacadeSettings
import facade.framework.AgentRecord
import facade.framework.DaemonCalls
import facade.framework.Folder
import facade.framework.Size
import facade.framework.StartRequest
import facade.framework.TerminalView
import facade.framework.rows
import facade.framework.text
import facade.panel.model.AgentRow
import facade.ide.Service.now
import facade.launch.MachineRow
import facade.launch.Machines
import facade.launch.machineRows
import java.awt.event.WindowEvent
import java.nio.file.Files
import java.nio.file.Path
import java.util.concurrent.CompletableFuture
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.TimeUnit
import javax.swing.JButton
import javax.swing.JCheckBox
import javax.swing.JComponent
import javax.swing.JDialog
import javax.swing.SwingConstants
import javax.swing.SwingUtilities
import javax.swing.text.JTextComponent

/**
 * JB-43. What a person does with the plugin, through a real IDE, the real Facade Framework and a fake CLI. The
 * journeys of a part run in order in one project. A part ends by quitting the IDE, and ide-test.mjs then checks
 * from outside what still runs.
 */
internal object Journeys {
    private val window get() = Window.current
    private fun journey(title: String, run: () -> Unit) = title to run

    /** The parts, by the names that ide-test.mjs uses. */
    val parts: Map<String, List<Pair<String, () -> Unit>>> = mapOf(
        "interaction" to listOf(
            journey("JB-82 replacing Filter or clicking outside discards the draft", Interactions::discardFilter),
            journey("JB-128 Tab reaches Location and Escape backs out one level at a time", Interactions::back),
            journey("JB-102 the keyboard starts an agent in a new worktree", Interactions::worktree),
            journey("JB-18 JB-34 an open Location list stays while another client adds a worktree, which Auto then shows", ::newcomer),
            journey("JB-126 closing Details returns focus to the same panel row", Interactions::details),
            journey("JB-117 Enter keeps a saved machine connection", {
                addMachine()
                Interactions.removal()
            }),
            journey("JB-127 cancelling an edit leaves Facade home and the settings file alone", Interactions::settings),
        ),
        "first" to listOf(
            journey("JB-30 a trusted project connects without showing the panel", ::connects),
            journey("JB-33 an agent starts in the environment of the IDE and opens its tab", ::environment),
            journey("JB-14 a tab that opens by itself leaves the front to the agent that was asked for", ::asked),
            journey("JB-14 JB-89 closing a tab or choosing another agent takes effect even while the tab is opening", ::opening),
            journey("JB-41 a tab takes the size of a smaller view and fills the editor again after it", ::smallerView),
            journey("JB-33 a tab and a waiting action continue after the service was lost", ::lostService),
            journey("JB-41 opening a tab leaves the size of the agent's other views alone", ::otherViews),
            journey("JB-41 changing the height keeps every line of the history once", ::height),
            journey("JB-14 a row finds its tab in any split or window, and it closes there with its agent", ::splits),
            journey("JB-35 a crash is told once, with its code and its last output", ::crash),
            journey("JB-32 Pins of agents with and without a session are saved", ::pins),
        ),
        "again" to listOf(
            journey("JB-32 both Pins return as pinned tabs without showing the panel", ::pinsReturn),
            journey("JB-34 facade.json is checked with its schema", ::schema),
            journey("JB-25 the Settings page opens facade.json and asks before it applies other changes", ::settings),
            journey("JB-31 restarting the IDE keeps every agent running", ::restart),
            journey("JB-31 a person can keep every agent running", ::keepAll),
            journey("JB-31 closing the project stops its agents and no other, and their Pins return", ::closing),
            journey("JB-31 an agent that is still being started stops with its project", ::startWhileClosing),
            journey("JB-32 Pins return while their last runs are still ending", ::reopenAtOnce),
        ),
        "remote" to listOf(
            journey("JB-28 a machine added in a tab of the IDE is known at once", ::addMachine),
            journey("JB-33 an agent on another machine opens its tab without this computer's environment", ::remoteAgent),
            journey("JB-33 its tab follows it again by itself after a short and a long loss", ::remoteLoss),
            journey("JB-28 a removed machine is no longer saved", ::removeMachine),
        ),
        "upgrade" to listOf(
            journey("JB-30 the plugin upgrades an older service, whose agent keeps running and opens in a tab", ::olderAgent),
            journey("JB-30 a new agent starts beside it", ::newerAgent),
        ),
        // Not a journey but a measurement, by hand only.
        "scale" to listOf(journey("JB-5 the panel shows many agents", Scale::warmUp)) +
            listOf(50, 100, 200, 300).map { count -> journey("JB-5 the panel with $count agents") { Scale.row(count) } },
    )

    private fun connects() {
        window.awaitService()
        assertEquals("the panel shows", false, edt { window.tool.isVisible })
        assertEquals("the launchers are in the Facade home", true, Files.isExecutable(home.resolve("framework/bin/facade")))
    }

    private fun recorded(agent: String, file: String = "events") = run.resolve("$file.received.#$agent")
    private fun reaches(name: String, file: String = "events") {
        val agent = window.agent(name).ref.agent
        window.type(name, "still here\r")
        awaitTrue("typing reaches $name", 10) { recorded(agent, file).let { Files.exists(it) && "still here" in Files.readString(it) } }
    }

    /** Whether a tab comes to show exactly the screen that the service holds. */
    private fun showsAgentsScreen(name: String) {
        fun lines(text: String) = text.lines().map(String::trimEnd).dropWhile(String::isEmpty).dropLastWhile(String::isEmpty)
        val rows = edt { requireNotNull(window.buffer(name)).height }
        val target = Service.target(window.agent(name).ref).apply { addProperty("lines", rows) }
        Service.use { link, _ ->
            var held = emptyList<String>()
            awaitTrue("the tab shows the screen of $name", 8, { "\n$held\n${lines(window.text(name))}" }) {
                // The service marks styled text with braces.
                held = lines(link.now("agent.screen", target).text("text").replace("{{", "").replace("}}", ""))
                held == lines(window.text(name))
            }
        }
    }

    private fun environment() {
        val outside = Files.createDirectories(run.resolve("other"))
        Service.use { link, local ->
            DaemonCalls(link, local).start(StartRequest(Folder(local, outside.toString()), "claude", "Outside", "", "outside")).get()
        }
        window.start("Nova")
        window.awaitTab("Nova")
        val environment = Files.readAllLines(run.resolve("environment.${window.agent("Nova").ref.agent}"))
        assertEquals("a variable of the IDE", true, "FACADE_IT_MARK=from the IDE" in environment)
        assertEquals("the terminal that started the IDE", null, environment.find { it.startsWith("TERM_PROGRAM=") })
        fills("Nova")
        showsAgentsScreen("Nova")
    }

    /** Closes every tab and leaves only this file, or nothing, in front. */
    private fun leave(file: VirtualFile?) {
        val editors = window.editors
        write {
            editors.openFiles.forEach(editors::closeFile)
            if (file != null) editors.openFile(file, true)
        }
        awaitTrue("no agent is in front") { editors.selectedFiles.firstOrNull() == file && window.roster.selected == null }
    }
    private fun awaitFront(agent: AgentRecord) {
        fun front() = window.editors.selectedFiles.map { it.name }
        awaitTrue("the agent that was asked for is in front", 10, ::front) {
            front() == listOf(agent.display) && window.roster.selected == agent.key
        }
    }
    private fun notes() =
        requireNotNull(LocalFileSystem.getInstance().refreshAndFindFileByNioFile(folder.resolve("Notes.txt")))

    private fun asked() {
        val (other, nova) = window.agent("Outside") to window.agent("Nova")
        val notes = notes()
        // The IDE can report the tab before it is behind the file, or only after that.
        repeat(3) {
            leave(notes)
            val show = edt { window.tabs.claim() }
            val seen = write { window.tabs.reopen(other); window.editors.selectedFiles.firstOrNull() to window.roster.selected }
            assertEquals("the file stays in front and no row is lit", notes to null, seen)
            write { show(nova) }
            awaitFront(nova)

            // The person opens a file meanwhile, and the tab that was in front closes.
            leave(null)
            write { window.tabs.claim()(other) }
            val late = edt { window.tabs.claim() }
            write {
                window.editors.openFile(notes, true)
                window.editors.closeFile(requireNotNull(window.file("Outside")))
            }
            awaitTrue("the IDE reports the file") { window.roster.selected == null }
            write { late(nova) }
            val last = edt { window.editors.selectedFiles.firstOrNull() to (window.file("Nova") != null) }
            assertEquals("the file that was opened last stays in front of the agent's tab", notes to true, last)
        }
        var show = edt { window.tabs.claim() }
        leave(null)
        write { window.tabs.reopen(other) }
        awaitTrue("the only tab is in front") { window.roster.selected == other.key }
        write { show(nova) }
        awaitFront(nova)
        // A tab closes meanwhile, and the IDE brings the file behind it to the front.
        leave(notes)
        write { window.tabs.claim()(other) }
        show = edt { window.tabs.claim() }
        write { window.editors.closeFile(requireNotNull(window.file("Outside"))) }
        awaitTrue("the file is in front again") {
            window.editors.selectedFiles.firstOrNull() == notes && window.roster.selected == null
        }
        write { show(nova) }
        awaitFront(nova)
    }

    // The IDE handles other events before it is done opening a tab. On a busy machine that takes seconds.
    private fun opening() {
        val (other, nova) = window.agent("Outside") to window.agent("Nova")
        val editors = window.editors
        fun opens(show: (AgentRecord) -> Unit, meanwhile: () -> Unit) = write {
            ApplicationManager.getApplication().invokeLater(meanwhile)
            show(other)
        }
        val notes = notes()
        leave(notes)
        opens(window.tabs::reopen) { window.tabs.reveal(other.run) }
        awaitFront(other)
        leave(notes)
        val first = edt { window.tabs.claim() }
        opens(window.tabs::reopen) { editors.closeFile(notes) }
        write { first(nova) }
        awaitFront(nova)
        assertEquals("a file that was closed meanwhile is open", false, edt { editors.isFileOpen(notes) })
        leave(null)
        opens(edt { window.tabs.claim() }) { editors.openFiles.forEach(editors::closeFile) }
        awaitTrue("no agent is in front") { window.roster.selected == null }
        val next = CompletableFuture<(AgentRecord) -> Unit>()
        opens(edt { window.tabs.claim() }) { next.complete(window.tabs.claim()) }
        val show = next.get(10, TimeUnit.SECONDS)
        write { show(nova) }
        awaitFront(nova)
        write { editors.closeFile(requireNotNull(window.file("Outside"))) }
        window.awaitTab("Nova")
        fills("Nova")
    }

    private fun newcomer() {
        Interactions.openLocations {
            Service.use { link, local ->
                DaemonCalls(link, local).start(StartRequest(Folder(local, folder.toString()), "claude", "Newcomer", "elsewhere", "newcomer")).get()
            }
            val agent = window.agent("Newcomer")
            check(agent.folder.path != folder.toString()) { agent.folder }
            awaitTrue("the new worktree belongs to the project") { window.catalog.inProject(agent.folder) }
            agent.folder
        }
        val run = window.agent("Newcomer").run
        awaitTrue("the panel shows its row") { window.panel.state.rows().any { it is AgentRow && it.run == run } }
    }

    /** Another view of an agent, which records its first screen and each size that the service draws for it. */
    private class View(private val sizes: MutableList<Size> = CopyOnWriteArrayList()) : TerminalView, List<Size> by sizes {
        val first = CompletableFuture<String>()
        override fun attached(watch: Long, size: Size, screen: ByteArray) { first.complete(String(screen)) }
        override fun redrawn(size: Size, screen: ByteArray) { sizes.add(size) }
        override fun output(bytes: ByteArray) = Unit
        override fun ended() = Unit
        override fun failed() = Unit
    }

    private fun resizeFrame(width: Int, height: Int) {
        write {
            val frame = requireNotNull(WindowManager.getInstance().getFrame(window.project))
            frame.setSize(frame.width + width, frame.height + height)
            frame.validate()
        }
        Thread.sleep(600)
    }

    private fun fills(name: String) = awaitTrue("the terminal of $name fills its tab", 8,
        { window.size(name) to window.room(name) }) { window.size(name).let { it != null && it == window.room(name) } }

    private fun smallerView() {
        val full = requireNotNull(edt { window.size("Nova") })
        // The editor keeps more room than this in the smaller IDE window too, whatever the screen.
        val small = Size(full.columns / 2, full.rows / 2)
        Service.use { link, local ->
            DaemonCalls(link, local).attach(window.agent("Nova").ref, "Small", small, View())
            awaitTrue("the tab takes the smaller size", 8, { window.size("Nova") }) { window.size("Nova") == small }
            resizeFrame(-90, -60)
            assertEquals("the size after only the IDE window changed", small, edt { window.size("Nova") })
            showsAgentsScreen("Nova")
        }
        fills("Nova")
        check(edt { window.size("Nova") } !in listOf(small, full))
        showsAgentsScreen("Nova")
    }

    private fun lostService() {
        val nova = window.agent("Nova").run
        val service = ProcessHandle.of(Service.pid()).orElseThrow()
        // Never end a service that is not this run's own.
        val program = service.info().command().orElse("")
        check(program.startsWith("$run/")) { "Not this run's service: $program" }
        service.destroy()
        window.awaitNote("Nova")
        write { window.workspace.rename(nova, "Nova Two") }
        window.awaitTab("Nova Two")
        showsAgentsScreen("Nova Two")
        reaches("Nova Two")
    }

    private fun otherViews() {
        val outside = window.agent("Outside")
        // Just smaller than the editor. Any smaller size on the tab's way to its own would reach this view.
        val size = requireNotNull(edt { window.size("Nova Two") }).let { Size(it.columns - 1, it.rows - 1) }
        Service.use { link, local ->
            val big = View()
            DaemonCalls(link, local).attach(outside.ref, "Big", size, big)
            big.first.get(20, TimeUnit.SECONDS)
            write { window.tabs.reveal(outside.run) }
            window.awaitTab("Outside")
            Thread.sleep(1200)
            assertEquals("the sizes that the other view was drawn for", emptyList<Size>(), big.toList())
            assertEquals("the size of the tab", size, edt { window.size("Outside") })
        }
    }

    private fun height() {
        // While this file exists, the fake CLI first prints 200 numbered lines.
        val lines = Files.writeString(run.resolve("lines"), "")
        window.start("Tall")
        window.awaitTab("Tall")
        Files.delete(lines)
        Thread.sleep(600)
        val numbers = Regex("""line \d{3}""")
        fun shown(): List<String> {
            val buffer = requireNotNull(window.buffer("Tall"))
            return (-buffer.historyLinesCount until buffer.height).map { buffer.getLine(it).text.trim() }.filter(numbers::containsMatchIn)
        }
        // What a new tab of this size would get. The fake CLI erases the lines that are on its screen when it draws again.
        fun held() = Service.use { link, local ->
            val view = View()
            DaemonCalls(link, local).attach(window.agent("Tall").ref, "New", requireNotNull(edt { window.size("Tall") }), view)
            numbers.findAll(view.first.get(20, TimeUnit.SECONDS)).map { it.value }.toList()
        }
        fun keepsHistory() {
            val held = held()
            check(held.size > 100) { "Only ${held.size} lines of history" }
            assertEquals("the service's history", (1..held.size).map { "line %03d".format(it) }, held)
            awaitTrue("the tab has the service's history", 8, { "${shown()}, not $held" }) { shown() == held }
        }
        keepsHistory()
        val full = requireNotNull(edt { window.size("Tall") })
        repeat(3) {
            resizeFrame(0, -220)
            awaitTrue("the terminal has fewer rows", 10, { window.size("Tall") }) {
                window.size("Tall")?.let { it.columns == full.columns && it.rows < full.rows } == true
            }
            resizeFrame(0, 220)
            awaitTrue("the terminal has its rows again", 10, { window.size("Tall") }) { window.size("Tall") == full }
        }
        keepsHistory()
        showsAgentsScreen("Tall")
    }

    private fun splits() {
        val editors = window.editors
        val tall = window.agent("Tall").run
        val tab: VirtualFile = requireNotNull(edt { window.file("Tall") })
        fun places() = editors.windows.count { it.isFileOpen(tab) }
        val notes = notes()
        write { editors.openFile(notes, true) }
        write { editors.createSplitter(SwingConstants.VERTICAL, editors.currentWindow) }
        awaitTrue("a second split") { editors.windows.size == 2 }
        write { window.tabs.reveal(tall) }
        awaitTrue("the row selects its tab in the other split") { places() == 1 && editors.currentWindow?.selectedFile == tab }

        val split = requireNotNull(edt { editors.currentWindow })
        write { (editors as FileEditorManagerImpl).openFileInNewWindow(tab) }
        awaitTrue("the tab has a window of its own") { places() == 2 }
        write { editors.closeFile(tab, split) }
        write { editors.windows.first { !it.isFileOpen(tab) }.setAsCurrentWindow(true) }
        assertEquals("the places of the tab", 1, edt(job = ::places))
        write { window.workspace.stop(tall) }
        awaitTrue("the tab closes with its agent", 10) { places() == 0 }
        write { editors.unsplitAllWindow() }
        write { window.file("Outside")?.let(editors::closeFile) }
    }

    private fun crash() {
        window.start("Echo")
        window.awaitTab("Echo")
        Files.writeString(run.resolve("events.quirks.#${window.agent("Echo").ref.agent}"), """{"exit":3}""")
        val (title, reason) = window.answer("View Output")
        assertEquals("the title names the agent", "Echo ended unexpectedly", title)
        assertEquals("the body gives the code", "Exit code 3", reason)
        val output = await("View Output opens") { window.editors.openFiles.find { it.name == "Echo · Output" } }
        assertEquals("the output can be changed", false, output.isWritable)
        assertEquals("the last screen", true, "fake agent ready" in String(output.contentsToByteArray()))
        assertEquals("its tab", null, edt { window.file("Echo") })
    }

    private fun pins() {
        // While this file exists, the fake CLI has no session.
        val sessionless = Files.writeString(run.resolve("events.sessionless"), "")
        window.start("Blank")
        window.awaitTab("Blank")
        awaitTrue("Nova Two has a session", 10) { window.roster.all.single { it.display == "Nova Two" }.session.isNotEmpty() }
        for (agent in pinned.map(window::agent)) write { window.workspace.pin(agent.run, true) }
        Files.deleteIfExists(sessionless)
        assertEquals("the agents that run as the IDE quits", setOf("Outside", "Nova Two", "Blank"), Service.running().keys)
    }

    private val pinned = listOf("Nova Two", "Blank")
    private fun awaitPins() = pinned.forEach { window.awaitTab(it, 40) }

    private fun pinsReturn() {
        awaitPins()
        awaitTrue("both tabs are pinned") {
            pinned.all { name -> window.file(name)?.let { tab -> window.editors.windows.any { it.isFilePinned(tab) } } == true }
        }
        assertEquals("the panel shows", false, edt { window.tool.isVisible })
    }

    private fun schema() {
        val settings = requireNotNull(LocalFileSystem.getInstance().refreshAndFindFileByNioFile(home.resolve("facade.json")))
        val schemas = await("a schema for facade.json") {
            JsonSchemaService.Impl.get(window.project).getSchemaFilesForFile(settings).takeIf { it.isNotEmpty() }
        }
        assertEquals("the schema", listOf("facade.json"), schemas.map { it.name })
    }

    private fun dialogs() = java.awt.Window.getWindows().filterIsInstance<JDialog>().filter { it.isShowing }
    private inline fun <reified T : JComponent> JDialog.showing() = UIUtil.findComponentsOfType(rootPane, T::class.java).filter { it.isShowing }
    private fun button(title: String) = dialogs().flatMap { it.showing<JButton>() }.find { it.text == title }

    private fun settings() {
        val project = window.project
        fun show() = SwingUtilities.invokeLater { ShowSettingsUtil.getInstance().showSettingsDialog(project, FacadeSettings::class.java) }
        fun link() = await("the plugin's page in Settings") { button("Edit facade.json") }
        fun opened() = window.editors.selectedFiles.firstOrNull()?.takeIf { it.name == "facade.json" }
        fun leave() {
            awaitTrue("Settings close") { button("Edit facade.json") == null }
            write { opened()?.let(window.editors::closeFile) }
        }

        // Newer IDEs show Settings beside the editor. The person's own choice can be a modal window.
        show()
        val beside = link()
        SwingUtilities.invokeLater(beside::doClick)
        await("the link opens facade.json", 10) { opened() }
        edt { SwingUtilities.getWindowAncestor(beside)?.let { it.dispatchEvent(WindowEvent(it, WindowEvent.WINDOW_CLOSING)) } }
        leave()
        write { AdvancedSettings.setBoolean("ide.ui.non.modal.settings.window", false) }
        show()
        SwingUtilities.invokeLater(link()::doClick)
        await("a modal window closes and opens facade.json", 10) { opened()?.takeIf { button("Edit facade.json") == null } }
        leave()

        show()
        val open = link()
        val all = edt { requireNotNull(Settings.KEY.getData(DataManager.getInstance().getDataContext(open))) }
        val own = edt { requireNotNull(all.find(FacadeSettings::class.java)) }
        edt { all.select(all.find("preferences.general")) }
        val box = await("a choice on another page") {
            if (button("Edit facade.json") != null) null else dialogs().flatMap { it.showing<JCheckBox>() }.firstOrNull { it.isEnabled }
        }
        edt { box.doClick() }
        edt { all.select(own) }
        SwingUtilities.invokeLater(link()::doClick)
        val question = await("a question about the other change", 10) {
            dialogs().find { dialog -> dialog.showing<JTextComponent>().any { "Apply changes and open" in it.text } }
        }
        check(edt { question.showing<JButton>().any { it.text == "Apply and Open" } })
        assertEquals("facade.json before the answer", null, edt(job = ::opened))
        edt { SwingUtilities.invokeLater(question.showing<JButton>().single { it.text == "Cancel" }::doClick) }
        awaitTrue("Cancel keeps Settings open with that change") {
            !question.isShowing && button("Edit facade.json") != null && button("Apply")?.isEnabled == true
        }
        SwingUtilities.invokeLater { DialogWrapper.findInstance(open)?.close(DialogWrapper.CANCEL_EXIT_CODE) }
        leave()
    }

    /** A stop that the service has taken on can take a moment. */
    private fun awaitRunning(what: String, expected: Set<String>) {
        val end = System.nanoTime() + 10_000_000_000 * patience
        while (Service.running().keys != expected && System.nanoTime() < end) Thread.sleep(100)
        assertEquals(what, expected, Service.running().keys)
    }

    private fun restart() {
        val before = Service.running()
        // A real restart would start the IDE of the person again. This is the news that comes before it.
        write { ApplicationManager.getApplication().messageBus.syncPublisher(AppLifecycleListener.TOPIC).appWillBeClosed(true) }
        window.close()
        Thread.sleep(1500)
        assertEquals("the same runs after the restart", before, Service.running())
        Window.open()
        awaitPins()
        assertEquals("the same runs in the new window", before, Service.running())
    }

    private fun keepAll() {
        val before = Service.running()
        PropertiesComponent.getInstance().setValue("com.facadecode.jetbrains.stopOnClose", "none")
        window.close()
        Thread.sleep(1500)
        assertEquals("the runs", before, Service.running())
        PropertiesComponent.getInstance().unsetValue("com.facadecode.jetbrains.stopOnClose")
        Window.open()
        awaitPins()
    }

    private fun closing() {
        window.close()
        awaitRunning("the agents after the project closed", setOf("Outside"))
        Window.open()
        awaitPins()
    }

    private fun startWhileClosing() {
        window.start("Late")
        window.close()
        Thread.sleep(1500)
        awaitRunning("the agents after the project closed", setOf("Outside"))
        // While this file exists, a CLI takes three seconds to end.
        val slow = Files.writeString(run.resolve("slow"), "")
        Window.open()
        awaitPins()
        Files.delete(slow)
    }

    private fun reopenAtOnce() {
        val before = Service.running()
        window.close()
        Window.open()
        awaitPins()
        Thread.sleep(3500)
        awaitPins()
        val after = Service.running()
        assertEquals("the agents", before.keys, after.keys)
        assertEquals("the Pins that kept their last run", emptyList<String>(), pinned.filter { after[it] == before[it] })
    }

    private fun other() = window.catalog.machines.singleOrNull { it.id != window.roster.local }
    private val machines: Machines get() =
        window.pickers.javaClass.getDeclaredField("machines").apply { isAccessible = true }.get(window.pickers) as Machines

    private fun addMachine() {
        window.awaitService()
        write { machines.add(listOf("--home", run.resolve("home2").toString(), "devbox")) }
        awaitTrue("Add Machine saves the connection", 30, { window.text("Add Machine") }) { "Saved the connection" in window.text("Add Machine") }
        await("the machine is known", 15) { other() }
    }

    private fun remoteAgent() {
        val machine = requireNotNull(edt { other() }).id
        window.start("Far", Folder(machine, Files.createDirectories(run.resolve("folder2")).toString()))
        window.awaitTab("Far", 40)
        val environment = Files.readAllLines(run.resolve("environment2.${window.agent("Far").ref.agent}"))
        assertEquals("a variable of this computer", null, environment.find { it.startsWith("FACADE_IT_MARK=") })
    }

    /** Ends the connections between the two homes, as a network loss does. */
    private fun cut() {
        val pids = run.resolve("ssh.pids")
        val ended = Files.readAllLines(pids).mapNotNull { ProcessHandle.of(it.trim().toLong()).orElse(null) }
            .filter { "/home2/" in it.info().command().orElse("") }.count { it.destroy() }
        check(ended > 0) { "No connection to end" }
        Files.writeString(pids, "")
    }

    private fun remoteLoss() {
        cut()
        window.awaitNote("Far")
        window.awaitTab("Far", 30)
        // While this file exists, the machine cannot be reached.
        val offline = Files.writeString(run.resolve("offline"), "")
        cut()
        window.awaitNote("Far")
        Thread.sleep(7000)
        assertEquals("the row dims", true, edt { window.roster.offline(window.roster.all.single { it.display == "Far" }) })
        Files.delete(offline)
        window.awaitTab("Far", 40)
        reaches("Far", "events2")
    }

    private fun removeMachine() {
        val machine = requireNotNull(edt { other() }).id
        fun row(): MachineRow? = window.catalog.machineRows(window.words).find { it.id == machine }
        write { machines.remove(requireNotNull(row()), true) }
        awaitTrue("the connection is no longer saved", 20) { row()?.saved != true }
    }

    private fun olderAgent() {
        val older = window.agent("Older").run
        assertEquals("the ZIP's service runs", true, Service.isBundled())
        write { window.tabs.reveal(older) }
        window.awaitTab("Older")
        showsAgentsScreen("Older")
        reaches("Older")
    }

    private fun newerAgent() {
        window.start("Newer")
        window.awaitTab("Newer")
    }
}
