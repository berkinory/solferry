package app.solferry.ui

import android.net.Uri
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import app.solferry.CopiedImage
import app.solferry.Engine
import app.solferry.R
import app.solferry.design.SpaceTokens
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.solferry_ffi.PairedDevice

/** Text to send to one device, starting from what is on the clipboard, or the image copied there. */
@Composable
fun TextSheet(device: PairedDevice, engine: Engine, onClose: () -> Unit) {
    val image = remember { engine.pastedImage() }
    if (image != null) ImageSheet(device, engine, image, onClose) else WrittenTextSheet(device, engine, onClose)
}

@Composable
private fun ImageSheet(device: PairedDevice, engine: Engine, image: Uri, onClose: () -> Unit) = Sheet(stringResource(R.string.send_image_title), onClose) { close ->
    val context = LocalContext.current
    val palette = LocalPalette.current
    val preview by produceState<ImageBitmap?>(null, image) {
        value = withContext(Dispatchers.IO) { CopiedImage.preview(context, image)?.asImageBitmap() }
    }
    Muted(stringResource(R.string.send_text_to, device.name))
    Box(
        Modifier.fillMaxWidth().heightIn(min = 120.dp, max = 280.dp).background(palette.page, ControlShape)
            .border(1.dp, palette.line, ControlShape).padding(SpaceTokens.sm.dp),
        contentAlignment = Alignment.Center,
    ) {
        preview?.let { Image(it, null, Modifier.fillMaxWidth().heightIn(max = 264.dp), contentScale = ContentScale.Fit) }
    }
    Button(
        { engine.sendImage(device.identity.id, image); close() }, Modifier.fillMaxWidth(),
        label = stringResource(R.string.common_send), icon = R.drawable.ic_send, kind = ButtonKind.Primary,
    )
}

@Composable
private fun WrittenTextSheet(device: PairedDevice, engine: Engine, onClose: () -> Unit) = Sheet(stringResource(R.string.send_text_title), onClose) { close ->
    var text by remember { mutableStateOf(engine.pasted().orEmpty()) }
    Muted(stringResource(R.string.send_text_to, device.name))
    TextBox(text, { text = it }, stringResource(R.string.send_text_placeholder)) { engine.pasted()?.let { text += it } }
    Button(
        { engine.bridge.sendText(device.identity.id, text); close() }, Modifier.fillMaxWidth(),
        label = stringResource(R.string.common_send), icon = R.drawable.ic_send, kind = ButtonKind.Primary, enabled = text.isNotBlank(),
    )
}

@Composable
private fun TextBox(value: String, onChange: (String) -> Unit, placeholder: String, onPaste: () -> Unit) {
    val palette = LocalPalette.current
    val typed = MaterialTheme.typography.bodyLarge
    val interaction = remember { MutableInteractionSource() }
    val focused by interaction.collectIsFocusedAsState()
    BasicTextField(
        value, onChange, Modifier.fillMaxWidth(),
        textStyle = typed.copy(color = palette.ink),
        cursorBrush = SolidColor(palette.primary),
        interactionSource = interaction,
        decorationBox = { input ->
            Box(
                Modifier.fillMaxWidth().heightIn(min = 120.dp, max = 280.dp).background(palette.page, ControlShape)
                    .border(1.dp, if (focused) palette.primary else palette.line, ControlShape)
                    .padding(start = SpaceTokens.md.dp, top = SpaceTokens.sm.dp, bottom = SpaceTokens.sm.dp, end = SpaceTokens.xs.dp),
            ) {
                Box(Modifier.fillMaxWidth().padding(end = 40.dp)) {
                    if (value.isEmpty()) Text(placeholder, style = typed, color = palette.inkMuted)
                    input()
                }
                Button(
                    onPaste, Modifier.align(Alignment.TopEnd), icon = R.drawable.ic_clipboard,
                    kind = ButtonKind.Ghost, size = ButtonSize.Sm, description = stringResource(R.string.common_paste),
                )
            }
        },
    )
}
