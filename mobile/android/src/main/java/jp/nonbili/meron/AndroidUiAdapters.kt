package jp.nonbili.meron

import android.Manifest
import android.accounts.AccountManager
import android.accounts.OperationCanceledException
import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.util.Log
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.browser.customtabs.CustomTabsIntent
import androidx.core.content.FileProvider
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import jp.nonbili.meron.ui.AttachmentOpenResult
import jp.nonbili.meron.ui.GoogleDeviceAccount
import jp.nonbili.meron.ui.GoogleDeviceAccountResult
import jp.nonbili.meron.ui.MailTranslator
import jp.nonbili.meron.ui.ManagedTokenRefresh
import jp.nonbili.meron.ui.MobileHost
import jp.nonbili.meron.ui.OAuthRedirectListening
import jp.nonbili.meron.ui.PickedFile
import jp.nonbili.meron.ui.PlatformServices
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.util.UUID

private const val PENDING_SAVE_STATE_KEY = "meron.pending-document-save"
private const val PENDING_SAVE_PATH_KEY = "path"
private val documentSaveScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

class AndroidPlatformServices(
    private val activity: ComponentActivity,
) : PlatformServices {
    private var pendingPick: ((PickedFile?) -> Unit)? = null
    private var pendingPicks: ((List<PickedFile>) -> Unit)? = null
    private val pendingSaveDir = File(activity.cacheDir, "pending-saves").apply { mkdirs() }.canonicalFile
    private var pendingSaveFile: File? =
        activity.savedStateRegistry
            .consumeRestoredStateForKey(PENDING_SAVE_STATE_KEY)
            ?.getString(PENDING_SAVE_PATH_KEY)
            ?.let(::File)
            ?.canonicalFile
            ?.takeIf { it.isFile && it.parentFile == pendingSaveDir }
    private var pendingSaveCallback: ((Result<Boolean>) -> Unit)? = null
    private var pendingSaveStarting = false

    init {
        pruneAttachmentCache(File(activity.cacheDir, ATTACHMENT_CACHE_DIR), System.currentTimeMillis())
        pendingSaveDir.listFiles()?.forEach { file ->
            if (file.canonicalFile != pendingSaveFile) file.delete()
        }
        activity.savedStateRegistry.registerSavedStateProvider(PENDING_SAVE_STATE_KEY) {
            android.os.Bundle().apply {
                pendingSaveFile?.absolutePath?.let { putString(PENDING_SAVE_PATH_KEY, it) }
            }
        }
    }

    private val openDocument =
        activity.registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            val callback = pendingPick
            pendingPick = null
            callback?.invoke(uri?.toPickedFile())
        }

    private val openDocuments =
        activity.registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
            val callback = pendingPicks ?: return@registerForActivityResult
            pendingPicks = null
            activity.lifecycleScope.launch {
                callback(withContext(Dispatchers.IO) { uris.mapNotNull { it.toPickedFile() } })
            }
        }

    private val createDocument =
        activity.registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            val staged = pendingSaveFile
            pendingSaveFile = null
            pendingSaveStarting = false
            val callback = pendingSaveCallback
            pendingSaveCallback = null
            val uri = result.data?.data
            if (result.resultCode != Activity.RESULT_OK || uri == null) {
                staged?.delete()
                callback?.invoke(Result.success(false))
                return@registerForActivityResult
            }
            if (staged == null || !staged.isFile) {
                val error = IllegalStateException("Pending document data is unavailable")
                Log.e("Meron", "Could not save document", error)
                if (callback != null) {
                    callback(Result.failure(error))
                } else {
                    Toast.makeText(activity, R.string.mobile_android_file_save_failed, Toast.LENGTH_SHORT).show()
                }
                return@registerForActivityResult
            }
            val appContext = activity.applicationContext
            documentSaveScope.launch {
                val saved =
                    runCatching {
                        withContext(Dispatchers.IO) {
                            appContext.contentResolver.openOutputStream(uri)?.use { output ->
                                staged.inputStream().use { input -> input.copyTo(output) }
                            } ?: error("Could not open the selected document")
                        }
                    }
                try {
                    saved.onFailure { Log.e("Meron", "Could not save document", it) }
                    if (callback != null && activity.lifecycle.currentState != Lifecycle.State.DESTROYED) {
                        callback(saved.map { true })
                    } else {
                        Toast
                            .makeText(
                                appContext,
                                if (saved.isSuccess) R.string.mobile_android_file_saved else R.string.mobile_android_file_save_failed,
                                Toast.LENGTH_SHORT,
                            ).show()
                    }
                } finally {
                    staged.delete()
                }
            }
        }

    override val deviceContacts = AndroidDeviceContacts(activity)

    override val voiceRecorder =
        if (activity.packageManager.hasSystemFeature(PackageManager.FEATURE_MICROPHONE)) AndroidVoiceRecorder(activity) else null

    override val soundPlayer = AndroidSoundPlayer(activity.applicationContext)

    override fun openUrl(url: String) {
        if (!tryOpenUrl(url)) Toast.makeText(activity, R.string.mobile_android_link_open_failed, Toast.LENGTH_SHORT).show()
    }

    override fun tryOpenUrl(url: String): Boolean =
        runCatching {
            activity.startActivity(
                externalViewIntent(url),
            )
        }.isSuccess

    override val mailTranslator = createAndroidMailTranslator(activity)

    override val meronpanTranslator: MailTranslator = MeronpanTranslator(activity)

    override fun openOAuthUrl(
        url: String,
        callbackScheme: String,
        onCallback: (String) -> Unit,
        onFailure: (String) -> Unit,
    ) {
        runCatching {
            CustomTabsIntent
                .Builder()
                .setShowTitle(true)
                .build()
                .launchUrl(activity, Uri.parse(url))
        }.recoverCatching {
            // No custom tab and no browser either: the custom tab's failure is the reason.
            if (!tryOpenUrl(url)) throw it
        }.onFailure {
            onFailure(it.message.orEmpty())
        }
    }

    override fun listenForOAuthRedirect(onRedirect: (String) -> Unit): OAuthRedirectListening? = OAuthRedirectListener.listen(onRedirect)

    override fun copyText(
        label: String,
        value: String,
    ) {
        val clipboard = activity.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        clipboard.setPrimaryClip(ClipData.newPlainText(label, value))
    }

    override fun copyImage(
        bytes: ByteArray,
        mimeType: String,
        label: String,
    ) {
        val extension = MimeTypeMap.getSingleton().getExtensionFromMimeType(mimeType) ?: "png"
        val name = if (label.endsWith(".$extension", ignoreCase = true)) label else "$label.$extension"
        // A path of its own: another file of that name must not take its place
        // while it is on the clipboard.
        val uri = writeBytesToAttachmentCache(activity, bytes, "${UUID.randomUUID()}-$name")
        val clipboard = activity.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        clipboard.setPrimaryClip(ClipData.newUri(activity.contentResolver, label, uri))
    }

    override fun shareFile(
        bytes: ByteArray,
        fileName: String,
        mimeType: String,
    ) {
        shareBytesViaFileProvider(activity, bytes, fileName, mimeType)
    }

    override fun openFile(
        bytes: ByteArray,
        fileName: String,
        mimeType: String,
    ): AttachmentOpenResult {
        val type = resolvedOpenMimeType(fileName, mimeType, MimeTypeMap.getSingleton()::getMimeTypeFromExtension)
        if (!isSafeAttachmentToOpen(fileName, type)) return AttachmentOpenResult.Blocked
        val uri = writeBytesToAttachmentCache(activity, bytes, fileName)
        val intent = openFileIntent(uri, type)
        return if (runCatching { activity.startActivity(intent) }.isSuccess) AttachmentOpenResult.Opened else AttachmentOpenResult.Unsupported
    }

    override fun saveFile(
        bytes: ByteArray,
        fileName: String,
        mimeType: String,
    ) {
        saveFile(bytes, fileName, mimeType) {}
    }

    override fun saveFile(
        bytes: ByteArray,
        fileName: String,
        mimeType: String,
        onComplete: (Result<Boolean>) -> Unit,
    ) {
        if (pendingSaveStarting || pendingSaveCallback != null) {
            onComplete(Result.failure(IllegalStateException("Another document save is already in progress")))
            return
        }
        pendingSaveFile?.delete()
        pendingSaveFile = null
        pendingSaveStarting = true
        activity.lifecycleScope.launch {
            val staged =
                runCatching {
                    withContext(Dispatchers.IO) {
                        File.createTempFile("document-", ".tmp", pendingSaveDir).apply { writeBytes(bytes) }
                    }
                }.getOrElse {
                    pendingSaveStarting = false
                    onComplete(Result.failure(it))
                    return@launch
                }
            pendingSaveFile = staged
            pendingSaveCallback = onComplete
            runCatching { createDocument.launch(createDocumentIntent(fileName, mimeType)) }
                .onFailure {
                    pendingSaveStarting = false
                    pendingSaveFile = null
                    pendingSaveCallback = null
                    staged.delete()
                    onComplete(Result.failure(it))
                }
        }
    }

    override fun pickFile(
        mimeTypes: List<String>,
        onPicked: (PickedFile?) -> Unit,
    ) {
        pendingPick = onPicked
        openDocument.launch(mimeTypes.ifEmpty { listOf("*/*") }.toTypedArray())
    }

    override fun pickFiles(
        mimeTypes: List<String>,
        onPicked: (List<PickedFile>) -> Unit,
    ) {
        pendingPicks = onPicked
        openDocuments.launch(mimeTypes.ifEmpty { listOf("*/*") }.toTypedArray())
    }

    override fun pickImage(onPicked: (PickedFile?) -> Unit) {
        pickFile(listOf("image/*"), onPicked)
    }

    private fun Uri.toPickedFile(): PickedFile? =
        runCatching {
            val bytes = activity.contentResolver.openInputStream(this)?.use { it.readBytes() } ?: return null
            PickedFile(
                name = activity.displayNameFor(this),
                bytes = bytes,
                mimeType = activity.contentResolver.getType(this) ?: "application/octet-stream",
            )
        }.getOrNull()
}

