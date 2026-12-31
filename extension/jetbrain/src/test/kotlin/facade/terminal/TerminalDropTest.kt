package facade.terminal

import com.jediterm.terminal.TtyConnector
import org.junit.Assert.*
import org.junit.Test
import java.awt.datatransfer.DataFlavor
import java.awt.datatransfer.StringSelection
import java.awt.datatransfer.Transferable
import java.io.File
import javax.swing.JPanel
import javax.swing.TransferHandler

class TerminalDropTest {
    private class Terminal : TtyConnector {
        val received = mutableListOf<String>()
        private var open = true
        override fun write(text: String) { received.add(text) }
        override fun write(bytes: ByteArray) = error("Expected one text write")
        override fun isConnected() = open
        override fun getName() = "fake"
        override fun close() { open = false }
        override fun read(buf: CharArray, offset: Int, length: Int) = -1
        override fun ready() = false
        override fun waitFor() = 0
    }

    private fun files(vararg paths: String) = object : Transferable {
        override fun getTransferDataFlavors() = arrayOf(DataFlavor.javaFileListFlavor)
        override fun isDataFlavorSupported(flavor: DataFlavor) = flavor == DataFlavor.javaFileListFlavor
        override fun getTransferData(flavor: DataFlavor) = paths.map(::File)
    }

    @Test fun `JB-39 TAB-19 Shift types one ordered shell-safe input with no trailing return`() {
        val terminal = Terminal()
        var shift = false
        val drop = TerminalDrop(terminal) { shift }
        val paths = files("/src/a.kt", "/two words/file", "/a'b", "/$" + "(echo)", "/src/中文.txt")
        assertFalse(drop.insert(paths))
        shift = true
        assertFalse(drop.importData(TransferHandler.TransferSupport(JPanel(), paths)))
        assertTrue(drop.insert(paths))
        assertEquals(listOf("/src/a.kt '/two words/file' '/a'\\''b' '/$" + "(echo)' /src/中文.txt"), terminal.received)
        terminal.close()
        assertFalse(drop.insert(paths))
        assertEquals(1, terminal.received.size)
    }

    @Test fun `JB-39 a control character anywhere rejects the entire drop and text is never typed`() {
        val terminal = Terminal()
        val drop = TerminalDrop(terminal) { true }
        assertFalse(drop.insert(StringSelection("hello")))
        assertFalse(drop.insert(files()))
        for (bad in listOf('\r', '\n', '\t', '\u001b', '\u007f')) {
            assertFalse(drop.insert(files("/a", "/b${bad}c")))
        }
        assertTrue(terminal.received.isEmpty())
    }
}
