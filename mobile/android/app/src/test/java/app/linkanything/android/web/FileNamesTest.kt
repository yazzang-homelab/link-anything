package app.linkanything.android.web

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class FileNamesTest {
    @Test
    fun `the header of a host has the name twice`() {
        assertEquals(
            "Backup.zip",
            fileNameIn("""attachment; filename="Backup.zip"; filename*=UTF-8''Backup.zip"""),
        )
        assertEquals(
            "휴가 사진 (1).jpg",
            fileNameIn("""attachment; filename="__ __ (1).jpg"; filename*=UTF-8''%ED%9C%B4%EA%B0%80%20%EC%82%AC%EC%A7%84%20%281%29.jpg"""),
        )
        assertEquals("a+b.txt", fileNameIn("attachment; filename*=UTF-8''a+b.txt"))
    }

    @Test
    fun `other servers`() {
        assertEquals("report.pdf", fileNameIn("attachment; filename=report.pdf"))
        assertEquals("say \"hi\".txt", fileNameIn("""inline; filename="say \"hi\".txt""""))
        assertEquals("a.txt", fileNameIn("""attachment; filename="a.txt"; filename*=no-such-charset''b.txt"""))
        assertNull(fileNameIn("attachment"))
        assertNull(fileNameIn(""))
    }
}
