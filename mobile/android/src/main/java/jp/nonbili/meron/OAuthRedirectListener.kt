package jp.nonbili.meron

import android.net.Uri
import android.util.Log
import jp.nonbili.meron.ui.OAuthRedirectListening
import jp.nonbili.meron.ui.SERVER_OAUTH_RETURN
import java.io.IOException
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketException
import java.net.SocketTimeoutException
import kotlin.concurrent.thread

private const val TAG = "Meron.OAuthRedirect"

/** How long a sign-in waits for the browser: time to sign in at the
 *  provider, as the server waits. */
private const val WAIT_MILLIS = 30 * 60 * 1000L

/** The longest request line a redirect is read from. */
private const val REQUEST_LINE_BYTES = 8 * 1024

/** How long one browser connection may take to say what it asks. */
private const val REQUEST_MILLIS = 10_000

/**
 * Listens on 127.0.0.1 for the browser a Meron server's OAuth sign-in sends
 * back: the provider's redirect, to an address on this device, carries the
 * code the server finishes the sign-in with. The browser is sent on to the
 * app (SERVER_OAUTH_RETURN), which brings it to the front and closes the
 * sign-in's tab. One sign-in at a time: a new one ends the one before.
 */
internal object OAuthRedirectListener {
    private var socket: ServerSocket? = null

    /** Starts listening; [onRedirect] gets the address the browser came to,
     *  on a background thread. Null when no port can be had. */
    @Synchronized
    fun listen(onRedirect: (String) -> Unit): OAuthRedirectListening? {
        socket?.close()
        val server =
            runCatching { ServerSocket(0, 4, InetAddress.getByName("127.0.0.1")) }
                .onFailure { Log.w(TAG, "listen failed: ${it.javaClass.simpleName}") }
                .getOrNull() ?: return null
        socket = server
        val listening = Listening(server)
        thread(name = "meron-oauth-redirect", isDaemon = true) { serve(listening, onRedirect) }
        return listening
    }

    private class Listening(
        val server: ServerSocket,
    ) : OAuthRedirectListening {
        override val address = "http://127.0.0.1:${server.localPort}"

        @Volatile var state: String? = null

        override fun expect(state: String) {
            this.state = state
        }

        override fun stop() = server.close()
    }

    private fun serve(
        listening: Listening,
        onRedirect: (String) -> Unit,
    ) {
        val server = listening.server
        val until = System.currentTimeMillis() + WAIT_MILLIS
        try {
            while (!server.isClosed) {
                val left = until - System.currentTimeMillis()
                if (left <= 0) break
                server.soTimeout = left.toInt()
                val target = server.accept().use { answer(it, listening.state) } ?: continue
                server.close()
                onRedirect(listening.address + target.removePrefix("/").let { "/$it" })
            }
        } catch (_: SocketTimeoutException) {
            Log.i(TAG, "no sign-in came back")
        } catch (_: SocketException) {
            // Closed: a new sign-in took its place, this one is done, or it
            // could not start.
        } finally {
            server.close()
        }
    }

    /** Answers one browser connection: the sign-in's redirect, with its
     *  [state] and a code or the provider's error, is sent on to the app and
     *  its target ("/?state=..&code=..") returned; anything else (a favicon, a
     *  connection the browser opened ahead and left, another page's ask) gets
     *  a 404 or nothing, and null. */
    private fun answer(
        client: Socket,
        state: String?,
    ): String? =
        try {
            client.soTimeout = REQUEST_MILLIS
            // "GET /?state=..&code=.. HTTP/1.1"
            val request = requestLine(client)
            val target = request.split(' ').getOrNull(1).orEmpty()
            val out = client.getOutputStream()
            if (!request.startsWith("GET ") || !isRedirect(target, state)) {
                out.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
                null
            } else {
                val page =
                    "<!doctype html><meta name=viewport content=\"width=device-width\">" +
                        "<p style=\"font:16px sans-serif;text-align:center;margin-top:30vh\">" +
                        "<a href=\"$SERVER_OAUTH_RETURN\">Meron</a></p>"
                val body = page.toByteArray()
                out.write(
                    (
                        "HTTP/1.1 302 Found\r\nLocation: $SERVER_OAUTH_RETURN\r\n" +
                            "Content-Type: text/html; charset=utf-8\r\nContent-Length: ${body.size}\r\n" +
                            "Cache-Control: no-store\r\nConnection: close\r\n\r\n"
                    ).toByteArray(),
                )
                out.write(body)
                out.flush()
                target
            }
        } catch (e: IOException) {
            Log.i(TAG, "connection dropped: ${e.javaClass.simpleName}")
            null
        }

    private fun isRedirect(
        target: String,
        state: String?,
    ): Boolean {
        if (state == null || !(target.startsWith("/?") || target.startsWith("?"))) return false
        val query = Uri.parse("http://127.0.0.1/" + target.removePrefix("/"))
        return query.getQueryParameter("state") == state &&
            (query.getQueryParameter("code") != null || query.getQueryParameter("error") != null)
    }

    /** The request's first line, or blank past [REQUEST_LINE_BYTES]: a
     *  redirect's is short, and the rest need not be read. */
    private fun requestLine(client: Socket): String {
        val input = client.getInputStream().buffered()
        val line = StringBuilder()
        while (line.length < REQUEST_LINE_BYTES) {
            val byte = input.read()
            if (byte < 0 || byte == '\n'.code) return line.toString().trimEnd('\r')
            line.append(byte.toChar())
        }
        return ""
    }
}
