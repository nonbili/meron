package jp.nonbili.meron.ui

import androidx.compose.runtime.staticCompositionLocalOf
import jp.nonbili.meron.shared.ContactSuggestion

/** Platform services for the current composition, provided by the root. */
val LocalPlatformServices = staticCompositionLocalOf<PlatformServices> { error("PlatformServices not provided") }

/** A file chosen by the user through a platform picker. */
data class PickedFile(
    val name: String,
    val bytes: ByteArray,
    val mimeType: String,
) {
    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is PickedFile) return false
        return name == other.name && mimeType == other.mimeType && bytes.contentEquals(other.bytes)
    }

    override fun hashCode(): Int {
        var result = name.hashCode()
        result = 31 * result + mimeType.hashCode()
        result = 31 * result + bytes.contentHashCode()
        return result
    }
}

enum class AttachmentOpenResult {
    Opened,
    Unsupported,
    Blocked,
}

/** The contacts kept on the device, which the user has to let the app read. */
interface DeviceContacts {
    /** Whether the user lets the app read them now; they may take it back in
     *  the system settings at any time. */
    fun allowed(): Boolean

    /** Asks the user, and hands [onResult] the answer on the main thread. The
     *  system answers no by itself once the user has refused for good. */
    fun requestAccess(onResult: (Boolean) -> Unit)

    /** Up to [limit] addresses whose contact's name or address matches
     *  [query]. Blocks, so never call it on the main thread. */
    fun search(
        query: String,
        limit: Int,
    ): List<ContactSuggestion>
}

/** The microphone, recording one AAC file (.m4a) at a time. Main thread only. */
interface VoiceRecorder {
    /** Whether the user lets the app record now. */
    fun allowed(): Boolean

    /** Asks the user, and hands [onResult] the answer on the main thread. The
     *  system answers no by itself once the user has refused for good. */
    fun requestAccess(onResult: (Boolean) -> Unit)

    /** Whether a recording started goes on; the system may end it by itself. */
    val running: Boolean

    /** Throws if the microphone can't be used. */
    fun start()

    /** Ends the recording and answers with the file's bytes. Throws if there is
     *  nothing to keep; the recording is over all the same. */
    fun stop(): ByteArray

    /** Ends the recording, if any, and drops it. */
    fun cancel()

    companion object {
        const val SAMPLE_RATE = 44_100
        const val BIT_RATE = 64_000
    }
}

/** Plays sounds, from a file's bytes. */
interface SoundPlayer {
    /** Throws if the system can't play it. Takes a while, so never call it on
     *  the main thread. */
    fun open(bytes: ByteArray): Sound
}

/** A sound that was opened. Main thread only. */
interface Sound {
    val durationMs: Long

    /** Back at 0 once it was played to its end. */
    val positionMs: Long

    /** The system may hold it by itself, as for a phone call. */
    val playing: Boolean

    /** Whether it failed while playing, and never plays again. */
    val broken: Boolean get() = false

    fun play()

    fun pause()

    fun seek(ms: Long)

    fun close()
}

/** Platform actions the shared UI triggers but cannot perform itself. Provided by
 *  each host (Android Activity, iOS UIViewController). */
interface PlatformServices {
    fun openUrl(url: String)

    fun tryOpenUrl(url: String): Boolean = runCatching { openUrl(url) }.isSuccess

    /** The translator built into the app; null in builds without one. */
    val mailTranslator: MailTranslator? get() = null

    /** Translates with the companion Meronpan app; null where it has no way in. */
    val meronpanTranslator: MailTranslator? get() = null

    /** Null where the host has no contacts to read. */
    val deviceContacts: DeviceContacts? get() = null

    /** Null where the host has no microphone to record with. */
    val voiceRecorder: VoiceRecorder? get() = null

    /** Null where the host plays no sounds: other apps do. */
    val soundPlayer: SoundPlayer? get() = null

    fun openOAuthUrl(
        url: String,
        callbackScheme: String,
        onCallback: (String) -> Unit,
        /** Why the browser couldn't open, blank if there is nothing to add. */
        onFailure: (String) -> Unit,
    ) {
        if (!tryOpenUrl(url)) onFailure("")
    }

    /** Listens on this device for the browser a server's OAuth sign-in sends
     *  back (http://127.0.0.1:<port>/?state=..&code=..), and hands
     *  [onRedirect] the address it came to, once, on any thread. Answers with the address to
     *  name as the redirect, or null where the host can't listen. A new call
     *  ends the listening before. */
    fun listenForOAuthRedirect(onRedirect: (String) -> Unit): OAuthRedirectListening? = null

    fun copyText(
        label: String,
        value: String,
    )

    fun copyImage(
        bytes: ByteArray,
        mimeType: String,
        label: String,
    )

    fun shareFile(
        bytes: ByteArray,
        fileName: String,
        mimeType: String,
    )

    fun openFile(
        bytes: ByteArray,
        fileName: String,
        mimeType: String,
    ): AttachmentOpenResult {
        shareFile(bytes, fileName, mimeType)
        return AttachmentOpenResult.Opened
    }

    fun saveFile(
        bytes: ByteArray,
        fileName: String,
        mimeType: String,
    )

    fun saveFile(
        bytes: ByteArray,
        fileName: String,
        mimeType: String,
        onComplete: (Result<Boolean>) -> Unit,
    ) {
        runCatching { saveFile(bytes, fileName, mimeType) }
            .onSuccess { onComplete(Result.success(true)) }
            .onFailure { onComplete(Result.failure(it)) }
    }

    fun pickFile(
        mimeTypes: List<String>,
        onPicked: (PickedFile?) -> Unit,
    )

    /** Several at once where the platform can; none when it was cancelled. */
    fun pickFiles(
        mimeTypes: List<String>,
        onPicked: (List<PickedFile>) -> Unit,
    ) = pickFile(mimeTypes) { onPicked(listOfNotNull(it)) }

    fun pickImage(onPicked: (PickedFile?) -> Unit)
}

/**
 * Controls the in-app UI language: the platform half of it.
 *
 * Persistence deliberately does *not* live here. These implementations are built
 * by the hosts, before the write-through preference store exists, so anything
 * they stored would bypass it and never reach the authoritative `settings` table.
 * The stored tag is owned by the shared UI instead; this only talks to the OS.
 */
interface LocaleController {
    /**
     * The language the OS has assigned this app. Three distinct answers:
     *
     *  * `null` — the platform has no per-app language concept (Android below 13,
     *    iOS), so the stored tag decides.
     *  * `""` — the platform *does* own the setting and the user chose "system
     *    default" there. That is an authoritative answer, not an absent one: it
     *    has to clear any language previously stored, or resetting to system in
     *    Android's settings would appear to do nothing.
     *  * a tag — the user picked that specific language at the OS level.
     */
    fun systemLanguageTag(): String?

    /** Push a language to the OS so its own resources follow it. */
    fun applySystem(tag: String)

    /**
     * The device's own language, as a BCP-47 tag such as `fr-FR`. Consulted only
     * when no language is chosen for this app — "system default" should mean the
     * device's language, not English.
     */
    fun deviceLanguageTag(): String

    fun displayName(tag: String): String
}

/** A host listening for a server sign-in's redirect at [address]. Only a
 *  redirect with the sign-in's own state, once [expect] names it, ends it. */
interface OAuthRedirectListening {
    val address: String

    fun expect(state: String)

    fun stop()
}
