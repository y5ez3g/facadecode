package facade

import com.google.gson.Gson
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.objectweb.asm.ClassReader
import org.objectweb.asm.ClassWriter
import org.objectweb.asm.commons.ClassRemapper
import org.objectweb.asm.commons.Remapper
import java.io.File

// JB-21. Check resolved references, including same-package calls, fields, signatures,
// constructors and method handles. An import list cannot see most of those in Kotlin.
class IslandsTest {
    private data class Plan(
        val uses: Map<String, List<String>>,
        val byFile: Map<String, List<String>> = emptyMap()
    )
    private data class UnitFile(val source: String, val references: Set<String>)

    private fun read(file: File): Pair<String, UnitFile> {
        val reader = ClassReader(file.readBytes())
        val references = mutableSetOf<String>()
        val names = object : Remapper() {
            override fun map(internalName: String): String {
                references.add(internalName.substringBefore('$'))
                return internalName
            }

            override fun mapMethodName(owner: String, name: String, descriptor: String): String {
                // The compiler puts top-level functions together in a file class.
                if (owner.endsWith("Kt") || owner in commands) references.add(owner + "." + name.substringBefore('$'))
                return name
            }
        }
        var source: String? = null
        val visitor = object : ClassRemapper(org.objectweb.asm.Opcodes.ASM9, ClassWriter(0), names) {
            override fun visitSource(name: String?, debug: String?) {
                source = name
            }
        }
        reader.accept(visitor, ClassReader.SKIP_FRAMES)
        val path = reader.className.substringBeforeLast('/') + "/" + requireNotNull(source) { file }
        return reader.className to UnitFile(path, references)
    }

    private fun reachable(edges: Map<String, Set<String>>, roots: Set<String>): Set<String> {
        val visited = mutableSetOf<String>()
        fun visit(node: String) {
            if (visited.add(node)) edges[node].orEmpty().forEach(::visit)
        }
        roots.forEach(::visit)
        return visited
    }

    private fun violations(plan: Plan, sources: List<String>, classes: Map<String, UnitFile>,
                           entries: Set<String>): Set<String> = buildSet {
        // A package is an owner. The manifest grants names to callers, not whole packages.
        fun owner(source: String) = source.substringBeforeLast('/').replace('/', '.')
        val dependencies = mutableMapOf<String, MutableSet<String>>()
        val files = mutableMapOf<String, MutableSet<String>>()
        val used = mutableMapOf<String, MutableSet<String>>()
        for (source in sources) if (owner(source) !in plan.uses) add("No owner: $source")
        for (island in plan.uses.keys) if (sources.none { owner(it) == island }) add("Empty owner: $island")
        for ((source, refs) in classes.values) {
            if (source !in sources) add("Package and source path differ: $source")
            val from = owner(source)
            for (ref in refs) {
                if (from !in adapters && ui.any { ref.startsWith(it) }) add("$source uses $ref")
                if (from != "facade.framework") {
                    if (transport.any { ref.startsWith(it) }) add("$source uses $ref")
                    if (ref.startsWith("com/google/gson/") && source !in catalogs) add("$source uses $ref")
                    if (ref in raw) add("$source exposes the transport: $ref")
                }
                val target = classes[ref.substringBefore('.')]?.source ?: continue
                files.getOrPut(source) { mutableSetOf() }.add(target)
                val to = owner(target)
                if (to == from) continue
                dependencies.getOrPut(from) { mutableSetOf() }.add(to)
                // File classes are granted one function at a time.
                if (ref.endsWith("Kt") && '.' !in ref) continue
                val symbol = ref.removePrefix("facade/").replace('/', '.')
                // Some operations belong to a single caller, even within a package.
                val caller = if (symbol in plan.byFile[source].orEmpty()) source else from
                used.getOrPut(caller) { mutableSetOf() }.add(symbol)
                if (caller == from && symbol !in plan.uses[from].orEmpty()) add("$from uses private $symbol ($source)")
            }
        }
        val roots = entries.mapNotNullTo(mutableSetOf()) {
            if (it !in classes) add("Unresolved plugin entry: $it")
            classes[it]?.source
        }
        for (source in sources - reachable(files, roots)) add("Unreachable: $source")
        for (name in plan.uses.keys) {
            if (name in reachable(dependencies, dependencies[name].orEmpty())) add("Dependency cycle: $name")
        }
        for (file in files.keys) {
            if (file in reachable(files, files[file].orEmpty() - file)) add("File cycle: $file")
        }
        for ((name, allowed) in plan.uses + plan.byFile) {
            for (unused in allowed - used[name].orEmpty()) add("Unused grant: $name.$unused")
        }
    }

