package app.solferry.ui

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.solferry.R
import app.solferry.design.RadiusTokens
import app.solferry.design.SpaceTokens
import uniffi.solferry_ffi.Incoming
import uniffi.solferry_ffi.IncomingItem

/** A single picture is drawn in its own shape at this height, within these widths. */
private const val PICTURE_HEIGHT = 72
private const val PICTURE_ASPECT_MIN = 3f / 4f
private const val PICTURE_ASPECT_MAX = 16f / 9f
private const val THUMB = 36

/**
 * What an offer holds: a row per file or folder with its picture or icon, and how many more there are. A lone picture
 * gets a larger preview in its own shape.
 */
@Composable
fun OfferContents(incoming: Incoming) {
    val palette = LocalPalette.current
    val pictures = remember(incoming.key) {
        incoming.items.map { item -> item.preview?.let { BitmapFactory.decodeByteArray(it, 0, it.size)?.asImageBitmap() } }
    }
    val single = incoming.items.singleOrNull()
    val picture = pictures.singleOrNull()
    if (single != null && picture != null && incoming.moreItems == 0UL) {
        val aspect = (picture.width.toFloat() / picture.height).coerceIn(PICTURE_ASPECT_MIN, PICTURE_ASPECT_MAX)
        val shape = Modifier.height(PICTURE_HEIGHT.dp).aspectRatio(aspect).clip(RoundedCornerShape(RadiusTokens.floor.dp))
        ItemRow(single.name) { Image(picture, null, shape, contentScale = ContentScale.Crop) }
        return
    }
    Column(verticalArrangement = Arrangement.spacedBy(SpaceTokens.xs.dp)) {
        incoming.items.forEachIndexed { index, item -> ItemRow(item.name) { Thumb(item, pictures[index]) } }
        if (incoming.moreItems > 0UL) {
            Text(
                stringResource(R.string.offer_more, incoming.moreItems.toInt()), Modifier.padding(start = (THUMB + SpaceTokens.sm).dp),
                color = palette.inkMuted,
            )
        }
    }
}

@Composable
private fun ItemRow(name: String, picture: @Composable () -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(SpaceTokens.sm.dp)) {
        picture()
        Text(name, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun Thumb(item: IncomingItem, picture: ImageBitmap?) {
    val shape = Modifier.size(THUMB.dp).clip(RoundedCornerShape(RadiusTokens.floor.dp))
    if (picture != null) return Image(picture, null, shape, contentScale = ContentScale.Crop)
    Box(Modifier.size(THUMB.dp), contentAlignment = Alignment.Center) {
        Glyph(if (item.isDir) R.drawable.ic_folder else fileIcon(item.name), size = 22)
    }
}
