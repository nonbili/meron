package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.MobileCommand
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.ThreadActionParams
import jp.nonbili.meron.shared.ThreadSummary
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlin.coroutines.EmptyCoroutineContext
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val OAUTH_FAILURE_MESSAGE =
    "oauth login failed: no response: code: None, " +
        "info: Some(\\\"[AUTHENTICATIONFAILED] Invalid credentials (Failure)\\\")"

class ManagedGoogleAuthTest {
    @Test
    fun kanbanSingleAccountMarkReadRetriesTheWriteAfterOAuthFailure() =
        runBlocking {
            val core = ScriptedCore(failCount = 1, failureCommand = MobileCommand.MarkAllRead)
            val host = ManagedHost()
            val state = testState(core, host, this)
            state.coreAccounts = listOf(AccountSummary(id = "acc1", email = "one@example.com"))

            state.markKanbanColumnAllRead(KanbanColumnSpec("acc1", "INBOX"))
            withTimeout(5_000) { while (state.kanbanMarkingRead) delay(10) }

            assertEquals(listOf(MobileCommand.MarkAllRead, MobileCommand.AccountUpdateOAuthToken, MobileCommand.MarkAllRead), core.commands)
            assertEquals(1, host.forceRefreshes)
        }

    @Test
    fun kanbanBoardSuccessCountsOverlappingThreadsOnceAndUsesAppLanguage() =
        runBlocking {
            val core = ScriptedCore(failCount = 0)
            val state = testState(core, ManagedHost(), this)
            state.coreAccounts = listOf(AccountSummary(id = "acc1", email = "one@example.com"))
            val direct = KanbanColumnSpec("acc1", "INBOX")
            val unified = KanbanColumnSpec(UNIFIED_ACCOUNT_ID, "inbox")
            state.kanbanBoards = listOf(KanbanBoardSpec(id = "board", name = "Board", columns = listOf(direct, unified)))
            state.activeKanbanBoardId = "board"
            val thread = ThreadSummary(id = "direct-row", threadId = "acc1#thread", accountId = "acc1", folder = "INBOX", subject = "Subject", sender = "Sender", unread = true)
            state.kanbanColumns =
                mapOf(
                    kanbanColumnKey(direct) to KanbanColumnState(threads = listOf(thread), unreadCount = 1),
                    kanbanColumnKey(unified) to KanbanColumnState(threads = listOf(thread.copy(id = "unified-row")), unreadCount = 1),
                )
            saveAppLanguageTag(state.prefs, "ja")

            state.markKanbanBoardAllRead()
            withTimeout(5_000) { while (state.kanbanMarkingRead) delay(10) }

            assertEquals(1, core.commands.count { it == MobileCommand.MarkAllRead })
            assertEquals(localizedString("ja", "mail.toast.markedReadCount", mapOf("count" to 1)), state.status)
            assertTrue(state.kanbanColumns.values.all { column -> column.threads.none { it.unread } })
        }

    @Test
    fun kanbanBoardClearsEveryColumnBeforeTheCoreAnswers() =
        runBlocking {
            val core = GatedCore()
            val state = testState(core, ManagedHost(), this)
            state.coreAccounts =
                listOf(
                    AccountSummary(id = "acc1", email = "one@example.com"),
                    AccountSummary(id = "acc2", email = "two@example.com"),
                )
            val first = KanbanColumnSpec("acc1", "INBOX")
            val second = KanbanColumnSpec("acc2", "Archive")
            state.kanbanBoards = listOf(KanbanBoardSpec(id = "board", name = "Board", columns = listOf(first, second)))
            state.activeKanbanBoardId = "board"
            val thread = ThreadSummary(id = "row1", threadId = "acc1#thread", accountId = "acc1", folder = "INBOX", subject = "Subject", sender = "Sender", unread = true)
            state.kanbanColumns =
                mapOf(
                    kanbanColumnKey(first) to KanbanColumnState(threads = listOf(thread), unreadCount = 3),
                    kanbanColumnKey(second) to KanbanColumnState(threads = listOf(thread.copy(id = "row2", accountId = "acc2", folder = "Archive")), unreadCount = 2),
                )

            state.markKanbanBoardAllRead()
            withTimeout(5_000) { core.started.await() }

            assertTrue(state.kanbanMarkingRead)
            assertTrue(state.kanbanColumns.values.all { column -> column.threads.none { it.unread } })
            assertTrue(state.kanbanColumns.values.all { it.unreadCount == 0 })
            // A column reload racing the write brings back pre-write rows and badge.
            state.kanbanColumns =
                state.kanbanColumns.mapValues { (_, column) ->
                    column.copy(threads = column.threads.map { it.copy(unread = true) }, unreadCount = 5)
                }
            core.release.complete(Unit)
            withTimeout(5_000) { while (state.kanbanMarkingRead) delay(10) }
            assertTrue(state.kanbanColumns.values.all { column -> column.threads.none { it.unread } })
            assertTrue(state.kanbanColumns.values.all { it.unreadCount == 0 })
        }

