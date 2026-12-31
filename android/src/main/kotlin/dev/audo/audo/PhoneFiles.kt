package dev.audo.audo

import android.content.ContentResolver
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import dev.audo.core.Files
import dev.audo.core.Item
import dev.audo.core.Trouble
import java.io.File
import java.io.IOException

/** The phone's own storage and its cards. Other apps' folders name their files in ways of their own. */
const val STORAGE = "com.android.externalstorage.documents"

/**
 * Reaches the files of a folder that was chosen. The core puts names behind the folder's address,
 * as in `content://…/tree/primary%3ABooks/Dune/CD 1/01.mp3`.
 */
open class PhoneFiles(private val resolver: ContentResolver) : Files {
    override fun list(folder: String): List<Item> = orTrouble {
        val uri = address(folder)
        val inside = DocumentsContract.buildChildDocumentsUriUsingTree(uri, DocumentsContract.getDocumentId(uri))
        val columns =
            arrayOf(Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE, Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED)
        val rows = resolver.query(inside, columns, null, null, null) ?: throw IOException("the folder can't be read")
        rows.use {
            buildList {
                while (it.moveToNext()) {
                    add(Item(it.getString(0), it.getString(1) == Document.MIME_TYPE_DIR, it.getLong(2), it.getLong(3)))
                }
            }
        }
    }

    override fun open(path: String): Int = orTrouble {
        val file = resolver.openFileDescriptor(address(path), "r") ?: throw IOException("the file can't be opened")
        file.detachFd()
    }

    private fun <T> orTrouble(run: () -> T): T =
        try {
            run()
        } catch (e: Exception) {
            throw Trouble.Because(e.message ?: e.toString())
        }
}

/** Where Android finds what the core calls by this path. */
fun address(path: String): Uri {
    if (!path.startsWith("content://")) return Uri.fromFile(File(path))
    val start = path.indexOf("/tree/") + "/tree/".length
    val end = path.indexOf('/', start).let { if (it < 0) path.length else it }
    val tree = Uri.parse(path.substring(0, end))
    val root = DocumentsContract.getTreeDocumentId(tree)
    val names = path.substring(end).trimStart('/')
    val id = if (names.isEmpty()) root else if (root.endsWith(":")) root + names else "$root/$names"
    return DocumentsContract.buildDocumentUriUsingTree(tree, id)
}

/** "Audiobooks" or "Books/Audio", for people. */
fun folderName(path: String): String =
    if (path.startsWith("content://")) Uri.parse(path).lastPathSegment.orEmpty().substringAfter(':').ifEmpty { "All files" } else path
