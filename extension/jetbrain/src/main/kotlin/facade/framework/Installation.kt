package facade.framework

import com.google.gson.JsonParser
import facade.shared.Log
import facade.shared.Words
import com.sun.security.auth.module.UnixSystem
import java.io.IOException
import java.net.StandardProtocolFamily
import java.net.UnixDomainSocketAddress
import java.nio.channels.SocketChannel
import java.nio.file.Files
import java.nio.file.LinkOption.NOFOLLOW_LINKS
import java.nio.file.Path
import java.security.MessageDigest
import java.util.HexFormat
import java.util.concurrent.TimeUnit

internal fun digest(value: String): String =
    HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(value.toByteArray()))

/** JB-42. The folder of the ZIP's `bin` that holds the programs for this OS and CPU, named as VS Code names its targets. */
internal fun nativeTarget(os: String = System.getProperty("os.name"), cpu: String = System.getProperty("os.arch")) =
    (if (os.startsWith("Mac")) "darwin" else os.lowercase()) + "-" + (if (cpu == "aarch64") "arm64" else "x64")

// JB-1, CALL-1. The literal home string identifies the socket, even through a symlink.
internal class Installation(
    val bin: Path,
    val home: String,
    private val words: Words,
    private val log: Log = Log {},
    private val parentEnvironment: () -> Map<String, String> = System::getenv
) {
    val program: Path = bin.resolve("facade")
    /** Where the service keeps the launchers of the newest build this home has used. */
    val launchers: Path = Path.of(home, "framework", "bin")
    val build get() = Files.readString(bin.resolve("VERSION")).trim()
    private var offered = false

    // VIEW-16. Only icon hints leave the settings reader. Never pass on the settings' contents.
    fun iconHints(): Map<String, String> = runCatching {
        val settings = JsonParser.parseString(Files.readString(Path.of(home, "facade.json"))).asJsonObject
        settings.child("clis").entrySet().associate { (id, value) ->
            val entry = value.asJsonObject
            id to entry.text("icon").ifBlank { entry.text("type").ifBlank { id } }
        }
    }.getOrDefault(emptyMap())

    // An IDE that an agent started must not pass on that agent's identity.
    fun environment() = parentEnvironment().toMutableMap().apply {
        keys.removeAll(setOf("FACADE_AGENT", "FACADE_RUN", "FACADE_RUN_TOKEN"))
        put("FACADE_HOME", home)
    }

    // JB-33, TAB-40. Framework sets the terminal's own variables but keeps TERM_PROGRAM (TERM-27), which here names
    // a terminal that started the IDE. The switch stops Claude Code from installing its plugin in the IDE it detects.
    fun agentEnvironment(): Map<String, String> = environment().apply {
        remove("TERM_PROGRAM")
        remove("TERM_PROGRAM_VERSION")
        putIfAbsent("CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL", "1")
    }

    private fun socket(): SocketChannel {
        val uid = UnixSystem().uid
        val dir = Path.of("/tmp/facade-framework-$uid")
        if (Files.exists(dir, NOFOLLOW_LINKS)) {
            require(Files.isDirectory(dir, NOFOLLOW_LINKS) &&
                (Files.getAttribute(dir, "unix:uid", NOFOLLOW_LINKS) as Number).toLong() == uid) {
                words.t("Unsafe Facade Framework socket directory ({0})", dir.toString())
            }
        }
        val path = dir.resolve("daemon-${digest(home).take(10)}.sock")
        val channel = SocketChannel.open(StandardProtocolFamily.UNIX)
        try {
            channel.connect(UnixDomainSocketAddress.of(path))
            return channel
        } catch (failure: Exception) {
            channel.close()
            throw failure
        }
    }

    private fun daemon(option: String) {
        for (file in listOf(program, bin.resolve("facade-mcp"))) {
            if (!Files.isExecutable(file)) check(file.toFile().setExecutable(true)) {
                words.t("Cannot execute {0}", file.toString())
            }
        }
        val process = ProcessBuilder(program.toString(), "daemon", option).apply {
            environment().apply { clear(); putAll(this@Installation.environment()) }
            redirectOutput(ProcessBuilder.Redirect.DISCARD)
        }.start()
        try {
            check(process.waitFor(20, TimeUnit.SECONDS)) { words.t("Facade Framework startup timed out") }
            check(process.exitValue() == 0) { process.errorReader().readText().trim().take(500) }
        } finally {
            if (process.isAlive) process.destroy()
        }
    }

    // JB-30, NET-36. The bundled build replaces an older one, whose agents keep running, and never a newer
    // one. If it cannot, the service that is there still answers this plugin.
    private fun offerBuild() {
        if (offered) return
        offered = true
        runCatching { daemon("--takeover") }.onFailure {
            log.write("Facade Framework $build was not selected: ${it.message}")
        }
    }

    /** Blocks while the service starts. Call it off the event thread. */
    fun connect(): Framework {
        offerBuild()
        try {
            return Framework(socket(), words)
        } catch (_: IOException) {
            // Wake only a missing daemon.
            daemon("--detach")
            repeat(100) {
                try { return Framework(socket(), words) } catch (_: IOException) { Thread.sleep(100) }
            }
            return Framework(socket(), words)
        }
    }

    /** Connects and says hello. Blocks, so call it off the event thread. */
    fun open(): Peer {
        val build = build
        val framework = connect()
        try {
            val machine = framework.hello(build).join()
            log.write("Connected to Facade Framework at $home.")
            return FrameworkPeer(framework, machine, ::agentEnvironment)
        } catch (failure: Exception) {
            framework.close()
            throw failure
        }
    }
}
