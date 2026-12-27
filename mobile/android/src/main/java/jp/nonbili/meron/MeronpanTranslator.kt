package jp.nonbili.meron

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.IBinder
import jp.nonbili.meron.ui.MailTranslation
import jp.nonbili.meron.ui.MailTranslationException
import jp.nonbili.meron.ui.MailTranslationLanguage
import jp.nonbili.meron.ui.MailTranslationProblem
import jp.nonbili.meron.ui.MailTranslator
import jp.nonbili.meronpan.ITranslationService
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import java.text.Collator
import java.util.Locale
import java.util.UUID

private const val MERONPAN_PACKAGE = "jp.nonbili.meronpan"
private const val MERONPAN_SERVICE = "jp.nonbili.meronpan.TranslationService"
private const val CONNECT_TIMEOUT_MS = 15_000L

// A Binder transaction holds 1 MB, and a string takes two bytes a character.
private const val MAX_TEXT_LENGTH = 200_000

/** Translates with the Meronpan app, on the device, through the service it exports. */
internal class MeronpanTranslator(
    context: Context,
) : MailTranslator {
    private val context = context.applicationContext

    override suspend fun languages(displayLanguage: String): List<MailTranslationLanguage> {
        val tags = withService { it.request("languages") }.getJSONArray("tags")
        return mailTranslationLanguages(List(tags.length(), tags::getString), displayLanguage)
    }

    override suspend fun translate(
        text: String,
        targetLanguage: String,
        allowMeteredDownload: Boolean,
        onDownloading: () -> Unit,
    ): MailTranslation {
        if (text.length > MAX_TEXT_LENGTH) throw MailTranslationException(MailTranslationProblem.TooLong)
        return withService { service ->
            val check = service.request("check", "text" to text, "targetLanguage" to targetLanguage)
            val source = check.getString("sourceLanguage")
            if (!check.getBoolean("ready")) {
                requireNetworkForDownload(context, allowMeteredDownload)
                onDownloading()
            }
            val reply =
                service.request(
                    "translate",
                    "text" to text,
                    "targetLanguage" to targetLanguage,
                    "sourceLanguage" to source,
                    "allowMeteredDownload" to allowMeteredDownload,
                )
            MailTranslation(reply.getString("text"), source)
        }
    }

    private suspend fun <T> withService(block: suspend (ITranslationService) -> T): T {
        val connected = CompletableDeferred<ITranslationService>()
        val connection =
            object : ServiceConnection {
                override fun onServiceConnected(
                    name: ComponentName,
                    binder: IBinder,
                ) {
                    connected.complete(ITranslationService.Stub.asInterface(binder))
                }

                // A call in progress fails by itself when Meronpan's process dies.
                override fun onServiceDisconnected(name: ComponentName) = Unit
            }
        val intent = Intent().setClassName(MERONPAN_PACKAGE, MERONPAN_SERVICE)
        try {
            if (!context.bindService(intent, connection, Context.BIND_AUTO_CREATE)) {
                throw MailTranslationException(
                    if (meronpanInstalled()) MailTranslationProblem.MeronpanOutdated else MailTranslationProblem.MeronpanMissing,
                )
            }
            val service = withTimeoutOrNull(CONNECT_TIMEOUT_MS) { connected.await() } ?: error("Meronpan did not answer")
            return block(service)
        } finally {
            // Needed even when the bind failed.
            context.unbindService(connection)
        }
    }

    private fun meronpanInstalled(): Boolean = runCatching { context.packageManager.getPackageInfo(MERONPAN_PACKAGE, 0) }.isSuccess
}

/** Runs [method] in Meronpan, stopping it there too when this coroutine is cancelled. */
private suspend fun ITranslationService.request(
    method: String,
    vararg params: Pair<String, Any>,
): JSONObject {
    val requestId = UUID.randomUUID().toString()
    val payload = JSONObject(params.toMap()).put("requestId", requestId).toString()
    val reply =
        coroutineScope {
            val call = async(Dispatchers.IO) { call(method, payload) }
            try {
                call.await()
            } catch (cancelled: CancellationException) {
                withContext(NonCancellable + Dispatchers.IO) {
                    runCatching { call("cancel", JSONObject().put("requestId", requestId).toString()) }
                }
                throw cancelled
            }
        }
    return JSONObject(reply).also { json ->
        json.optString("problem").takeIf { it.isNotEmpty() }?.let { throw meronpanFailure(it) }
    }
}

private fun meronpanFailure(problem: String): Exception =
    when (problem) {
        "offline" -> MailTranslationException(MailTranslationProblem.Offline)
        "metered_download" -> MailTranslationException(MailTranslationProblem.MeteredDownload)
        "download_failed" -> MailTranslationException(MailTranslationProblem.DownloadFailed)
        "unknown_language" -> MailTranslationException(MailTranslationProblem.UnknownLanguage)
        "unsupported_language" -> MailTranslationException(MailTranslationProblem.UnsupportedLanguage)
        "too_long" -> MailTranslationException(MailTranslationProblem.TooLong)
        else -> IllegalStateException("Meronpan: $problem")
    }

/** Throws unless a language model can download now, over a metered network only when [allowMetered]. */
internal fun requireNetworkForDownload(
    context: Context,
    allowMetered: Boolean,
) {
    val connectivity = context.getSystemService(ConnectivityManager::class.java)
    val online =
        connectivity
            ?.getNetworkCapabilities(connectivity.activeNetwork)
            ?.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) == true
    // Checked first: Android calls having no network metered.
    if (connectivity == null || !online) throw MailTranslationException(MailTranslationProblem.Offline)
    if (connectivity.isActiveNetworkMetered && !allowMetered) {
        throw MailTranslationException(MailTranslationProblem.MeteredDownload)
    }
}

/** Names [tags] in [displayLanguage], then in their own language, so either finds one, and sorts them. */
internal fun mailTranslationLanguages(
    tags: List<String>,
    displayLanguage: String,
): List<MailTranslationLanguage> {
    val display = Locale.forLanguageTag(displayLanguage.replace('_', '-'))
    val collator = Collator.getInstance(display)
    return tags
        .map { tag ->
            val locale = Locale.forLanguageTag(tag)
            val name = locale.getDisplayName(display).replaceFirstChar { it.titlecase(display) }
            val native = locale.getDisplayName(locale).replaceFirstChar { it.titlecase(locale) }
            MailTranslationLanguage(tag, if (native.equals(name, ignoreCase = true)) name else "$name · $native")
        }.sortedWith(compareBy(collator) { it.name })
}
