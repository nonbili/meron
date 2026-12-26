package jp.nonbili.meron

import android.os.Build
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import jp.nonbili.meron.shared.ServerApi
import jp.nonbili.meron.shared.ServerInfo
import jp.nonbili.meron.shared.ServerTransport
import jp.nonbili.meron.ui.AppProfile
import jp.nonbili.meron.ui.LOCAL_PROFILE_ID
import jp.nonbili.meron.ui.ProfileHost
import jp.nonbili.meron.ui.ServerPushStatus
import jp.nonbili.meron.ui.unsentMailPref
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean

/** The activity's profiles: switching one opens the activity again on it. */
class AndroidProfileHost(
    private val activity: ComponentActivity,
    private val transport: ServerTransport,
) : ProfileHost {
    private val signedOut = AtomicBoolean(false)

    // Compose state, read again after each change here.
    private var profileList by mutableStateOf(ServerProfiles.appProfiles(activity))

    override val profiles: List<AppProfile> get() = profileList

    // Fixed while the activity lives: switching opens it again.
    override val activeProfileId: String by lazy { ServerProfiles.activeId(activity) }

    override fun switchTo(id: String) {
        // Once: the activity opens again on the profile chosen, whoever else
        // asks for it in the meantime.
        if (switching) return
        switching = true
        ServerProfiles.setActive(activity, id)
        activity.recreate()
    }

    private var switching = false

    override suspend fun serverInfo(url: String): ServerInfo = ServerApi(url, transport).info()

    override suspend fun addServer(
        url: String,
        user: String,
        password: String,
        name: String,
        into: String?,
    ): AppProfile {
        val api = ServerApi(url, transport)
        val info = api.info()
        val signIn = api.signIn(user, password, deviceName())
        val before = into?.let { ServerProfiles.identity(activity, it) }
        val added =
            ServerProfiles.add(activity, api.baseUrl, signIn.name, signIn.token, name, info.name.trim().take(MAX_SERVER_NAME), into)
        // The tokens this one replaces: the profile's own before, and a
        // duplicate's, which goes with its app state.
        added.previous?.let { (profile, token) -> signOutLater(profile.url, token) }
        added.displaced.forEach { (profile, token) ->
            ServerPush.forget(activity, profile.id)
            AndroidNotificationService.cancelProfile(activity, profile.id)
            forgetAppState(profile.id)
            signOutLater(profile.url, token)
        }
        profileList = ServerProfiles.appProfiles(activity)
        val profile = added.profile
        // Signed in as someone else, or elsewhere: its rows are another's mail.
        if (before != null && before != ServerProfiles.identity(activity, profile.id)) {
            AndroidNotificationService.cancelProfile(activity, profile.id)
            // A new endpoint too, so what is still on its way to the old
            // one is never shown as the new identity's.
            ServerPush.forget(activity, profile.id)
        }
        // Pushed to under its own id, signed in with the new token; the
        // settings know at once whether it pushes at all.
        ServerPush.setPushes(activity, profile.id, !info.push?.vapidKey.isNullOrBlank())
        ServerPush.sync(activity)
        // The open profile displaced: what replaced it opens in its place,
        // not the revoked token it ran on.
        if (added.displaced.any { it.first.id == activeProfileId }) switchTo(profile.id)
        return AppProfile(profile.id, profile.url, profile.signedInAs, profile.name, profile.serverName)
    }

    override fun renameServer(
        id: String,
        name: String,
    ) {
        ServerProfiles.rename(activity, id, name)
        profileList = ServerProfiles.appProfiles(activity)
    }

    override val pushRevision: Int get() = ServerPush.revision

    override fun pushStatus(): ServerPushStatus? = ServerPush.status(activity)

    override fun fixPush(onChanged: () -> Unit) = ServerPush.fix(activity, onChanged)

    override fun removeServer(id: String) {
        val wasActive = activeProfileId == id
        val (profile, token) = ServerProfiles.remove(activity, id) ?: return
        profileList = ServerProfiles.appProfiles(activity)
        ServerPush.forget(activity, id)
        AndroidNotificationService.cancelProfile(activity, id)
        forgetAppState(id)
        forgetUnsentMail(id)
        signOutLater(profile.url, token)
        if (wasActive) activity.recreate()
    }

    private fun forgetAppState(id: String) {
        for (base in listOf("meron_app", "meron_kanban")) {
            activity
                .getSharedPreferences(ServerProfiles.prefsName(base, id), 0)
                .edit()
                .clear()
                .apply()
        }
    }

    /** The mail that never reached that server is of no use without it. */
    private fun forgetUnsentMail(id: String) {
        signOutScope.launch {
            val params = JSONObject().put("key", unsentMailPref(id)).put("value", JSONObject.NULL)
            runCatching { JniMeronCore().invoke("app.prefsSet", params.toString()) }
        }
    }

    /** Tells the server at [url] the device gave up [token]. The token goes
     *  either way: telling the server is a courtesy, so a device left signed
     *  in there is listed no longer. */
    private fun signOutLater(
        url: String,
        token: String?,
    ) {
        if (token == null) return
        // Not the activity's scope: opening it again would cancel this.
        signOutScope.launch {
            runCatching { ServerApi(url, transport).signOut(token) }
        }
    }

    /** The open server profile's token stopped working: its user signed the
     *  device out, or it expired. The app opens on the local profile, and the
     *  server stays listed to sign in to again. */
    fun signedOutOfServer(
        id: String,
        token: String,
    ) {
        if (!signedOut.compareAndSet(false, true)) return
        activity.runOnUiThread {
            // Signed in again since, which gave up this token: nothing to do,
            // the activity is opening again on the new one.
            // A background task may have found the token refused first, and
            // cleared it already: the profile is signed out all the same.
            // Not one removed or displaced since, nor once another is chosen.
            val cleared = ServerProfiles.signedOut(activity, id, token) || ServerProfiles.chosenButSignedOut(activity, id)
            if (!cleared) return@runOnUiThread
            ServerPush.forget(activity, id)
            AndroidNotificationService.cancelProfile(activity, id)
            ServerProfiles.setActive(activity, LOCAL_PROFILE_ID)
            val label = profileList.firstOrNull { it.id == id }?.serverLabel.orEmpty()
            val message = generatedIcuString(activity.resourceLanguageTag(), "profiles.signedOut", mapOf("server" to label))
            Toast.makeText(activity, message, Toast.LENGTH_LONG).show()
            activity.recreate()
        }
    }

    private companion object {
        val signOutScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

        /** The longest server name kept: a label, not a description. */
        const val MAX_SERVER_NAME = 60
    }

    private fun deviceName(): String {
        val model = Build.MODEL.orEmpty()
        val maker = Build.MANUFACTURER.orEmpty()
        return (if (model.startsWith(maker, ignoreCase = true)) model else "$maker $model").trim().take(100)
    }
}