private fun shareBytesViaFileProvider(
    activity: ComponentActivity,
    bytes: ByteArray,
    fileName: String,
    mimeType: String,
) {
    val uri = writeBytesToAttachmentCache(activity, bytes, fileName)
    val intent =
        Intent(Intent.ACTION_SEND)
            .setType(mimeType)
            .putExtra(Intent.EXTRA_STREAM, uri)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    activity.startActivity(Intent.createChooser(intent, fileName))
}

private fun writeBytesToAttachmentCache(
    activity: ComponentActivity,
    bytes: ByteArray,
    fileName: String,
): Uri {
    val dir = File(activity.cacheDir, ATTACHMENT_CACHE_DIR).apply { mkdirs() }
    val file = File(dir, attachmentCacheName(fileName))
    file.writeBytes(bytes)
    return FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", file)
}

private const val ATTACHMENT_CACHE_DIR = "attachments"
private const val ATTACHMENT_CACHE_MS = 24 * 60 * 60 * 1000L

/** A name from a mail as one of a file in the cache: never a path out of it. */
internal fun attachmentCacheName(fileName: String): String =
    fileName
        .replace('/', '_')
        .replace('\\', '_')
        .trim()
        .takeUnless { it.isEmpty() || it == "." || it == ".." }
        ?: "meron-file"

