package jp.nonbili.meron.shared

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put
import kotlin.coroutines.cancellation.CancellationException
import kotlin.io.encoding.Base64
import kotlin.io.encoding.ExperimentalEncodingApi

// A server profile runs its commands on a Meron server (server/ in the
// repository): a multi-user gateway that keeps each user's mailboxes and runs
// the core for them. The app signs in once per device for a token
// (/api/sign-in), then sends each command to /api/call with it and reads the
// core's events from /api/events, as the local core's.

/** The API version of the server this app speaks. */
const val SERVER_API_VERSION: Int = 1

/** How the app reaches a server: HTTP, done by the platform. */
interface ServerTransport {
    /** POSTs [bodyJson] (or nothing, when null) to [url], with [token] as a
     *  bearer token if given, and returns the reply, whatever its status.
     *  A [slow] one may take the server longer than others. */
    suspend fun post(
        url: String,
        bodyJson: String?,
        token: String?,
        slow: Boolean = false,
    ): ServerReply

    suspend fun get(url: String): ServerReply

    /** GETs the file at [url] with [token]: its status, and its bytes when
     *  the status is 200. */
    suspend fun fetch(
        url: String,
        token: String,
    ): ServerFile

    /** POSTs [bytes], a file of type [mime], to [url] with [token]. */
    suspend fun upload(
        url: String,
        bytes: ByteArray,
        mime: String,
        token: String,
    ): ServerReply

    /** Reads the server-sent events at [url] until closed, giving each
     *  `data:` line to [onData]; [onEnd] runs once the stream ends for good,
     *  with why, if it failed. */
    fun stream(
        url: String,
        token: String,
        onData: (String) -> Unit,
        onEnd: (Throwable?) -> Unit,
    ): CloseableHandle
}

data class ServerReply(
    val status: Int,
    val body: String,
)

class ServerFile(
    val status: Int,
    val bytes: ByteArray,
)

/** What a server tells the app before it signs in (GET /api/info). */
@Serializable
data class ServerInfo(
    val server: String = "",
    val api: Int = 0,
    /** "imap": sign in with a mailbox's address; "local": with a user name. */
    @SerialName("sign_in") val signIn: String = "imap",
    /** "configured": mailboxes on the server's own mail server only;
     *  "any": on whatever servers the user names. */
    @SerialName("mailbox_hosts") val mailboxHosts: String = "configured",
    /** What its administrator named it, or empty. */
    val name: String = "",
    /** The commands the server takes. */
    val commands: List<String> = emptyList(),
    /** How it pushes new mail to a device, when it does. */
    val push: ServerPush? = null,
) {
    val signsInWithUserName: Boolean get() = signIn == "local"
    val mailboxesAnywhere: Boolean get() = mailboxHosts == "any"
}

/** A server's Web Push (RFC 8030): the VAPID public key a push service is
 *  told the server signs with, and the payload's encryption. */
@Serializable
data class ServerPush(
    @SerialName("vapid_key") val vapidKey: String = "",
    val encoding: String = "",
)

/** A device signed in to a server: its token, and the name the user signed
 *  in as. */
data class ServerSignIn(
    val token: String,
    val name: String,
)

/** A server refused a request, with the message it gave the user. */
class ServerException(
    val status: Int,
    message: String,
) : RuntimeException(message)

/** The device's token no longer works: signed out on the server, expired, or
 *  revoked. Signing in again is the only way back. */
class ServerSignedOutException(
    message: String = "Signed out of the server",
) : RuntimeException(message)

private val serverJson = Json { ignoreUnknownKeys = true }

/** [url] as a server's base: a scheme (https unless given), no trailing
 *  slash, nothing after the host and path. */
fun normalizeServerUrl(url: String): String {
    var value = url.trim()
    if (value.isEmpty()) return ""
    if (!value.contains("://")) value = "https://$value"
    return value.trimEnd('/')
}