    @Test
    fun kanbanBoardRollsBackOnlyTheFailedColumn() =
        runBlocking {
            val core = ScriptedCore(failCount = 1, failureMessage = "Offline", failureCommand = MobileCommand.MarkAllRead)
            val state = testState(core, ManagedHost(), this)
            state.coreAccounts =
                listOf(
                    AccountSummary(id = "acc1", email = "one@example.com"),
                    AccountSummary(id = "acc2", email = "two@example.com"),
                )
            val failed = KanbanColumnSpec("acc1", "INBOX")
            val succeeded = KanbanColumnSpec("acc2", "Archive")
            state.kanbanBoards = listOf(KanbanBoardSpec(id = "board", name = "Board", columns = listOf(failed, succeeded)))
            state.activeKanbanBoardId = "board"
            val thread = ThreadSummary(id = "row1", threadId = "acc1#thread", accountId = "acc1", folder = "INBOX", subject = "Subject", sender = "Sender", unread = true)
            state.kanbanColumns =
                mapOf(
                    kanbanColumnKey(failed) to KanbanColumnState(threads = listOf(thread), unreadCount = 4),
                    kanbanColumnKey(succeeded) to KanbanColumnState(threads = listOf(thread.copy(id = "row2", accountId = "acc2", folder = "Archive")), unreadCount = 2),
                )

            state.markKanbanBoardAllRead()
            withTimeout(5_000) { while (state.kanbanMarkingRead) delay(10) }

            val failedState = state.kanbanColumns.getValue(kanbanColumnKey(failed))
            val succeededState = state.kanbanColumns.getValue(kanbanColumnKey(succeeded))
            assertTrue(failedState.threads.single().unread)
            assertEquals(4, failedState.unreadCount)
            assertTrue(succeededState.threads.none { it.unread })
            assertEquals(0, succeededState.unreadCount)
            assertEquals(localizedString("en", "notification.markReadFailed"), state.status)
        }

    @Test
    fun retriesOnceAfterForceMintWhenServerRejectsOAuthPayload() {
        val core = ScriptedCore(failCount = 1)
        val host = ManagedHost()
        val state = testState(core, host)

        val response = runAuthWrapped(state, core)

        assertTrue(response.contains("result"))
        assertEquals(
            listOf(MobileCommand.Delete, MobileCommand.AccountUpdateOAuthToken, MobileCommand.Delete),
            core.commands,
        )
        assertEquals(1, host.forceRefreshes)
        assertNull(state.googleReauthAccountId)
    }

    @Test
    fun retriesOnceWhenCoreThrowsOAuthFailure() {
        val core = ScriptedCore(failCount = 1, throwOnFailure = true)
        val host = ManagedHost()
        val state = testState(core, host)

        val response = runAuthWrapped(state, core)

        assertTrue(response.contains("result"))
        assertEquals(
            listOf(MobileCommand.Delete, MobileCommand.AccountUpdateOAuthToken, MobileCommand.Delete),
            core.commands,
        )
        assertEquals(1, host.forceRefreshes)
    }

