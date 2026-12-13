package dev.summ.android

import android.content.ContentResolver
import android.database.Cursor
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import dev.summ.engine.SafBridge
import dev.summ.engine.SafEntry
import dev.summ.engine.SafException
import java.io.FileNotFoundException
import java.util.concurrent.ConcurrentHashMap

/**
 * Storage Access Framework operations for the Rust engine. Paths are relative to a granted
 * tree. Only thin provider calls live here; the semantic checks (no silent overwrite,
 * recursive delete, move fallback) are done in Rust (`summ-ffi/src/saf.rs`).
 */
class SafBridgeImpl(private val resolver: ContentResolver) : SafBridge {
    /** "treeUri\u0000path" -> document ID */
    private val ids = ConcurrentHashMap<String, String>()

    private val projection = arrayOf(
        Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE,
        Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED,
    )

    private fun key(tree: String, path: String) = "$tree\u0000$path"

    private fun forget(tree: String, path: String) {
        val k = key(tree, path)
        ids.keys.removeIf { it == k || it.startsWith("$k/") }
    }

    private fun parentOf(path: String) = path.substringBeforeLast('/', "")
    private fun nameOf(path: String) = path.substringAfterLast('/')

    private fun entry(c: Cursor): SafEntry {
        val mime = c.getString(2)
        val size = if (c.isNull(3)) 0L else c.getLong(3)
        return SafEntry(
            name = c.getString(1) ?: "",
            isDir = mime == Document.MIME_TYPE_DIR,
            size = size.coerceAtLeast(0).toULong(),
            modifiedMs = if (c.isNull(4)) null else c.getLong(4),
        )
    }

    private fun queryOne(tree: Uri, id: String): SafEntry? = try {
        resolver.query(DocumentsContract.buildDocumentUriUsingTree(tree, id), projection, null, null, null)?.use { c ->
            if (c.moveToFirst()) entry(c) else null
        }
    } catch (_: FileNotFoundException) {
        null
    } catch (_: IllegalArgumentException) {
        null
    } catch (_: SecurityException) {
        null
    }

    /** Resolves a path to a document ID, or null when it does not exist. */
    private fun resolve(treeStr: String, path: String): String? {
        val tree = Uri.parse(treeStr)
        if (path.isEmpty()) return DocumentsContract.getTreeDocumentId(tree)
        ids[key(treeStr, path)]?.let { cached ->
            if (queryOne(tree, cached)?.name == nameOf(path)) return cached
            forget(treeStr, path)
        }
        val parentId = resolve(treeStr, parentOf(path)) ?: return null
        val name = nameOf(path)
        // Providers whose IDs are paths ("root/a/b" for Eden, "primary:a/b" for shared
        // storage) can be addressed directly; verify the guess by its display name.
        val guess = if (parentId.endsWith("/") || parentId.endsWith(":")) parentId + name else "$parentId/$name"
        if (queryOne(tree, guess)?.name == name) {
            ids[key(treeStr, path)] = guess
            return guess
        }
        // Generic: scan the parent's children.
        val children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, parentId)
        resolver.query(children, projection, null, null, null)?.use { c ->
            while (c.moveToNext()) {
                if (c.getString(1) == name) {
                    val id = c.getString(0)
                    ids[key(treeStr, path)] = id
                    return id
                }
            }
        }
        return null
    }

    private fun need(tree: String, path: String): String =
        resolve(tree, path) ?: throw SafException.NotFound("$path does not exist")

    private inline fun <T> guard(block: () -> T): T = try {
        block()
    } catch (e: SafException) {
        throw e
    } catch (e: FileNotFoundException) {
        throw SafException.NotFound(e.message ?: "not found")
    } catch (e: Exception) {
        throw SafException.Failed(e.message ?: e.javaClass.simpleName)
    }

    override fun stat(treeUri: String, path: String): SafEntry? = guard {
        val id = resolve(treeUri, path) ?: return@guard null
        queryOne(Uri.parse(treeUri), id)
    }

    override fun list(treeUri: String, path: String): List<SafEntry> = guard {
        val tree = Uri.parse(treeUri)
        val id = need(treeUri, path)
        val out = ArrayList<SafEntry>()
        resolver.query(DocumentsContract.buildChildDocumentsUriUsingTree(tree, id), projection, null, null, null)?.use { c ->
            while (c.moveToNext()) {
                val e = entry(c)
                out.add(e)
                ids[key(treeUri, if (path.isEmpty()) e.name else "$path/${e.name}")] = c.getString(0)
            }
        }
        out
    }

    override fun create(treeUri: String, parent: String, name: String, isDir: Boolean): String = guard {
        val tree = Uri.parse(treeUri)
        val parentUri = DocumentsContract.buildDocumentUriUsingTree(tree, need(treeUri, parent))
        val mime = if (isDir) Document.MIME_TYPE_DIR else "application/octet-stream"
        val uri = DocumentsContract.createDocument(resolver, parentUri, mime, name)
            ?: throw SafException.Failed("could not create $name")
        val id = DocumentsContract.getDocumentId(uri)
        val actual = queryOne(tree, id)?.name ?: name
        val path = if (parent.isEmpty()) actual else "$parent/$actual"
        ids[key(treeUri, path)] = id
        actual
    }

    override fun openFd(treeUri: String, path: String, mode: String): Int = guard {
        val uri = DocumentsContract.buildDocumentUriUsingTree(Uri.parse(treeUri), need(treeUri, path))
        val pfd = resolver.openFileDescriptor(uri, mode) ?: throw SafException.Failed("could not open $path")
        pfd.detachFd()
    }

    override fun rename(treeUri: String, path: String, newName: String): String = guard {
        val tree = Uri.parse(treeUri)
        val uri = DocumentsContract.buildDocumentUriUsingTree(tree, need(treeUri, path))
        val result = DocumentsContract.renameDocument(resolver, uri, newName)
        forget(treeUri, path)
        val id = result?.let { DocumentsContract.getDocumentId(it) }
        val actual = id?.let { queryOne(tree, it)?.name } ?: newName
        actual
    }

    override fun moveTo(treeUri: String, path: String, newParent: String): Boolean = guard {
        val tree = Uri.parse(treeUri)
        val src = DocumentsContract.buildDocumentUriUsingTree(tree, need(treeUri, path))
        val from = DocumentsContract.buildDocumentUriUsingTree(tree, need(treeUri, parentOf(path)))
        val to = DocumentsContract.buildDocumentUriUsingTree(tree, need(treeUri, newParent))
        val moved = try {
            DocumentsContract.moveDocument(resolver, src, from, to)
        } catch (_: UnsupportedOperationException) {
            null
        } catch (_: FileNotFoundException) {
            null
        }
        forget(treeUri, path)
        moved != null
    }

    override fun delete(treeUri: String, path: String) = guard {
        val uri = DocumentsContract.buildDocumentUriUsingTree(Uri.parse(treeUri), need(treeUri, path))
        if (!DocumentsContract.deleteDocument(resolver, uri)) throw SafException.Failed("could not delete $path")
        forget(treeUri, path)
    }

    override fun freeSpace(treeUri: String): ULong? {
        // Querying provider roots needs MANAGE_DOCUMENTS; use statvfs on a descriptor of
        // a probe file when possible.
        return null
    }
}
