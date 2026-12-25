package jp.nonbili.meron

import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.ServerFile
import jp.nonbili.meron.shared.ServerReply
import jp.nonbili.meron.shared.ServerSignedOutException
import jp.nonbili.meron.shared.ServerTransport
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.net.UnknownHostException
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

/** How a server profile reaches its server: plain HttpURLConnection, which
 *  checks HTTPS certificates as the system does. */
class HttpServerTransport : ServerTransport {
    override suspend fun post(
        url: String,
        bodyJson: String?,
        token: String?,
        slow: Boolean,
    ): ServerReply =
        withContext(Dispatchers.IO) {
            retryingLookup { request(url, "POST", bodyJson, token, if (slow) SLOW_READ_TIMEOUT_MS else READ_TIMEOUT_MS) }
        }

    override suspend fun get(url: String): ServerReply =
        withContext(Dispatchers.IO) {
            retryingLookup { request(url, "GET", null, null, INFO_TIMEOUT_MS) }
        }

    override suspend fun fetch(
        url: String,
        token: String,
    ): ServerFile =
        withContext(Dispatchers.IO) {
            retryingLookup {
                val connection = open(url, "GET", token, READ_TIMEOUT_MS)
                try {
                    val status = connection.responseCode
                    val bytes = if (status == HttpURLConnection.HTTP_OK) connection.inputStream.use { it.readBytes() } else ByteArray(0)
                    ServerFile(status, bytes)
                } finally {
                    connection.disconnect()
                }
            }
        }

    override suspend fun upload(
        url: String,
        bytes: ByteArray,
        mime: String,
        token: String,
    ): ServerReply =
        withContext(Dispatchers.IO) {
            retryingLookup {
                val connection = open(url, "POST", token, READ_TIMEOUT_MS)
                try {
                    connection.doOutput = true
                    connection.setFixedLengthStreamingMode(bytes.size)
                    connection.setRequestProperty("Content-Type", mime.ifBlank { "application/octet-stream" })
                    connection.outputStream.use { it.write(bytes) }
                    reply(connection)
                } finally {
                    connection.disconnect()
                }
            }
        }

    override fun stream(
        url: String,
        token: String,
        onData: (String) -> Unit,
        onEnd: (Throwable?) -> Unit,
    ): CloseableHandle {
        val closed = AtomicBoolean(false)
        val connection = AtomicReference<HttpURLConnection?>(null)
        val thread =
            Thread({
                var backoffMs = MIN_BACKOFF_MS
                var failure: Throwable? = null
                // Of the last event that has an id, a reminder's: the server
                // sends again those since, lost with a stream that dropped.
                var lastEvent = ""
                while (!closed.get()) {
                    try {
                        val opened = open(url, "GET", token, STREAM_READ_TIMEOUT_MS)
                        connection.set(opened)
                        // Closed meanwhile, past the handle's disconnect.
                        if (closed.get()) break
                        opened.setRequestProperty("Accept", "text/event-stream")
                        if (lastEvent.isNotEmpty()) opened.setRequestProperty("Last-Event-ID", lastEvent)
                        when (opened.responseCode) {
                            HttpURLConnection.HTTP_OK -> {
                                backoffMs = MIN_BACKOFF_MS
                                opened.inputStream.bufferedReader().useLines { lines ->
                                    for (line in lines) {
                                        if (closed.get()) break
                                        if (line.startsWith("data:")) onData(line.removePrefix("data:").trim())
                                        if (line.startsWith("id:")) lastEvent = line.removePrefix("id:").trim()
                                    }
                                }
                            }

                            HttpURLConnection.HTTP_UNAUTHORIZED -> {
                                failure = ServerSignedOutException()
                                break
                            }
                        }
                    } catch (error: IOException) {
                        if (closed.get()) break
                        android.util.Log.w("MeronServer", "event stream: ${error.message}")
                    } finally {
                        connection.getAndSet(null)?.disconnect()
                    }
                    if (closed.get()) break
                    // Dropped, or the server restarting: back again soon.
                    try {
                        Thread.sleep(backoffMs)
                    } catch (_: InterruptedException) {
                        break
                    }
                    backoffMs = (backoffMs * 2).coerceAtMost(MAX_BACKOFF_MS)
                }
                onEnd(failure)
            }, "meron-server-events")
        thread.isDaemon = true
        thread.start()
        return CloseableHandle {
            if (closed.compareAndSet(false, true)) {
                thread.interrupt()
                connection.getAndSet(null)?.disconnect()
            }
        }
    }