    @Test
    fun rethrowsWhenRetryFailsToo() {
        val core = ScriptedCore(failCount = 2, throwOnFailure = true)
        val host = ManagedHost()
        val state = testState(core, host)

        val failure = assertFailsWith<RuntimeException> { runAuthWrapped(state, core) }

        assertTrue(failure.message.orEmpty().contains("oauth login failed"))
        // One force mint, one retry — no retry loop.
        assertEquals(1, host.forceRefreshes)
        assertEquals(
            listOf(MobileCommand.Delete, MobileCommand.AccountUpdateOAuthToken, MobileCommand.Delete),
            core.commands,
        )
    }

    @Test
    fun doesNotRetryNonAuthErrors() {
        val core = ScriptedCore(failCount = 1, failureMessage = "delete failed: no such folder")
        val host = ManagedHost()
        val state = testState(core, host)

        val response = runAuthWrapped(state, core)

        assertTrue(response.contains("no such folder"))
        assertEquals(listOf(MobileCommand.Delete), core.commands)
        assertEquals(0, host.forceRefreshes)
    }

    @Test
    fun surfacesReconnectWhenForceMintFails() {
        val core = ScriptedCore(failCount = 1)
        val host = ManagedHost(failForceMint = true)
        val state = testState(core, host)

        val response = runAuthWrapped(state, core)

        // Original auth error comes back untouched; no retry without a token.
        assertTrue(response.contains("oauth login failed"))
        assertEquals(listOf(MobileCommand.Delete), core.commands)
        assertEquals("acc1", state.googleReauthAccountId)
        assertNotNull(state.errorBanner)
    }

    @Test
    fun skipsTokenPushWhileFreshAndRunsActionUnchanged() {
        val core = ScriptedCore(failCount = 0)
        val host = ManagedHost()
        val state = testState(core, host)

        runAuthWrapped(state, core)

        // Pre-flight saw StillFresh: no account.updateOAuthToken traffic.
        assertEquals(listOf(MobileCommand.Delete), core.commands)
        assertEquals(1, host.softRefreshes)
        assertEquals(0, host.forceRefreshes)
    }

    // The wrapper suspends only on synchronous fakes, so an Unconfined launch
    // runs it to completion before returning.
    private fun runAuthWrapped(
        state: MeronMobileState,
        core: ScriptedCore,
    ): String {
        var response: String? = null
        var failure: Throwable? = null
        CoroutineScope(Dispatchers.Unconfined).launch {
            try {
                val client = MobileMailCommandClient(core)
                response = state.withManagedGoogleAuth(client, "acc1") { client.invokeDelete() }
            } catch (ex: Throwable) {
                failure = ex
            }
        }
        failure?.let { throw it }
        return assertNotNull(response, "wrapper did not complete synchronously")
    }

    private suspend fun MobileMailCommandClient.invokeDelete(): String = delete(ThreadActionParams(threadId = "acc1#INBOX#1", folderId = "INBOX"))

    private fun testState(
        core: MeronCore,
        host: MobileHost,
        scope: CoroutineScope = CoroutineScope(EmptyCoroutineContext),
    ) = MeronMobileState(
        scope = scope,
        core = core,
        coreLoaded = true,
        prefs = MemoryPreferences(),
        kanbanPrefs = MemoryPreferences(),
        services = NoopPlatformServices(),
        locale = NoopLocaleController(),
        mobileHost = host,
        settingsMirror = SettingsMirror(core, MemoryPreferences()) { true },
    )

    /** Managed-account host: soft refreshes report StillFresh, force mints a token. */
    private class ManagedHost(
        private val failForceMint: Boolean = false,
    ) : DefaultMobileHost() {
        var softRefreshes = 0
        var forceRefreshes = 0

        override val supportsGoogleDeviceAuth: Boolean = true

        override suspend fun refreshManagedGoogleToken(
            accountId: String,
            force: Boolean,
        ): ManagedTokenRefresh =
            if (force) {
                forceRefreshes++
                if (failForceMint) {
                    ManagedTokenRefresh.Failed
                } else {
                    ManagedTokenRefresh.Refreshed(accessToken = "fresh-token", expiresAtEpochSeconds = 4_102_444_800)
                }
            } else {
                softRefreshes++
                ManagedTokenRefresh.StillFresh
            }
    }

