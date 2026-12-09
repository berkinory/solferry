package app.solferry

import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import android.webkit.MimeTypeMap

/** Images on the clipboard, sent to another device as files. */
object CopiedImage {
    private const val PREVIEW_EDGE = 1024

    /**
     * The copied image, unless the clipboard holds text: an app that copies both, such as a spreadsheet, means the
     * text. Android only lets the app on screen read the clipboard.
     */
    fun pasted(context: Context): Uri? {
        val clip = clipboard(context).primaryClip?.takeIf { it.itemCount > 0 } ?: return null
        val item = clip.getItemAt(0)
        if (!item.text.isNullOrBlank()) return null
        return item.uri?.takeIf { clip.description.hasMimeType("image/*") }
    }

    /** The image's bytes and the extension its type goes by, or null if its app no longer hands it out. */
    fun read(context: Context, uri: Uri): Pair<ByteArray, String>? = runCatching {
        val type = context.contentResolver.getType(uri)
        val extension = MimeTypeMap.getSingleton().getExtensionFromMimeType(type)?.takeIf { it.isNotEmpty() } ?: "png"
        val bytes = context.contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: return null
        bytes.takeIf { it.isNotEmpty() }?.let { it to extension }
    }.getOrNull()

    /** A copy small enough to show, since a copied photo can be far larger than the screen. */
    fun preview(context: Context, uri: Uri): Bitmap? = runCatching {
        ImageDecoder.decodeBitmap(ImageDecoder.createSource(context.contentResolver, uri)) { decoder, info, _ ->
            val scale = PREVIEW_EDGE.toFloat() / maxOf(info.size.width, info.size.height)
            if (scale < 1) decoder.setTargetSize((info.size.width * scale).toInt().coerceAtLeast(1), (info.size.height * scale).toInt().coerceAtLeast(1))
        }
    }.getOrNull()

    private fun clipboard(context: Context) = context.getSystemService(ClipboardManager::class.java)
}
