package jp.nonbili.meron

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import jp.nonbili.meron.ui.AppProfile
import jp.nonbili.meron.ui.LOCAL_PROFILE_ID
import org.json.JSONArray
import org.json.JSONObject
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** A server profile: a Meron server this device signed in to. */
data class ServerProfile(
    val id: String,
    val url: String,
    val signedInAs: String,
    /** What the user named it; empty for the server's own name. */
    val name: String = "",
    /** What the server's administrator named it, as it said at sign-in. */
    val serverName: String = "",
)

/**
 * The server profiles this device keeps, and which profile is open. Each
 * server's device token is the way into the user's mail there, so it is kept
 * wrapped by a key in the Android Keystore, as the local store's key is.
 */
object ServerProfiles {
    private const val PREFS = "meron_profiles"
    private const val SERVERS = "servers"
    private const val ACTIVE = "active"
    private const val KEYSTORE = "AndroidKeyStore"
    private const val KEY_ALIAS = "meron_server_tokens"
    private const val GCM_TAG_BITS = 128
    private const val IV_BYTES = 12

    fun list(context: Context): List<ServerProfile> = entries(context).map { it.first }

    /** The open server profile and its token, or null for the local one. */
    @Synchronized
    fun active(context: Context): Pair<ServerProfile, String>? {
        val id = prefs(context).getString(ACTIVE, LOCAL_PROFILE_ID) ?: LOCAL_PROFILE_ID
        if (id == LOCAL_PROFILE_ID) return null
        val (profile, wrapped) = entries(context).firstOrNull { it.first.id == id } ?: return null
        val token = runCatching { unwrap(wrapped) }.getOrNull() ?: return null
        return profile to token
    }

    /** The profile the app opens: the local one too when the active
     *  server's token can't be read, as [active] has it. */
    fun activeId(context: Context): String = active(context)?.first?.id ?: LOCAL_PROFILE_ID

    fun setActive(
        context: Context,
        id: String,
    ) {
        prefs(context).edit().putString(ACTIVE, id).commit()
    }

    /** Keeps a server the device signed in to, as the user's profile there:
     *  one per server and user, so signing in again replaces the token. */
    @Synchronized
    fun add(
        context: Context,
        url: String,
        signedInAs: String,
        token: String,
        name: String,
        serverName: String,
    ): ServerProfile {
        val all = entries(context)
        val same = all.firstOrNull { it.first.url == url && it.first.signedInAs == signedInAs }
        // Signing in again keeps the profile's id, and with it the app state
        // stored under it; a name left empty keeps the one it had.
        val profile =
            same?.first?.copy(name = name.ifBlank { same.first.name }, serverName = serverName)
                ?: ServerProfile(id = "server-" + randomId(), url = url, signedInAs = signedInAs, name = name, serverName = serverName)
        val wrapped = wrap(token)
        save(context, all.map { if (it == same) profile to wrapped else it } + listOfNotNull((profile to wrapped).takeIf { same == null }))
        return profile
    }

    /** Names [id] [name]; empty, it goes by the server's name again. */
    @Synchronized
    fun rename(
        context: Context,
        id: String,
        name: String,
    ) {
        save(context, entries(context).map { if (it.first.id == id) it.first.copy(name = name) to it.second else it })
    }

    /** Forgets [id], and returns its token, to give up on the server. */
    @Synchronized
    fun remove(
        context: Context,
        id: String,
    ): Pair<ServerProfile, String?>? {
        val all = entries(context)
        val removed = all.firstOrNull { it.first.id == id } ?: return null
        save(context, all - removed)
        // The stored choice itself: activeId no longer finds the profile.
        if (prefs(context).getString(ACTIVE, LOCAL_PROFILE_ID) == id) setActive(context, LOCAL_PROFILE_ID)
        return removed.first to runCatching { unwrap(removed.second) }.getOrNull()
    }

    /** Every profile, the local one first, as the profile list shows them. */
    fun appProfiles(context: Context): List<AppProfile> =
        listOf(AppProfile(LOCAL_PROFILE_ID, "", "")) +
            list(context).map { AppProfile(it.id, it.url, it.signedInAs, it.name, it.serverName) }

    /** The preferences file of [id]'s app state: the local profile keeps the
     *  one it always had. */
    fun prefsName(
        base: String,
        id: String,
    ): String = if (id == LOCAL_PROFILE_ID) base else "${base}_$id"

    private fun prefs(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    private fun entries(context: Context): List<Pair<ServerProfile, String>> {
        val raw = prefs(context).getString(SERVERS, null) ?: return emptyList()
        return runCatching {
            val array = JSONArray(raw)
            (0 until array.length()).map { index ->
                val item = array.getJSONObject(index)
                ServerProfile(
                    id = item.getString("id"),
                    url = item.getString("url"),
                    signedInAs = item.optString("signed_in_as"),
                    name = item.optString("name"),
                    serverName = item.optString("server_name"),
                ) to item.getString("token")
            }
        }.getOrDefault(emptyList())
    }

    private fun save(
        context: Context,
        entries: List<Pair<ServerProfile, String>>,
    ) {
        val array = JSONArray()
        for ((profile, wrapped) in entries) {
            array.put(
                JSONObject()
                    .put("id", profile.id)
                    .put("url", profile.url)
                    .put("signed_in_as", profile.signedInAs)
                    .put("name", profile.name)
                    .put("server_name", profile.serverName)
                    .put("token", wrapped),
            )
        }
        prefs(context).edit().putString(SERVERS, array.toString()).commit()
    }

    private fun randomId(): String {
        val bytes = ByteArray(8)
        SecureRandom().nextBytes(bytes)
        return bytes.joinToString("") { "%02x".format(it) }
    }

    private fun wrap(plaintext: String): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, secretKey())
        return Base64.encodeToString(cipher.iv + cipher.doFinal(plaintext.toByteArray(Charsets.UTF_8)), Base64.NO_WRAP)
    }

    private fun unwrap(stored: String): String {
        val combined = Base64.decode(stored, Base64.NO_WRAP)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, secretKey(), GCMParameterSpec(GCM_TAG_BITS, combined.copyOfRange(0, IV_BYTES)))
        return String(cipher.doFinal(combined.copyOfRange(IV_BYTES, combined.size)), Charsets.UTF_8)
    }

    private fun secretKey(): SecretKey {
        val keyStore = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        (keyStore.getEntry(KEY_ALIAS, null) as? KeyStore.SecretKeyEntry)?.let { return it.secretKey }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
        generator.init(
            KeyGenParameterSpec
                .Builder(KEY_ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .build(),
        )
        return generator.generateKey()
    }
}