/** Drops what was opened, shared or copied over a day ago. Not sooner: the app
 *  it was given to may still read it, and a copied image is read when pasted. */
internal fun pruneAttachmentCache(
    dir: File,
    now: Long,
) {
    dir.listFiles().orEmpty().forEach { file ->
        if (now - file.lastModified() > ATTACHMENT_CACHE_MS) file.delete()
    }
}

internal fun openFileIntent(
    uri: Uri,
    mimeType: String,
): Intent =
    Intent(Intent.ACTION_VIEW)
        .setDataAndType(uri, mimeType)
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        .apply { clipData = ClipData.newRawUri("attachment", uri) }

internal fun externalViewIntent(url: String): Intent = Intent(Intent.ACTION_VIEW, Uri.parse(url)).addCategory(Intent.CATEGORY_BROWSABLE)

internal fun createDocumentIntent(
    fileName: String,
    mimeType: String,
): Intent =
    Intent(Intent.ACTION_CREATE_DOCUMENT)
        .addCategory(Intent.CATEGORY_OPENABLE)
        .setType(mimeType)
        .putExtra(Intent.EXTRA_TITLE, fileName.ifBlank { "meron-file" })

/** The type to open a file as. Some senders label every file as generic binary,
 *  which no viewer claims, so then the extension decides. */
