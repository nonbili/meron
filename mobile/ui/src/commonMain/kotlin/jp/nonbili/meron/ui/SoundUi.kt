package jp.nonbili.meron.ui

import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.keepScreenOn
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import jp.nonbili.meron.shared.protocol.ChatMedia
import kotlinx.coroutines.delay

private const val SOUND_TICK_MS = 100L

/** Keeps the time of what plays in a chat, and ends it with the chat. */
@Composable
internal fun SoundEffects(
    sounds: SoundPlayback,
    /** The chat; what plays in one ends when another is shown. */
    target: Any,
) {
    DisposableEffect(sounds, target) {
        onDispose { sounds.stop() }
    }
    // Without a sign of it, nobody would know where to turn it off.
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { sounds.pause() }
    LaunchedEffect(sounds, sounds.playing) {
        while (sounds.playing) {
            delay(SOUND_TICK_MS)
            sounds.tick()
        }
    }
}

/** A voice message or other sound, to be played where it is. */
@Composable
internal fun SoundMedia(
    sounds: SoundPlayback,
    key: String,
    media: ChatMedia,
    color: Color,
    onMenu: () -> Unit,
    load: suspend () -> ByteArray?,
) {
    val current = sounds.key == key
    val playing = current && sounds.playing
    val loading = current && sounds.loading
    val length = if (current && !loading) sounds.durationMs else media.durationMs
    // Where it is being dragged to, or null.
    var dragged by remember(key) { mutableStateOf<Float?>(null) }
    val at = dragged ?: if (current && length > 0) (sounds.positionMs.toFloat() / length).coerceIn(0f, 1f) else 0f
    val label = chatKindText(if (media.kind == "voice") "voice" else "audio")
    val fetching = chatText("downloading")
    val shape = RoundedCornerShape(10.dp)
    val toggle = { sounds.toggle(key, load) }
    Surface(
        color = color.copy(alpha = 0.08f),
        contentColor = color,
        shape = shape,
        // A screen that turns off would hold it.
        modifier =
            Modifier
                .padding(vertical = 3.dp)
                .width(250.dp)
                .clip(shape)
                .combinedClickable(onLongClick = onMenu, onClick = toggle)
                .then(if (playing) Modifier.keepScreenOn() else Modifier),
    ) {
        Row(
            Modifier.padding(start = 8.dp, end = 12.dp, top = 6.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            FilledIconButton(
                onClick = toggle,
                modifier = Modifier.size(40.dp),
                colors = IconButtonDefaults.filledIconButtonColors(containerColor = color.copy(alpha = 0.15f), contentColor = color),
            ) {
                when {
                    loading -> CircularProgressIndicator(Modifier.size(20.dp).semantics { contentDescription = fetching }, color = color, strokeWidth = 2.dp)
                    playing -> Icon(Icons.Filled.Pause, contentDescription = chatText("pauseSound"))
                    else -> Icon(Icons.Filled.PlayArrow, contentDescription = chatText("playSound"))
                }
            }
            Column(Modifier.weight(1f)) {
                if (media.kind != "voice" && media.name.isNotEmpty()) {
                    Text(media.name, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                Slider(
                    value = at,
                    onValueChange = { dragged = it },
                    onValueChangeFinished = {
                        dragged?.let { sounds.seek((it * length).toLong()) }
                        dragged = null
                    },
                    enabled = current && !loading && length > 0,
                    colors =
                        SliderDefaults.colors(
                            thumbColor = color,
                            activeTrackColor = color,
                            inactiveTrackColor = color.copy(alpha = 0.25f),
                            disabledThumbColor = color,
                            disabledActiveTrackColor = color,
                            disabledInactiveTrackColor = color.copy(alpha = 0.25f),
                        ),
                    modifier = Modifier.height(24.dp).semantics { contentDescription = label },
                )
            }
            val time = if (current && !loading) (at * length).toLong() else length
            // Signal doesn't say how long it is; it shows once it plays.
            if (length > 0) Text(chatDuration(time), style = MaterialTheme.typography.bodySmall, color = color.copy(alpha = 0.75f))
        }
    }
}
