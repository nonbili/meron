package jp.nonbili.meron.ui

import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.material3.Snackbar
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput

/**
 * Shows the app's notices, which a tap dismisses. One with its own close
 * button, an error that stays until it is read, closes only from that.
 */
@Composable
internal fun MeronSnackbarHost(
    hostState: SnackbarHostState,
    modifier: Modifier = Modifier,
) {
    SnackbarHost(hostState, modifier) { data ->
        // The action button takes its own taps first.
        val tap =
            if (data.visuals.withDismissAction) {
                Modifier
            } else {
                Modifier.pointerInput(data) { detectTapGestures { data.dismiss() } }
            }
        Snackbar(data, tap)
    }
}
