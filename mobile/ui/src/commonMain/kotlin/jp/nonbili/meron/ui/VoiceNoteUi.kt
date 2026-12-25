package jp.nonbili.meron.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.keepScreenOn
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import jp.nonbili.meron.shared.DraftAttachment
import kotlinx.coroutines.delay

private const val VOICE_NOTE_TICK_MS = 200L

/** Recording a voice note into the message being written. */
internal class VoiceNoteInput(
    val notes: VoiceNotes,
    /** The message it goes to; a note under way ends when this changes. */
    val target: String,
    /** Drops the note if its message is no longer the one being written. */
    private val onRecorded: (DraftAttachment) -> Unit,
    /** Saves the message at once, as the app may not come back to it. */
    val save: () -> Unit = {},
) {
    fun start() = notes.start(onRecorded)
}

/** Keeps a note's time, and ends it with the message or the app out of sight. */
@Composable
internal fun VoiceNoteEffects(input: VoiceNoteInput) {
    val notes = input.notes
    DisposableEffect(notes, input.target) {
        onDispose { notes.leave() }
    }
    // The system silences the microphone of an app in the background.
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) {
        val recording = notes.recording
        notes.leave()
        if (recording) input.save()
    }
    LaunchedEffect(notes, notes.recording) {
        while (notes.recording) {
            delay(VOICE_NOTE_TICK_MS)
            notes.tick()
        }
    }
}

@Composable
internal fun VoiceNoteMenuItem(
    enabled: Boolean,
    onClick: () -> Unit,
) {
    DropdownMenuItem(
        text = { Text(tr("composer.voiceNote.record")) },
        leadingIcon = { Icon(Icons.Filled.Mic, contentDescription = null) },
        enabled = enabled,
        onClick = onClick,
    )
}

/** The note under way: how long it is, dropping it, and attaching or sending it. */
@Composable
internal fun VoiceNoteStrip(
    notes: VoiceNotes,
    modifier: Modifier = Modifier,
    /** In place of attaching it. */
    onSend: (() -> Unit)? = null,
) {
    val recordingLabel = tr("composer.voiceNote.recording")
    // A screen that turns off would end the note.
    Row(modifier.keepScreenOn(), verticalAlignment = Alignment.CenterVertically) {
        Box(
            Modifier
                .padding(start = 12.dp, end = 8.dp)
                .size(10.dp)
                .background(MaterialTheme.colorScheme.error, CircleShape)
                .semantics { contentDescription = recordingLabel },
        )
        Text(voiceNoteTime(notes.elapsedMs), style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
        IconButton(onClick = notes::cancel, modifier = Modifier.size(40.dp)) {
            Icon(
                Icons.Filled.Delete,
                contentDescription = tr("composer.voiceNote.discard"),
                modifier = Modifier.size(20.dp),
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        if (onSend != null) {
            FilledIconButton(onClick = onSend, modifier = Modifier.padding(start = 4.dp).size(40.dp)) {
                Icon(Icons.AutoMirrored.Filled.Send, contentDescription = chatText("send"), modifier = Modifier.size(20.dp))
            }
        } else {
            FilledIconButton(
                onClick = notes::finish,
                modifier = Modifier.padding(start = 4.dp).size(40.dp),
                colors =
                    IconButtonDefaults.filledIconButtonColors(
                        containerColor = MaterialTheme.colorScheme.error,
                        contentColor = MaterialTheme.colorScheme.onError,
                    ),
            ) {
                Icon(Icons.Filled.Stop, contentDescription = tr("composer.voiceNote.finish"), modifier = Modifier.size(20.dp))
            }
        }
    }
}

internal fun voiceNoteTime(ms: Long): String {
    val seconds = ms / 1000
    return "${seconds / 60}:${(seconds % 60).toString().padStart(2, '0')}"
}
