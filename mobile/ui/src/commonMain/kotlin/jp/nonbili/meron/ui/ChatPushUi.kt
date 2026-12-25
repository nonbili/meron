package jp.nonbili.meron.ui

import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable

/** Have accounts stay connected while the app is in the background, or not. */
internal fun MeronMobileState.setLivePush(on: Boolean) {
    liveMailPushEnabled = on
    saveAppBoolean(prefs, LIVE_MAIL_PUSH_PREF, on)
    mobileHost.syncLiveMailPush(on)
}

/** Whether to ask, once, if chats should stay connected: without that, messages
 *  come late, and nothing says why. */
internal val MeronMobileState.offersLivePush
    get() =
        mobileHost.supportsBackgroundPush &&
            // A server stays connected instead, and pushes.
            core.remote == null &&
            !liveMailPushEnabled &&
            !chatPushAsked &&
            chats.accounts.any { !it.paused && !it.signedOut }

internal fun MeronMobileState.answerLivePush(on: Boolean) {
    chatPushAsked = true
    saveAppBoolean(prefs, CHAT_PUSH_ASKED_PREF, true)
    if (!on) return
    setLivePush(true)
    // It is of no use without them.
    if (!notificationPermissionGranted) {
        mobileHost.requestNotificationPermission()
        notificationPermissionGranted = mobileHost.notificationsEnabled()
    }
}

@Composable
internal fun LivePushDialog(state: MeronMobileState) {
    MeronAlertDialog(
        onDismissRequest = { state.answerLivePush(false) },
        title = { Text(chatText("livePushTitle")) },
        text = { Text(chatText("livePushText")) },
        confirmButton = { TextButton(onClick = { state.answerLivePush(true) }) { Text(chatText("livePushOn")) } },
        dismissButton = { TextButton(onClick = { state.answerLivePush(false) }) { Text(tr("crypto.notNow")) } },
    )
}
