package facade

import java.nio.file.Files
import java.nio.file.Path
import java.nio.file.StandardOpenOption.APPEND
import java.nio.file.StandardOpenOption.CREATE

// JB-26, TAB-42 to TAB-44. Match the shell files used by the VS Code command.
// The preview and the confirmed write use the same absolute paths.
internal class ShellPath(val bin: Path, home: Path, env: Map<String, String>) {
    val files = if (env["SHELL"]?.substringAfterLast('/') == "zsh") listOf(home.resolve(".zshrc"))
        else listOf(home.resolve(".profile"), home.resolve(".bashrc"))
    private val path = env["PATH"].orEmpty()
    private val line = "export PATH='" + bin.toString().replace("'", "'\\''") + "':\"\$PATH\""

    private fun executable(file: Path) = Files.isRegularFile(file) && Files.isExecutable(file)

    fun available(): Boolean {
        if (!bin.isAbsolute || bin.toString().any { it in ":\n\r" } || !executable(bin.resolve("facade"))) return false
        if (path.split(':').any { it.startsWith('/') && executable(Path.of(it, "facade")) }) return false
        return files.none { file -> read(file).lineSequence().any { it == line } }
    }

    private fun read(file: Path) = if (Files.notExists(file)) "" else Files.readString(file)

    fun install() = synchronized(ShellPath::class.java) {
        val original = files.associateWith(::read)
        for ((file, text) in original) {
            if (text.lineSequence().any { it == line }) continue
            val separator = if (text.isNotEmpty() && !text.endsWith('\n')) "\n" else ""
            Files.writeString(file, separator + line + "\n", CREATE, APPEND)
        }
    }
}