    @Test fun `JB-21 every production file is reachable and uses only its declared interfaces`() {
        val plan = Gson().fromJson(File("islands.json").readText(), Plan::class.java)
        val root = File("src/main/kotlin")
        val sources = root.walkTopDown().filter { it.extension == "kt" }.map { it.relativeTo(root).invariantSeparatorsPath }.toList()
        val compiled = File("build/classes/kotlin/main").walkTopDown().filter { it.extension == "class" }
            .associate(::read)
        // Inline collection functions can report Kotlin's Comparisons.kt as their source.
        // Keep their references and charge them to the class the compiler put them in.
        val classes = compiled.mapValues { (name, unit) ->
            val enclosing = compiled[name.substringBefore('$')]
            if (enclosing == null) unit else unit.copy(source = enclosing.source)
        }
        val xml = listOf("plugin", "facade-json").joinToString { File("src/main/resources/META-INF/$it.xml").readText() }
        val entries = Regex(""""(facade\.[\w.]+)"""").findAll(xml)
            .map { it.groupValues[1].replace('.', '/') }.toSet()
        assertTrue(entries.isNotEmpty())
        val errors = violations(plan, sources, classes, entries)
        assertTrue(errors.sorted().joinToString("\n"), errors.isEmpty())
    }

    @Test fun `JB-21 a renderer cannot pin, a filter cannot stop and a model cannot use Swing`() {
        val renderer = "facade/panel/PanelRenderer.kt"
        val actions = "facade/panel/Commands.kt"
        val draft = "facade/panel/model/FilterDraft.kt"
        val workspace = "facade/workspace/Workspace.kt"
        val extra = "facade/extra/Extra.kt"
        val plan = Plan(mapOf(
            "facade.panel" to listOf("workspace.Workspace", "panel.model.FilterDraft"),
            "facade.panel.model" to emptyList(), "facade.workspace" to emptyList()
        ), mapOf(actions to listOf("workspace.Workspace.pin")))
        val classes = mapOf(
            "facade/panel/Commands" to UnitFile(actions, setOf("facade/workspace/Workspace.pin",
                "facade/workspace/Workspace", "facade/panel/PanelRenderer", "facade/panel/model/FilterDraft")),
            "facade/panel/PanelRenderer" to UnitFile(renderer, setOf("facade/workspace/Workspace.pin")),
            "facade/panel/model/FilterDraft" to UnitFile(draft, setOf("facade/workspace/Workspace.stop", "javax/swing/JList")),
            "facade/workspace/Workspace" to UnitFile(workspace, setOf("facade/panel/Commands"))
        )
        assertEquals(setOf("facade.panel uses private workspace.Workspace.pin ($renderer)",
            "facade.panel.model uses private workspace.Workspace.stop ($draft)", "$draft uses javax/swing/JList",
            "facade.workspace uses private panel.Commands ($workspace)", "Dependency cycle: facade.workspace",
            "Dependency cycle: facade.panel", "Dependency cycle: facade.panel.model", "File cycle: $actions",
            "File cycle: $renderer", "File cycle: $draft", "File cycle: $workspace", "No owner: $extra", "Unreachable: $extra"),
            violations(plan, listOf(actions, renderer, workspace, draft, extra), classes, setOf("facade/panel/Commands")))
    }

    private val commands = setOf("facade/workspace/Workspace", "facade/workspace/WorkspaceStore",
        "facade/terminal/Tabs", "facade/launch/Launcher", "facade/framework/AgentCalls")
    private val adapters = setOf("facade", "facade.terminal", "facade.drawing", "facade.pickers", "facade.panel")
    private val ui = listOf("javax/swing/", "java/awt/", "com/intellij/", "com/jediterm/",
        "org/jetbrains/plugins/terminal/")
    private val transport = listOf("java/net/Socket", "java/net/UnixDomainSocketAddress",
        "java/nio/channels/SocketChannel", "java/lang/ProcessBuilder")
    private val catalogs = setOf("facade/shared/Words.kt", "facade/workspace/WorkspaceStore.kt")
    private val raw = setOf("facade/framework/Framework", "facade/framework/JsonKt",
        "facade/framework/DaemonCalls", "facade/framework/Encode", "facade/framework/Decode")
}