internal fun resolvedOpenMimeType(
    fileName: String,
    mimeType: String,
    typeForExtension: (String) -> String?,
): String {
    val mime = mimeType.substringBefore(';').trim().lowercase()
    if (mime.isNotEmpty() && mime != "application/octet-stream") return mimeType
    val extension = fileName.substringAfterLast('.', "").lowercase()
    return typeForExtension(extension) ?: "application/octet-stream"
}

internal fun isSafeAttachmentToOpen(
    fileName: String,
    mimeType: String,
): Boolean {
    val extension = fileName.substringAfterLast('.', "").lowercase()
    val mime = mimeType.substringBefore(';').trim().lowercase()
    return extension !in setOf("apk", "apks", "xapk") &&
        mime !in setOf("application/vnd.android.package-archive", "application/x-android-package")
}

internal const val NOTIFICATION_PERMISSION_REQUEST_CODE = 4001

/** One-line explanation of why libmeron_core.so failed to load, with the facts
 *  needed to diagnose a bad install from a screenshot: the loader error, the
 *  device's supported ABIs (we ship arm64-v8a and armeabi-v7a), whether the per-ABI split
 *  APK made it onto the device (lost when the app is shared/restored instead
 *  of installed from Play), and the installer package. Empty once the core is
 *  loaded. */
internal fun describeCoreLoadFailure(context: Context): String {
    if (MeronCoreNative.isLoaded()) return ""
    val error = MeronCoreNative.loadError().ifBlank { "libmeron_core.so not found" }
    val abis = Build.SUPPORTED_ABIS.joinToString(", ").ifBlank { "unknown" }
    val splits =
        context.applicationInfo.splitSourceDirs
            ?.joinToString(", ") { File(it).name }
            ?.ifBlank { null } ?: "none"
    val installer =
        runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                context.packageManager.getInstallSourceInfo(context.packageName).installingPackageName
            } else {
                @Suppress("DEPRECATION")
                context.packageManager.getInstallerPackageName(context.packageName)
            }
        }.getOrNull() ?: "unknown"
    return "$error (device ABIs: $abis; APK splits: $splits; installer: $installer)"
}