    /** Holds every mark-all-read write until [release] completes. */
    private class GatedCore : MeronCore {
        val started = CompletableDeferred<Unit>()
        val release = CompletableDeferred<Unit>()

        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String {
            if (command == MobileCommand.MarkAllRead) {
                started.complete(Unit)
                release.await()
            }
            return """{"id":1,"result":{}}"""
        }

        override fun events(): CoreEventStream =
            object : CoreEventStream {
                override fun subscribe(listener: (CoreEvent) -> Unit): CloseableHandle = CloseableHandle {}
            }

        override suspend fun protocolVersion(): Int = 0
    }

    /** Fails the first [failCount] [failureCommand] calls, as an error payload or a throw. */
    private class ScriptedCore(
        private var failCount: Int,
        private val throwOnFailure: Boolean = false,
        private val failureMessage: String = OAUTH_FAILURE_MESSAGE,
        private val failureCommand: String = MobileCommand.Delete,
    ) : MeronCore {
        val commands = Recorded<String>()

        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String {
            commands += command
            if (command == failureCommand && failCount > 0) {
                failCount--
                if (throwOnFailure) {
                    throw RuntimeException(failureMessage.replace("\\\"", "\""))
                }
                return """{"id":1,"error":{"message":"$failureMessage"}}"""
            }
            return """{"id":1,"result":{}}"""
        }

        override fun events(): CoreEventStream =
            object : CoreEventStream {
                override fun subscribe(listener: (CoreEvent) -> Unit): CloseableHandle = CloseableHandle {}
            }

        override suspend fun protocolVersion(): Int = 0
    }

    private class NoopPlatformServices : PlatformServices {
        override fun openUrl(url: String) {}

        override fun openOAuthUrl(
            url: String,
            callbackScheme: String,
            onCallback: (String) -> Unit,
            onFailure: (String) -> Unit,
        ) {}

        override fun copyText(
            label: String,
            value: String,
        ) {}

        override fun copyImage(
            bytes: ByteArray,
            mimeType: String,
            label: String,
        ) {}

        override fun shareFile(
            bytes: ByteArray,
            fileName: String,
            mimeType: String,
        ) {}

        override fun saveFile(
            bytes: ByteArray,
            fileName: String,
            mimeType: String,
        ) {}

        override fun pickFile(
            mimeTypes: List<String>,
            onPicked: (PickedFile?) -> Unit,
        ) {}

        override fun pickImage(onPicked: (PickedFile?) -> Unit) {}
    }

    private class MemoryPreferences : AppPreferences {
        private val strings = mutableMapOf<String, String>()
        private val booleans = mutableMapOf<String, Boolean>()
        private val ints = mutableMapOf<String, Int>()
        private val stringSets = mutableMapOf<String, Set<String>>()

        override fun getString(
            key: String,
            default: String,
        ): String = strings[key] ?: default

        override fun putString(
            key: String,
            value: String,
        ) {
            strings[key] = value
        }

        override fun getBoolean(
            key: String,
            default: Boolean,
        ): Boolean = booleans[key] ?: default

        override fun putBoolean(
            key: String,
            value: Boolean,
        ) {
            booleans[key] = value
        }

        override fun getInt(
            key: String,
            default: Int,
        ): Int = ints[key] ?: default

        override fun putInt(
            key: String,
            value: Int,
        ) {
            ints[key] = value
        }

        override fun getStringSet(
            key: String,
            default: Set<String>,
        ): Set<String> = stringSets[key] ?: default

        override fun putStringSet(
            key: String,
            value: Set<String>,
        ) {
            stringSets[key] = value
        }

        override fun remove(key: String) {
            strings.remove(key)
            booleans.remove(key)
            ints.remove(key)
            stringSets.remove(key)
        }
    }

    private class NoopLocaleController : LocaleController {
        override fun systemLanguageTag(): String = ""

        override fun applySystem(tag: String) {}

        override fun deviceLanguageTag(): String = "en-US"

        override fun displayName(tag: String): String = tag
    }
}
