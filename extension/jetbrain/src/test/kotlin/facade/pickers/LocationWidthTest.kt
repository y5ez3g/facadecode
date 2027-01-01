package facade.pickers

import facade.launch.LocationLabel
import org.junit.Assert.assertEquals
import org.junit.Test
import java.awt.Font
import java.awt.image.BufferedImage

class LocationWidthTest {
    @Test fun `JB-16 keep the project and nearest parent together before clipping the name`() {
        val graphics = BufferedImage(1, 1, BufferedImage.TYPE_INT_RGB).createGraphics()
        try {
            val metrics = graphics.getFontMetrics(Font(Font.MONOSPACED, Font.PLAIN, 13))
            val location = LocationLabel("Facade-Demo", "/a/b/c/work/team", "repo", "devbox")
            val room = pickerGap + metrics.stringWidth("Facade-Demo…/work/team · devbox")
            assertEquals(LocationText("Facade-Demo", "…/work/team · devbox"), location.fit(metrics, room))
            assertEquals(LocationText("Facade-Demo", "/a/b/c/work/team · devbox"), location.fit(metrics, 600))
        } finally {
            graphics.dispose()
        }
    }
}