/** Whether [url] is plain `http://` to another machine: a password sent there
 *  crosses the network unencrypted. This device itself is no network hop. */
fun sendsPlainText(url: String): Boolean {
    val value = url.trim().lowercase()
    if (!value.startsWith("http://")) return false
    val authority = value.removePrefix("http://").substringBefore('/').substringAfterLast('@')
    val host = if (authority.startsWith("[")) authority.substringBefore(']') + "]" else authority.substringBefore(':')
    return !(host == "localhost" || host.endsWith(".localhost") || host == "[::1]" || LOOPBACK_ADDRESS.matches(host))
}

private val LOOPBACK_ADDRESS = Regex("""127\.\d+\.\d+\.\d+""")

/** The calls a server answers outside a profile's commands. */
class ServerApi(
    baseUrl: String,
    private val transport: ServerTransport,
) {
    val baseUrl: String = normalizeServerUrl(baseUrl)

    /** What the server is, or why it isn't one this app can use. */
    suspend fun info(): ServerInfo {
        val reply = transport.get("$baseUrl/api/info")
        if (reply.status != 200) throw ServerException(reply.status, "Not a Meron server (HTTP ${reply.status})")
        val info =
            runCatching { serverJson.decodeFromString(ServerInfo.serializer(), reply.body) }
                .getOrElse { throw ServerException(reply.status, "Not a Meron server") }
        if (info.server != "meron") throw ServerException(reply.status, "Not a Meron server")
        if (info.api != SERVER_API_VERSION) {
            throw ServerException(reply.status, "This server speaks a different version of the app's API (${info.api})")
        }
        return info
    }

    suspend fun signIn(
        name: String,
        password: String,
        device: String,
    ): ServerSignIn {
        val body =
            buildJsonObject {
                put("name", name)
                put("password", password)
                put("device", device)
            }.toString()
        val reply = transport.post("$baseUrl/api/sign-in", body, null)
        if (reply.status != 200) throw ServerException(reply.status, errorMessage(reply))
        val fields = runCatching { serverJson.parseToJsonElement(reply.body) as JsonObject }.getOrNull()
        val token = fields?.get("token")?.stringOrNull()
        if (token.isNullOrEmpty()) throw ServerException(reply.status, "The server didn't sign the device in")
        return ServerSignIn(token = token, name = fields["name"]?.stringOrNull() ?: name)
    }

    /** Gives the device's token up; a token that no longer works is given
     *  up already. */
    suspend fun signOut(token: String) {
        transport.post("$baseUrl/api/sign-out", null, token)
    }
}

/** Those that wait for a chat's attachments to come from its service, which a
 *  server gives longer (chatDownloadTimeout in server/chat.go). */
private val slowCommands = setOf("chat.download", "chat.forward")

/** The commands for feeds that this app's own core takes under names of its
 *  own, by the names every core shares, which a server lists. */
private val sharedFeedCommands =
    mapOf(
        MobileCommand.AccountAddRss to "account.addRSS",
        MobileCommand.FeedAdd to "rss.addFeed",
        MobileCommand.FeedSettings to "rss.feedSettings",
        MobileCommand.FeedRemove to "rss.removeFeed",
        MobileCommand.FeedMove to "rss.moveFeed",
        MobileCommand.FeedRename to "rss.renameFeed",
        MobileCommand.FeedSetFolder to "rss.setFeedFolder",
        MobileCommand.RssSync to MobileCommand.Sync,
        MobileCommand.RssThread to MobileCommand.ThreadRead,
        MobileCommand.RssMarkRead to MobileCommand.MarkRead,
        MobileCommand.RssMarkStarred to MobileCommand.MarkStarred,
    )

private fun serverCommand(command: String): String = sharedFeedCommands[command] ?: command

/** [params] of [command] as the server reads them: it knows the account a feed
 *  is added to by another name. */
