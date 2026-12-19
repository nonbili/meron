package jp.nonbili.meron

import android.os.Build
import android.widget.Toast
import androidx.activity.ComponentActivity
import jp.nonbili.meron.shared.ServerApi
import jp.nonbili.meron.shared.ServerInfo
import jp.nonbili.meron.shared.ServerTransport
import jp.nonbili.meron.ui.AppProfile
import jp.nonbili.meron.ui.LOCAL_PROFILE_ID
import jp.nonbili.meron.ui.ProfileHost
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import java.util.concurrent.atomic.AtomicBoolean

/** The activity's profiles: switching one opens the activity again on it. */
class AndroidProfileHost(
    private val activity: ComponentActivity,
    private val transport: ServerTransport,
) : ProfileHost {
    private val signedOut = AtomicBoolean(false)

    override val profiles: List<AppProfile> get() = ServerProfiles.appProfiles(activity)

    // Fixed while the activity lives: switching opens it again.
    override val activeProfileId: String by lazy { ServerProfiles.activeId(activity) }

    override fun switchTo(id: String) {
        ServerProfiles.setActive(activity, id)
        activity.recreate()
    }

    override suspend fun serverInfo(url: String): ServerInfo = ServerApi(url, transport).info()

    override suspend fun addServer(
        url: String,
        name: String,
        password: String,
    ): AppProfile {
        val api = ServerApi(url, transport)
        api.info()
        val signIn = api.signIn(name, password, deviceName())
        val profile = ServerProfiles.add(activity, api.baseUrl, signIn.name, signIn.token)
        return AppProfile(profile.id, profile.url, profile.signedInAs)
    }

    override fun removeServer(id: String) {
        val wasActive = activeProfileId == id
        val (profile, token) = ServerProfiles.remove(activity, id) ?: return
        activity
            .getSharedPreferences(ServerProfiles.prefsName("meron_app", id), 0)
            .edit()
            .clear()
            .apply()
        activity
            .getSharedPreferences(ServerProfiles.prefsName("meron_kanban", id), 0)
            .edit()
            .clear()
            .apply()
        if (token != null) {
            // The token goes either way: telling the server is a courtesy, so
            // a device left signed in there is listed no longer.
            // Not the activity's scope: opening it again would cancel this.
            signOutScope.launch {
                runCatching { ServerApi(profile.url, transport).signOut(token) }
            }
        }
        if (wasActive) activity.recreate()
    }

    /** The open server profile's token stopped working: its user signed the
     *  device out, or it expired. The app opens on the local profile, and the
     *  server stays listed to sign in to again. */
    fun signedOutOfServer(server: String) {
        if (!signedOut.compareAndSet(false, true)) return
        activity.runOnUiThread {
            ServerProfiles.setActive(activity, LOCAL_PROFILE_ID)
            val message =
                generatedIcuString(activity.resourceLanguageTag(), "profiles.signedOut", mapOf("server" to server.substringAfter("://")))
            Toast.makeText(activity, message, Toast.LENGTH_LONG).show()
            activity.recreate()
        }
    }

    private companion object {
        val signOutScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    }

    private fun deviceName(): String {
        val model = Build.MODEL.orEmpty()
        val maker = Build.MANUFACTURER.orEmpty()
        return (if (model.startsWith(maker, ignoreCase = true)) model else "$maker $model").trim().take(100)
    }
}