    /** [block], again after a pause when the server's name doesn't resolve.
     *  Android answers an app's lookups that way for a moment as it comes
     *  back to the front (from a browser's sign-in, say) under Battery or
     *  Data Saver, while a VPN's DNS (Tailscale's) settles too. Nothing was
     *  sent then, so even a request that may run only once is safe to send
     *  again. */
    private suspend fun <T> retryingLookup(block: () -> T): T {
        for (pauseMs in LOOKUP_RETRY_PAUSES_MS) {
            try {
                return block()
            } catch (error: UnknownHostException) {
                android.util.Log.w("MeronServer", "lookup failed, again in ${pauseMs}ms: ${error.message}")
            }
            delay(pauseMs)
        }
        return block()
    }

    private fun request(
        url: String,
        method: String,
        bodyJson: String?,
        token: String?,
        readTimeoutMs: Int,
    ): ServerReply {
        val connection = open(url, method, token, readTimeoutMs)
        try {
            if (bodyJson != null) {
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", "application/json")
                connection.outputStream.use { it.write(bodyJson.toByteArray(Charsets.UTF_8)) }
            }
            return reply(connection)
        } finally {
            connection.disconnect()
        }
    }

    private fun reply(connection: HttpURLConnection): ServerReply {
        val status = connection.responseCode
        val stream = if (status >= HttpURLConnection.HTTP_BAD_REQUEST) connection.errorStream else connection.inputStream
        return ServerReply(status, stream?.bufferedReader()?.use { it.readText() }.orEmpty())
    }

    private fun open(
        url: String,
        method: String,
        token: String?,
        readTimeoutMs: Int,
    ): HttpURLConnection =
        (URL(url).openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = CONNECT_TIMEOUT_MS
            readTimeout = readTimeoutMs
            instanceFollowRedirects = false
            useCaches = false
            if (token != null) setRequestProperty("Authorization", "Bearer $token")
        }

    private companion object {
        const val CONNECT_TIMEOUT_MS = 15_000
        const val INFO_TIMEOUT_MS = 15_000

        // A sync or a send runs as long as the mail server takes; the server
        // gives up on a command after a few minutes.
        const val READ_TIMEOUT_MS = 330_000

        // Longer than the ten minutes the server gives these.
        const val SLOW_READ_TIMEOUT_MS = 660_000

        // The server writes a keep-alive every 25 seconds.
        const val STREAM_READ_TIMEOUT_MS = 90_000
        const val MIN_BACKOFF_MS = 2_000L
        val LOOKUP_RETRY_PAUSES_MS = longArrayOf(500, 1_000, 2_000)
        const val MAX_BACKOFF_MS = 60_000L
    }
}

/** [core], logging each command's name and any error, as [JniMeronCore]
 *  does: never payloads or responses, which carry passwords. */
internal class LoggedMeronCore(
    private val core: jp.nonbili.meron.shared.MeronCore,
) : jp.nonbili.meron.shared.MeronCore by core {
    override suspend fun invoke(
        command: String,
        payloadJson: String,
    ): String {
        val startedAt = System.currentTimeMillis()
        return try {
            core.invoke(command, payloadJson).also {
                android.util.Log.i("MeronServer", "$command ok after ${System.currentTimeMillis() - startedAt}ms")
            }
        } catch (error: Exception) {
            android.util.Log.w("MeronServer", "$command error after ${System.currentTimeMillis() - startedAt}ms: ${error.message}")
            throw error
        }
    }
}