private fun serverParams(
    command: String,
    params: String,
): String {
    if (command != MobileCommand.FeedAdd) return params
    val fields = runCatching { serverJson.parseToJsonElement(params) as JsonObject }.getOrNull() ?: return params
    val account = fields["account"] ?: return params
    return JsonObject(fields - "account" + ("account_id" to account)).toString()
}

/** The message a server's error reply carries, or one for its status. */
internal fun errorMessage(reply: ServerReply): String =
    runCatching { (serverJson.parseToJsonElement(reply.body) as JsonObject)["error"]?.stringOrNull() }
        .getOrNull()
        ?.takeIf { it.isNotBlank() }
        ?: "The server answered HTTP ${reply.status}"

private fun JsonElement.stringOrNull(): String? = (this as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull

/**
 * The core of a server profile: each command goes to the server, which runs
 * it in the user's own core there. Replies come back as the local core's
 * (`{"id":..,"result":..}`), so the app reads them alike; an error the server
 * gives is thrown as the local core's are. [showsReminders] says, as each
 * event stream opens, whether its `reminder.due` events are shown: the server
 * keeps those due for an app that does. [onSignedOut] runs once the device's
 * token stops working.
 */
class RemoteMeronCore(
    baseUrl: String,
    private val token: String,
    private val transport: ServerTransport,
    private val showsReminders: () -> Boolean = { false },
    private val onSignedOut: () -> Unit = {},
) : MeronCore {
    private val base = normalizeServerUrl(baseUrl)
    private var nextId = 1L
    private val eventStream = RemoteEventStream()
    private var info: ServerInfo? = null

    override val remote: RemoteMeronCore get() = this

    /** Whether [other] is a core of the same server session: the same
     *  server, signed in to as the same user from this device. */
    fun sameSession(other: RemoteMeronCore): Boolean = base == other.base && token == other.token

    /** From the server's /api/info, asked once. When that can't be read, the
     *  command is tried and fails on its own. */
    override suspend fun offers(command: String): Boolean {
        if (command == MobileCommand.AttachmentRead) return true
        val known = knownCommands()
        return known == null || serverCommand(command) in known
    }

    private suspend fun knownCommands(): List<String>? = knownInfo()?.commands

    private suspend fun knownInfo(): ServerInfo? =
        info ?: try {
            ServerApi(base, transport).info().also { info = it }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            null
        }

    /** Whether the server keeps chat accounts for its users; null when it
     *  can't be asked now. */
    suspend fun offersChat(): Boolean? = knownCommands()?.contains("chat.accounts")

    /** Whether mailboxes are on the server's own mail servers only: there is
     *  no provider to sign in to and no server to name. Null when it can't be
     *  asked now. */
    suspend fun mailServersFixed(): Boolean? = knownInfo()?.let { !it.mailboxesAnywhere }

    /** Whether the server sends mail later for this user: it may be off for
     *  them alone. When it doesn't say, scheduling is tried. */
    suspend fun sendsLater(): Boolean {
        if (!offers(MobileCommand.ScheduledCreate)) return false
        return checked("send_later") != "false"
    }

    /** Whether the server fetches this user's feeds as they fall due by
     *  itself, so that the app needn't. */
    suspend fun schedulesFeeds(): Boolean = checked("feeds_scheduled") == "true"

    /** What the server's system.check says of [name] for this user; null when
     *  it doesn't. */
    private suspend fun checked(name: String): String? {
        val check =
            try {
                serverJson.parseToJsonElement(invoke("system.check", "{}")) as? JsonObject
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                null
            }
        return ((check?.get("result") as? JsonObject)?.get(name) as? JsonPrimitive)?.content
    }

    override suspend fun invoke(
        command: String,
        payloadJson: String,
    ): String {
        val params = payloadJson.ifBlank { "{}" }
        if (command == MobileCommand.AttachmentRead || command == "mail.readAttachment") return readMedia(params)
        val method = serverCommand(command)
        val body = """{"method":${method.jsonString()},"params":${serverParams(command, params)}}"""
        val reply = transport.post("$base/api/call", body, token, slow = command in slowCommands)
        val id = nextId++
        return when (reply.status) {
            200 -> {
                val result =
                    runCatching { (serverJson.parseToJsonElement(reply.body) as JsonObject)["result"] }
                        .getOrNull()
                        ?: throw RuntimeException("The server answered $command with no result")
                """{"id":$id,"result":$result}"""
            }

            401 -> {
                onSignedOut()
                throw ServerSignedOutException()
            }

            else -> {
                throw ServerException(reply.status, errorMessage(reply))
            }
        }
    }

    /** A file of the user's mail, which the server serves at /media/<key>
     *  rather than as a command: answered as the local core's command, its
     *  bytes in base64. */
    @OptIn(ExperimentalEncodingApi::class)
    private suspend fun readMedia(params: String): String {
        val key =
            runCatching { (serverJson.parseToJsonElement(params) as JsonObject)["key"]?.stringOrNull() }
                .getOrNull()
                .orEmpty()
        if (key.isBlank()) throw RuntimeException("invalid attachment key")
        val bytes = media(key)
        return """{"id":${nextId++},"result":{"data":${Base64.Default.encode(bytes).jsonString()}}}"""
    }

    /** The bytes of a file of the user's, which the server serves at
     *  /media/<key>. */
    suspend fun media(key: String): ByteArray {
        val file = transport.fetch("$base/media/${encodeMediaKey(key)}", token)
        return when (file.status) {
            200 -> {
                file.bytes
            }

            401 -> {
                onSignedOut()
                throw ServerSignedOutException()
            }

            else -> {
                throw ServerException(file.status, "The attachment can't be read (HTTP ${file.status})")
            }
        }
    }

    /** Leaves a file with the server, to be sent: the key it goes by there,
     *  until [releaseFiles] or for a day. */
    suspend fun stageFile(
        bytes: ByteArray,
        name: String,
        mime: String,
    ): String {
        val reply = transport.upload("$base/composer/upload?name=${encodeMediaKey(name)}", bytes, mime, token)
        return when (reply.status) {
            200 -> {
                runCatching { (serverJson.parseToJsonElement(reply.body) as JsonObject)["key"]?.stringOrNull() }
                    .getOrNull()
                    ?: throw RuntimeException("The server didn't take the file")
            }

            401 -> {
                onSignedOut()
                throw ServerSignedOutException()
            }

            else -> {
                // Why, in plain words.
                throw ServerException(reply.status, reply.body.trim().ifEmpty { "The server answered HTTP ${reply.status}" })
            }
        }
    }

    suspend fun releaseFiles(keys: List<String>) {
        invoke("composer.releaseFiles", """{"keys":[${keys.joinToString(",") { it.jsonString() }}]}""")
    }

    override fun events(): CoreEventStream = eventStream

    // The server checked the API version when the profile was made.
    override suspend fun protocolVersion(): Int = EXPECTED_PROTOCOL_VERSION

    private inner class RemoteEventStream : CoreEventStream {
        override fun subscribe(listener: (CoreEvent) -> Unit): CloseableHandle =
            transport.stream(
                if (showsReminders()) "$base/api/events?reminders=1" else "$base/api/events",
                token,
                onData = { line -> runCatching { parseCoreEventEnvelope(line) }.getOrNull()?.let(listener) },
                onEnd = { error -> if (error is ServerSignedOutException) onSignedOut() },
            )
    }
}

/** [key] as a URL path: each segment percent-encoded, its slashes kept. */
internal fun encodeMediaKey(key: String): String =
    key.split('/').joinToString("/") { segment ->
        buildString {
            for (byte in segment.encodeToByteArray()) {
                val char = byte.toInt().toChar()
                if (byte >= 0 && (char.isLetterOrDigit() || char in "-._~")) {
                    append(char)
                } else {
                    append('%')
                    append(((byte.toInt() and 0xff) or 0x100).toString(16).substring(1).uppercase())
                }
            }
        }
    }
