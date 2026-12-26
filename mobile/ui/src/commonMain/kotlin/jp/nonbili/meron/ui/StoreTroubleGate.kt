package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTag
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Why this device's mail can't be opened, for [StoreTroubleGate]. */
sealed interface StoreTrouble {
    /** The device doesn't give the key of the store there is. */
    data object KeyUnreadable : StoreTrouble

    /** The key of a new store can't be put away, so none is made. */
    data object KeyNotStored : StoreTrouble

    /** The app has no mail engine that runs here; [detail] is for a report. */
    data class EngineMissing(
        val detail: String,
    ) : StoreTrouble
}

/**
 * Shows [content] unless there is [trouble]: then it says what is wrong first,
 * where the app would otherwise look as if it had no accounts.
 *
 * [onRetry] starts the app again, after which the host names the trouble anew.
 * [onErase] erases the store that can't be opened, off the main thread.
 */
@Composable
fun StoreTroubleGate(
    trouble: StoreTrouble?,
    prefs: AppPreferences,
    locale: LocaleController,
    onRetry: () -> Unit,
    onErase: () -> Unit,
    content: @Composable () -> Unit,
) {
    // A server's profile works without the engine, so it isn't in the way for long.
    var engineMissingSeen by rememberSaveable { mutableStateOf(false) }
    when {
        trouble is StoreTrouble.KeyUnreadable -> {
            GateSurface(prefs, locale) { KeyUnreadableDialog(onRetry, onErase) }
        }

        trouble is StoreTrouble.KeyNotStored -> {
            GateSurface(prefs, locale) { KeyNotStoredDialog(onRetry) }
        }

        trouble is StoreTrouble.EngineMissing && !engineMissingSeen -> {
            GateSurface(prefs, locale) { EngineMissingDialog(trouble.detail) { engineMissingSeen = true } }
        }

        else -> {
            content()
        }
    }
}

@Composable
private fun KeyUnreadableDialog(
    onRetry: () -> Unit,
    onErase: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var confirming by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    if (confirming) {
        MeronAlertDialog(
            onDismissRequest = { if (!busy) confirming = false },
            modifier = Modifier.semantics { testTag = "store-erase-dialog" },
            title = { Text(tr("store.keyLost.confirmTitle")) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(tr("store.keyLost.confirmMessage"))
                    error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                }
            },
            confirmButton = {
                TextButton(
                    enabled = !busy,
                    onClick = {
                        busy = true
                        error = null
                        scope.launch {
                            runCatching { withContext(ioDispatcher) { onErase() } }
                                .onSuccess { onRetry() }
                                .onFailure { error = it.message ?: it.toString() }
                            busy = false
                        }
                    },
                ) {
                    if (busy) CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                    Text(tr("store.keyLost.erase"), color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                TextButton(onClick = { confirming = false }, enabled = !busy) { Text(tr("buttons.cancel")) }
            },
        )
        return
    }
    MeronAlertDialog(
        // Nothing can load without the key, so it can't be dismissed.
        onDismissRequest = {},
        modifier = Modifier.semantics { testTag = "store-key-dialog" },
        title = { Text(tr("store.keyLost.title")) },
        text = { Text(tr("store.keyLost.message")) },
        confirmButton = {
            Column(horizontalAlignment = Alignment.End) {
                TextButton(onClick = onRetry) { Text(tr("updates.retry")) }
                TextButton(onClick = { confirming = true }) {
                    Text(tr("store.keyLost.erase"), color = MaterialTheme.colorScheme.error)
                }
            }
        },
    )
}

@Composable
private fun KeyNotStoredDialog(onRetry: () -> Unit) {
    MeronAlertDialog(
        onDismissRequest = {},
        modifier = Modifier.semantics { testTag = "store-key-not-stored-dialog" },
        title = { Text(tr("store.keyLost.title")) },
        text = { Text(tr("store.keyNotStored.message")) },
        confirmButton = {
            TextButton(onClick = onRetry) { Text(tr("updates.retry")) }
        },
    )
}

@Composable
private fun EngineMissingDialog(
    detail: String,
    onContinue: () -> Unit,
) {
    MeronAlertDialog(
        onDismissRequest = onContinue,
        modifier = Modifier.semantics { testTag = "engine-missing-dialog" },
        title = { Text(tr("store.engineMissing.title")) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(tr("store.engineMissing.message"))
                if (detail.isNotBlank()) Text(detail, style = MaterialTheme.typography.bodySmall)
            }
        },
        confirmButton = {
            TextButton(onClick = onContinue) { Text(tr("profiles.continue")) }
        },
    )
}
