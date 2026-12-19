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

    // Compose state, read again after each change here.
    private var profileList by mutableStateOf(ServerProfiles.appProfiles(activity))

    override val profiles: List<AppProfile> get() = profileList

    // Fixed while the activity lives: switching opens it again.
    override val activeProfileId: String by lazy { ServerProfiles.activeId(activity) }

    override fun switchTo(id: String) {
        ServerProfiles.setActive(activity, id)
        activity.recreate()
    }

    override suspend fun serverInfo(url: String): ServerInfo = ServerApi(url, transport).info()

    override suspend fun addServer(
        url: String,
        user: String,
        password: String,
        name: String,
    ): AppProfile {
        val api = ServerApi(url, transport)
        val info = api.info()
        val signIn = api.signIn(user, password, deviceName())
        val profile = ServerProfiles.add(activity, api.baseUrl, signIn.name, signIn.token, name, info.name.trim().take(MAX_SERVER_NAME))
        profileList = ServerProfiles.appProfiles(activity)
        return AppProfile(profile.id, profile.url, profile.signedInAs, profile.name, profile.serverName)
    }

    override fun renameServer(
        id: String,
        name: String,
    ) {
        ServerProfiles.rename(activity, id, name)
        profileList = ServerProfiles.appProfiles(activity)
    }

    override fun removeServer(id: String) {
        val wasActive = activeProfileId == id
        val (profile, token) = ServerProfiles.remove(activity, id) ?: return
        profileList = ServerProfiles.appProfiles(activity)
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
    fun signedOutOfServer(id: String) {
        if (!signedOut.compareAndSet(false, true)) return
        activity.runOnUiThread {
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
