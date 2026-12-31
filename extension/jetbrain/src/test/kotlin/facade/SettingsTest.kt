package facade

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.nio.file.Files
import java.nio.file.Path

class SettingsTest {
    @get:Rule val temp = TemporaryFolder()

    @Test fun `JB-25 custom homes override the environment without changing the socket identity`() {
        assertEquals("/a/../b", resolvedHome("/a/../b", "/env", "/me"))
        assertEquals("/me/a b", resolvedHome("~/a b", "/env", "/me"))
        assertEquals("/env", resolvedHome("", "/env", "/me"))
        assertEquals("/me/.facade", resolvedHome(null, "relative", "/me"))
        assertNull(resolvedHome("relative", "/env", "/me"))
        assertNull(resolvedHome("/tmp/\u0000", null, "/me"))
    }

    private fun program(): Path {
        val bin = temp.newFolder("Alice's tools").toPath()
        assertTrue(Files.createFile(bin.resolve("facade")).toFile().setExecutable(true))
        return bin
    }

    @Test fun `JB-26 the preview never writes and installation appends one quoted line to zshrc`() {
        val home = temp.root.toPath()
        val bin = program()
        val plan = ShellPath(bin, home, mapOf("SHELL" to "/bin/zsh"))
        val rc = home.resolve(".zshrc")
        assertEquals(listOf(rc), plan.files)
        assertTrue(plan.available())
        assertTrue(Files.notExists(rc))
        Files.writeString(rc, "# existing")
        plan.install()
        plan.install()
        assertEquals("# existing\nexport PATH='$home/Alice'\\''s tools':\"\$PATH\"\n", Files.readString(rc))
        assertFalse(plan.available())
    }

    @Test fun `JB-26 respect executables already on PATH and preserve each bash startup file`() {
        val home = temp.root.toPath()
        val bin = program()
        assertFalse(ShellPath(bin, home, mapOf("PATH" to "/missing:$bin")).available())
        val plan = ShellPath(bin, home, mapOf("SHELL" to "/bin/bash"))
        assertEquals(listOf(".profile", ".bashrc"), plan.files.map { it.fileName.toString() })
        Files.writeString(plan.files.first(), "# original\n")
        assertTrue(plan.available())
        plan.install()
        assertEquals("# original\n" + Files.readString(plan.files.last()), Files.readString(plan.files.first()))
        assertFalse(plan.available())
    }
}
