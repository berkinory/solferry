package app.solferry

import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import android.util.Size
import java.io.ByteArrayOutputStream

/** Small JPEGs of the first files of a send, for paired devices to see before they accept. The core drops them for anyone else. */
object Previews {
    /** How many of a send's first files get one, which is as many as the other side lists. */
    const val FIRST = 3
    private const val SIDE = 256
    private const val MAX_BYTES = 32 * 1024

    /** A preview of a photo or video, or null for anything else or when its app won't hand one out. */
    fun of(context: Context, uri: Uri): ByteArray? {
        val picture = thumbnail(context, uri) ?: decoded(context, uri) ?: return null
        return try {
            jpeg(picture)
        } finally {
            picture.recycle()
        }
    }

    /** The provider's own thumbnail, which covers videos and HEIC, at most [SIDE] pixels a side. */
    private fun thumbnail(context: Context, uri: Uri): Bitmap? = runCatching {
        val shown = context.contentResolver.loadThumbnail(uri, Size(SIDE, SIDE), null)
        val scale = SIDE.toFloat() / maxOf(shown.width, shown.height)
        if (scale >= 1 && shown.config != Bitmap.Config.HARDWARE) return@runCatching shown
        val software = shown.copy(Bitmap.Config.ARGB_8888, false).also { shown.recycle() }
        if (scale >= 1) return@runCatching software
        Bitmap.createScaledBitmap(software, (software.width * scale).toInt().coerceAtLeast(1), (software.height * scale).toInt().coerceAtLeast(1), true)
            .also { if (it !== software) software.recycle() }
    }.getOrNull()

    /** For files no provider makes thumbnails of, such as the app's own copies. */
    private fun decoded(context: Context, uri: Uri): Bitmap? = runCatching {
        ImageDecoder.decodeBitmap(ImageDecoder.createSource(context.contentResolver, uri)) { decoder, info, _ ->
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            val scale = SIDE.toFloat() / maxOf(info.size.width, info.size.height)
            if (scale < 1) decoder.setTargetSize((info.size.width * scale).toInt().coerceAtLeast(1), (info.size.height * scale).toInt().coerceAtLeast(1))
        }
    }.getOrNull()

    /** Busy photos can pass the size limit at the first quality. */
    private fun jpeg(picture: Bitmap): ByteArray? = listOf(80, 60, 40).firstNotNullOfOrNull { quality ->
        val out = ByteArrayOutputStream()
        picture.compress(Bitmap.CompressFormat.JPEG, quality, out)
        out.toByteArray().takeIf { it.isNotEmpty() && it.size <= MAX_BYTES }
    }
}
