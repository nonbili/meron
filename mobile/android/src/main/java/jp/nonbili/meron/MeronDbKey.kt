package jp.nonbili.meron

import android.content.Context
import android.content.SharedPreferences
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.io.File
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Provides the SQLCipher passphrase (64 hex chars = a raw 32-byte key) for the
 * local meron.db.
 *
 * The passphrase is random, generated once, and stored encrypted at rest: a
 * hardware-backed AES-GCM key in the Android Keystore wraps it, and only the
 * wrapped blob lives in app storage. The Keystore key material never leaves
 * secure hardware, so the passphrase cannot be recovered from the DB file or
 * the wrapped blob alone.
 *
 * The Keystore key is intentionally not gated on user authentication or device
 * unlock, so the background sync worker can open the store while the device is
 * locked.
 */
object MeronDbKey {
    private const val KEYSTORE = "AndroidKeyStore"
    private const val DB_FILE = "meron.db"
    private const val KEY_ALIAS = "meron_db_key"
    private const val PREFS = "meron_secure"
    private const val PREF_WRAPPED = "db_key_wrapped"
    private const val GCM_TAG_BITS = 128
    private const val IV_BYTES = 12
    private const val KEY_BYTES = 32

    private const val READ_ATTEMPTS = 3
    private const val READ_RETRY_MS = 200L

    /** Read or made once: the Keystore can fail later in the process's life. */
    private var known: String? = null

    /** Whether the last [get] could not read the passphrase of the database there is. */
    @Volatile
    var unreadable = false
        private set

    /**
     * The passphrase. When the stored one can't be read while there is a
     * database, that one stays stored, as the database opens with no other: the
     * core is given a passphrase that is kept nowhere, says that the store has a
     * different key, and leaves the file alone. The next start tries again.
     */
    @Synchronized
    fun get(context: Context): String {
        known?.let { return it }
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val stored = prefs.getString(PREF_WRAPPED, null)
        if (stored != null) {
            repeat(READ_ATTEMPTS) { attempt ->
                if (attempt > 0) Thread.sleep(READ_RETRY_MS)
                runCatching { unwrap(stored) }
                    .onSuccess {
                        known = it
                        unreadable = false
                        return it
                    }.onFailure { AndroidSyncDiagnosticLog.append(context, "store key unreadable: ${it.javaClass.simpleName}") }
            }
        }
        // Its key can't be read, or went with the settings that held it. One not
        // encrypted yet needs no old key, and must get a new one that is kept:
        // the core encrypts it with whatever it is given.
        if (isEncryptedStore(File(context.filesDir, DB_FILE))) {
            unreadable = true
            return randomHexKey()
        }
        val passphrase = randomHexKey()
        // On disk before the database is encrypted with it.
        store(prefs, wrap(passphrase))
        known = passphrase
        unreadable = false
        return passphrase
    }

    /**
     * Starts over with a new passphrase, for a stored one that is lost: erases
     * the databases it opened. Only once a new one is known to work, and not at
     * all when the old one can be read after all. Throws, with everything left
     * as it was stored, when the Keystore can't keep a new one either.
     */
    @Synchronized
    fun eraseAndStartOver(context: Context) {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val stored = prefs.getString(PREF_WRAPPED, null)
        val readable = stored?.let { runCatching { unwrap(it) }.getOrNull() }
        if (readable != null) {
            known = readable
            unreadable = false
            return
        }
        val passphrase = randomHexKey()
        val wrapped =
            runCatching { wrapChecked(passphrase) }.getOrElse {
                // The Keystore's own key is what broke: make another.
                KeyStore.getInstance(KEYSTORE).apply { load(null) }.deleteEntry(KEY_ALIAS)
                wrapChecked(passphrase)
            }
        // The databases first: cut short here, the next start finds none and
        // makes a new passphrase by itself.
        storedMail(context.filesDir).forEach { it.deleteRecursively() }
        // One left over would never open again, with no way back to here.
        check(storedMail(context.filesDir).isEmpty()) { "the mail on this device could not be deleted" }
        store(prefs, wrapped)
        known = passphrase
        unreadable = false
    }

    /** On disk, or not at all: a passphrase that is gone with the process would
     *  take the database encrypted with it along. */
    private fun store(
        prefs: SharedPreferences,
        wrapped: String,
    ) {
        val before = prefs.getString(PREF_WRAPPED, null)
        if (prefs.edit().putString(PREF_WRAPPED, wrapped).commit()) return
        // A failed commit still changes what is read back.
        prefs.edit().putString(PREF_WRAPPED, before).commit()
        error("the key to the mail could not be stored; is the storage full?")
    }

    private fun wrapChecked(passphrase: String): String = wrap(passphrase).also { check(unwrap(it) == passphrase) { "the keystore key does not work" } }

    private fun wrap(plaintext: String): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, secretKey())
        val iv = cipher.iv
        val ciphertext = cipher.doFinal(plaintext.toByteArray(Charsets.UTF_8))
        return Base64.encodeToString(iv + ciphertext, Base64.NO_WRAP)
    }

    private fun unwrap(stored: String): String {
        val combined = Base64.decode(stored, Base64.NO_WRAP)
        val iv = combined.copyOfRange(0, IV_BYTES)
        val ciphertext = combined.copyOfRange(IV_BYTES, combined.size)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        val key = checkNotNull(storedSecretKey()) { "no keystore key" }
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(GCM_TAG_BITS, iv))
        return String(cipher.doFinal(ciphertext), Charsets.UTF_8)
    }

    private fun storedSecretKey(): SecretKey? {
        val keyStore = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        return (keyStore.getEntry(KEY_ALIAS, null) as? KeyStore.SecretKeyEntry)?.secretKey
    }

    private fun secretKey(): SecretKey {
        storedSecretKey()?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
        generator.init(
            KeyGenParameterSpec
                .Builder(
                    KEY_ALIAS,
                    KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
                ).setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .build(),
        )
        return generator.generateKey()
    }

    private fun randomHexKey(): String {
        val bytes = ByteArray(KEY_BYTES)
        SecureRandom().nextBytes(bytes)
        return bytes.joinToString("") { "%02x".format(it) }
    }
}

/** The mail in [filesDir]: what the passphrase encrypts (the mail store, with the
 *  files SQLite keeps beside it, and the chat accounts' stores), and the
 *  attachments kept from it. */
internal fun storedMail(filesDir: File): List<File> =
    filesDir.listFiles().orEmpty().filter { file ->
        file.name.startsWith("meron.db-") || file.name in setOf("meron.db", "chat", "attachments", "secure-media")
    }

/** Whether [file] is a database that opens only with a key: a plain one, from
 *  before there were keys, says what it is in its first bytes. */
internal fun isEncryptedStore(file: File): Boolean {
    if (!file.isFile || file.length() == 0L) return false
    val plain = "SQLite format 3\u0000".toByteArray(Charsets.US_ASCII)
    val start = ByteArray(plain.size)
    val read = file.inputStream().use { it.read(start) }
    return read == plain.size && !start.contentEquals(plain)
}