class AndroidMobileHost(
    private val activity: ComponentActivity,
    /** The open profile, whose mail the app's own events are. */
    override val profileId: String = jp.nonbili.meron.ui.LOCAL_PROFILE_ID,
) : MobileHost {
    override val deviceCore = if (profileId == jp.nonbili.meron.ui.LOCAL_PROFILE_ID) null else JniMeronCore()

    private companion object {
        const val GOOGLE_AUTH_LOG_TAG = "Meron.GoogleAuth"

        fun isGoogleAuthCancelled(error: Throwable): Boolean = error is OperationCanceledException || error.cause is OperationCanceledException
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var pendingGoogleAccountResult: ((GoogleDeviceAccountResult) -> Unit)? = null
    private val googleAccountPicker =
        activity.registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            val callback = pendingGoogleAccountResult
            pendingGoogleAccountResult = null
            val accountName = result.data?.getStringExtra(AccountManager.KEY_ACCOUNT_NAME)
            if (result.resultCode == Activity.RESULT_CANCELED) {
                lastGoogleDeviceAuthError = ""
                Log.i(GOOGLE_AUTH_LOG_TAG, "Google account picker cancelled")
                callback?.invoke(GoogleDeviceAccountResult.Cancelled)
                return@registerForActivityResult
            }
            if (result.resultCode != Activity.RESULT_OK || accountName.isNullOrBlank()) {
                val message = activity.getString(R.string.mobile_android_google_picker_no_account)
                lastGoogleDeviceAuthError = message
                Log.i(
                    GOOGLE_AUTH_LOG_TAG,
                    "Google account picker returned no account; resultCode=${result.resultCode} accountPresent=${!accountName.isNullOrBlank()}",
                )
                callback?.invoke(GoogleDeviceAccountResult.Failed(message))
                return@registerForActivityResult
            }
            Log.i(GOOGLE_AUTH_LOG_TAG, "Google account picker selected account; requesting token")
            lastGoogleDeviceAuthError = ""
            scope.launch {
                runCatching {
                    val token = GoogleAccountManagerAuth.interactiveToken(activity, accountName)
                    Log.i(GOOGLE_AUTH_LOG_TAG, "Google AccountManager token request succeeded")
                    val profile = GoogleAccountManagerAuth.fetchUserProfile(token)
                    val expiresAt = System.currentTimeMillis() / 1000L + GoogleAccountManagerAuth.TOKEN_LIFETIME_SECONDS
                    GoogleAccountManagerAuth.register(activity, accountName.trim().lowercase(), accountName)
                    GoogleDeviceAccount(
                        email = accountName,
                        displayName = profile.name,
                        avatarUrl = profile.pictureUrl,
                        accessToken = token,
                        expiresAtEpochSeconds = expiresAt,
                    )
                }.onSuccess {
                    callback?.invoke(GoogleDeviceAccountResult.Connected(it))
                }.onFailure {
                    if (isGoogleAuthCancelled(it)) {
                        lastGoogleDeviceAuthError = ""
                        Log.i(GOOGLE_AUTH_LOG_TAG, "Google AccountManager token request cancelled")
                        callback?.invoke(GoogleDeviceAccountResult.Cancelled)
                        return@onFailure
                    }
                    lastGoogleDeviceAuthError =
                        it.message?.takeIf { message -> message.isNotBlank() }
                            ?: it::class.simpleName
                            ?: activity.getString(R.string.mobile_android_google_token_failed)
                    Log.w(GOOGLE_AUTH_LOG_TAG, "Google AccountManager token request failed; falling back to browser", it)
                    AndroidSyncDiagnosticLog.appendRedacted(
                        activity,
                        "$GOOGLE_AUTH_LOG_TAG token request failed; falling back to browser: ${it.message}",
                    )
                    callback?.invoke(GoogleDeviceAccountResult.Failed(lastGoogleDeviceAuthError))
                }
            }
        }

    override val outlookRedirectUri: String = BuildConfig.MERON_OUTLOOK_REDIRECT_URI
    override val googleClientId: String = BuildConfig.MERON_GOOGLE_CLIENT_ID
    override val googleRedirectUri: String = BuildConfig.MERON_GOOGLE_REDIRECT_URI
    override val googleTokenUrl: String = BuildConfig.MERON_GOOGLE_TOKEN_URL

    /**
     * Only when a `com.google` authenticator is installed (Play services or
     * microG). Without one the system account picker finishes at once with
     * RESULT_CANCELED, which is indistinguishable from the user backing out,
     * so sign-in must start in the browser instead.
     */
    override val supportsGoogleDeviceAuth: Boolean
        get() = GoogleAccountManagerAuth.hasAuthenticator(activity)
    override var lastGoogleDeviceAuthError: String = ""
        private set
    override val packageName: String = activity.packageName
    override val appVersionName: String =
        activity.packageManager
            .getPackageInfo(activity.packageName, 0)
            .versionName
            .orEmpty()
    override val coreProtocolVersion: Int = MeronCoreNative.protocolVersion()

    override val coreLoadDiagnostics: String = describeCoreLoadFailure(activity)

    override fun notificationsEnabled(): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == android.content.pm.PackageManager.PERMISSION_GRANTED

    override fun requestNotificationPermission() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), NOTIFICATION_PERMISSION_REQUEST_CODE)
        }
    }

    override fun syncLiveMailPush(enabled: Boolean) {
        AndroidMailPushService.sync(activity)
    }

    override fun syncBackgroundRefresh(enabled: Boolean) {
        AndroidBackgroundSyncScheduler.sync(activity, enabled)
    }

    override fun runBackgroundRefreshOnce() {
        AndroidBackgroundSyncScheduler.runOnce(activity)
    }

    override fun readDiagnosticLog(): String = AndroidSyncDiagnosticLog.read(activity)

    override fun shareDiagnosticLog() {
        activity.lifecycleScope.launch {
            val body =
                withContext(Dispatchers.IO) { AndroidSyncDiagnosticLog.read(activity) }.ifBlank {
                    "No log entries recorded yet. Try again after the next sync."
                }
            val disclosure =
                "Account emails below are masked to only the first letter and domain (e.g. j***@gmail.com).\n" +
                    "Review before sharing.\n\n"
            shareBytesViaFileProvider(activity, (disclosure + body).toByteArray(), "meron-sync-log.txt", "text/plain")
        }
    }

    override fun shareText(text: String) {
        val intent = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text)
        activity.startActivity(Intent.createChooser(intent, null))
    }

    override fun pendingCrashReport(): String = AndroidCrashLog.pending(activity)

    override fun clearPendingCrashReport() {
        AndroidCrashLog.clearPending(activity)
    }

    override fun notifyNewMail(detailJson: String) {
        AndroidNotificationService.notifyNewMail(activity, JSONObject(detailJson), profileId)
    }

    override fun connectGoogleDeviceAccount(onResult: (GoogleDeviceAccountResult) -> Unit) {
        lastGoogleDeviceAuthError = ""
        Log.i(GOOGLE_AUTH_LOG_TAG, "Launching Google account picker")
        pendingGoogleAccountResult = onResult
        googleAccountPicker.launch(GoogleAccountManagerAuth.chooseAccountIntent())
    }

    override suspend fun refreshManagedGoogleToken(
        accountId: String,
        force: Boolean,
    ): ManagedTokenRefresh =
        when (val refresh = GoogleAccountManagerAuth.mintIfNeeded(activity, accountId, skipIfFresh = !force)) {
            GoogleAccountManagerAuth.TokenRefresh.NotNeeded -> {
                ManagedTokenRefresh.NotNeeded
            }

            GoogleAccountManagerAuth.TokenRefresh.StillFresh -> {
                ManagedTokenRefresh.StillFresh
            }

            is GoogleAccountManagerAuth.TokenRefresh.Refreshed -> {
                ManagedTokenRefresh.Refreshed(
                    accessToken = refresh.token,
                    expiresAtEpochSeconds = refresh.expiresAt,
                )
            }

            GoogleAccountManagerAuth.TokenRefresh.Failed -> {
                ManagedTokenRefresh.Failed
            }

            GoogleAccountManagerAuth.TokenRefresh.TransientError -> {
                ManagedTokenRefresh.TransientError
            }
        }

    override fun recordManagedGoogleExpiry(
        accountId: String,
        expiresAtEpochSeconds: Long,
    ) {
        GoogleAccountManagerAuth.recordExpiry(activity, accountId, expiresAtEpochSeconds)
    }

    override fun isManagedGoogleAccount(accountId: String): Boolean = GoogleAccountManagerAuth.managedAccountName(activity, accountId) != null

    override fun forgetManagedGoogleAccount(accountId: String) {
        GoogleAccountManagerAuth.unregister(activity, accountId)
    }
}
