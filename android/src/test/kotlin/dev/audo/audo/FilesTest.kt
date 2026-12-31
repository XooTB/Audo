package dev.audo.audo

import android.content.ContentProvider
import android.content.ContentValues
import android.content.pm.ProviderInfo
import android.database.MatrixCursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import androidx.test.core.app.ApplicationProvider
import dev.audo.core.Trouble
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Answers as the phone's storage does: a file is called "primary:" and its path. */
class Storage : ContentProvider() {
    override fun onCreate() = true

    override fun query(uri: Uri, columns: Array<String>?, selection: String?, args: Array<String>?, order: String?) = MatrixCursor(columns!!).apply {
        for (f in file(uri).listFiles().orEmpty()) {
            val of = mapOf(
                Document.COLUMN_DISPLAY_NAME to f.name, Document.COLUMN_SIZE to f.length(), Document.COLUMN_LAST_MODIFIED to f.lastModified(),
                Document.COLUMN_MIME_TYPE to if (f.isDirectory) Document.MIME_TYPE_DIR else "audio/mpeg",
            )
            addRow(columns.map { of[it] })
        }
    }

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor = ParcelFileDescriptor.open(file(uri), ParcelFileDescriptor.MODE_READ_ONLY)

    override fun getType(uri: Uri) = null

    override fun insert(uri: Uri, values: ContentValues?) = throw UnsupportedOperationException()

    override fun delete(uri: Uri, selection: String?, args: Array<String>?) = throw UnsupportedOperationException()

    override fun update(uri: Uri, values: ContentValues?, selection: String?, args: Array<String>?) = throw UnsupportedOperationException()

    companion object {
        lateinit var root: File

        fun file(uri: Uri) = File(root, DocumentsContract.getDocumentId(uri).removePrefix("primary:"))
    }
}

@RunWith(RobolectricTestRunner::class)
@Config(application = TestAudo::class, sdk = [31])
class FilesTest {
    @get:Rule val folder = TemporaryFolder()
    private val app = ApplicationProvider.getApplicationContext<TestAudo>()

    @Test
    fun aChosenFolder() {
        Storage.root = folder.root
        Robolectric.buildContentProvider(Storage::class.java).create(ProviderInfo().apply { authority = STORAGE })
        tone(File(folder.root, "My Books/Dune/CD 1/01 & more.mp3"), 3, 200)
        tone(File(folder.root, "My Books/Dune/CD 2/50% ä #1.mp3"), 4, 300)
        tone(File(folder.root, "My Books/Emma.mp3"), 5, 400)

        app.lookupAllowed = false
        app.addFolder(DocumentsContract.buildTreeDocumentUri(STORAGE, "primary:My Books").toString())
        waitFor("the scan") { !app.scanning && app.ready }
        assertEquals(listOf<String>(), app.unreadable)
        assertEquals(listOf("Dune", "Emma"), app.entries.map { it.title })
        assertEquals("My Books", folderName(app.folders.single()))
        app.open(app.entries[0])
        val played = app.fake.items.map { DocumentsContract.getDocumentId(it.localConfiguration!!.uri) }
        assertEquals(listOf("primary:My Books/Dune/CD 1/01 & more.mp3", "primary:My Books/Dune/CD 2/50% ä #1.mp3"), played)
        assertThrows(Trouble::class.java) { PhoneFiles(app.contentResolver).open("content://$STORAGE/tree/primary%3AMy%20Books/gone.mp3") }
    }

    @Test
    fun addresses() {
        val id = { path: String -> DocumentsContract.getDocumentId(address(path)) }
        assertEquals("primary:A/b.mp3", id("content://$STORAGE/tree/primary%3A/A/b.mp3"))
        assertEquals("12AB-34CD:Audio", id("content://$STORAGE/tree/12AB-34CD%3AAudio"))
        assertEquals("file:///data/x%20y.jpg", address("/data/x y.jpg").toString())
    }
}
