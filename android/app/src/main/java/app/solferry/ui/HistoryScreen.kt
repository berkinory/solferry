package app.solferry.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.solferry.AppState
import app.solferry.Engine
import app.solferry.Phase
import app.solferry.R
import app.solferry.Transfer
import app.solferry.design.SpaceTokens
import uniffi.solferry_ffi.HistoryEntry

@Composable
fun HistoryScreen(state: AppState, engine: Engine) {
    // Transfers still running come first, so what is happening now shows here too.
    val running = state.transfers.filter { it.running }
    if (state.history.isEmpty() && running.isEmpty()) {
        NoHistory()
    } else {
        Page(stringResource(R.string.history_title)) {
            Card(
                R.drawable.ic_history, stringResource(R.string.history_title),
                aside = if (state.history.isEmpty()) null else {
                    { Button({ engine.bridge.clearHistory() }, label = stringResource(R.string.history_clear), kind = ButtonKind.Ghost, size = ButtonSize.Sm) }
                },
            ) {
                Well {
                    running.forEach { transfer -> key(transfer.id) { Live(transfer) { engine.bridge.cancel(transfer.id) } } }
                    state.history.forEach { entry -> Past(entry, if (opens(entry)) { { engine.openReceived(entry) } } else null) }
                }
            }
        }
    }
}

@Composable
private fun NoHistory() = Column(Modifier.fillMaxSize()) {
    val palette = LocalPalette.current
    Toolbar { Text(stringResource(R.string.history_title), Modifier.padding(start = SpaceTokens.sm.dp), style = MaterialTheme.typography.titleMedium) }
    Column(
        Modifier.fillMaxWidth().weight(1f).padding(bottom = tabClearance()),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(SpaceTokens.xs.dp, Alignment.CenterVertically),
    ) {
        Box(Modifier.padding(bottom = SpaceTokens.md.dp), contentAlignment = Alignment.Center) {
            Box(Modifier.size(56.dp).background(palette.control, FieldShape).border(1.dp, palette.line, FieldShape), contentAlignment = Alignment.Center) {
                Glyph(R.drawable.ic_history, palette.inkMuted, 24)
            }
        }
        Text(stringResource(R.string.history_empty_title), style = MaterialTheme.typography.titleMedium)
        Muted(stringResource(R.string.history_empty_body))
    }
}

/** Only received files can be opened: a phone sends what apps hand it, which has no place of its own to go back to. */
private fun opens(entry: HistoryEntry) = !entry.sending && entry.completed && entry.path != null

/** Laid out like a finished row, with progress along its foot. */
@Composable
private fun Live(transfer: Transfer, onCancel: () -> Unit) {
    val palette = LocalPalette.current
    val tone = if (transfer.phase == Phase.Reconnecting) RECONNECTING else palette.inkMuted
    val status = when (transfer.phase) {
        Phase.Waiting -> stringResource(R.string.transfer_waiting, transfer.peerName)
        Phase.Reconnecting -> stringResource(R.string.transfer_reconnecting, transfer.peerName)
        else -> transfer.peerName
    }
    Column(Modifier.fillMaxWidth().padding(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(SpaceTokens.md.dp)) {
            Tile(if (transfer.sending) R.drawable.ic_upload else R.drawable.ic_download, palette.control, palette.inkMuted)
            Column(Modifier.weight(1f)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(SpaceTokens.sm.dp)) {
                    Text(transfer.label, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (transfer.phase != Phase.Waiting) Muted(stringResource(R.string.common_percent, (transfer.fraction * 100).toInt()), color = tone)
                }
                Text(status, style = MaterialTheme.typography.bodyMedium, color = tone, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            Box(Modifier.size(32.dp).clip(ControlShape).clickable(onClickLabel = stringResource(R.string.common_cancel), onClick = onCancel), contentAlignment = Alignment.Center) {
                Glyph(R.drawable.ic_cancel, palette.inkMuted, 14)
            }
        }
        Box(Modifier.fillMaxWidth().padding(top = SpaceTokens.sm.dp).height(2.dp).clip(CircleShape).background(palette.control)) {
            Box(Modifier.fillMaxWidth(transfer.fraction.coerceIn(0f, 1f)).fillMaxHeight().background(if (transfer.phase == Phase.Reconnecting) RECONNECTING else palette.ink))
        }
    }
}

@Composable
private fun Past(entry: HistoryEntry, onOpen: (() -> Unit)?) {
    val palette = LocalPalette.current
    val tappable = if (onOpen != null) Modifier.clip(ControlShape).clickable(onClick = onOpen) else Modifier
    Row(Modifier.fillMaxWidth().then(tappable).padding(8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(SpaceTokens.md.dp)) {
        Tile(if (entry.sending) R.drawable.ic_upload else R.drawable.ic_download, palette.control, palette.inkMuted)
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(SpaceTokens.sm.dp)) {
                Text(entry.label, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                Muted(if (entry.completed) bytes(entry.bytes.toLong()) else stringResource(R.string.history_failed), color = if (entry.completed) palette.inkMuted else palette.danger)
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(SpaceTokens.xs.dp)) {
                Glyph(platformIcon(entry.platform), palette.inkMuted, 14)
                Text(entry.name, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, color = palette.inkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Caption(ago(entry.finishedMs.toLong()))
            }
        }
    }
}
