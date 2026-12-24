package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.MeronCore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class ChatPushTest {
    @Test
    fun askedOnceThereIsAChatAccountAndOnlyOnce() =
        runBlocking {
            val prefs = MemoryAppPreferences()
            val core = FakeCore()
            val state = testState(prefs, core, this)
            state.chats.loadAccounts()
            assertFalse(state.offersLivePush)
            core.accounts = """{"id":"a","service":"matrix","name":"Ada","paused":true}"""
            state.chats.loadAccounts()
            assertFalse(state.offersLivePush)
            core.accounts = """{"id":"a","service":"matrix","name":"Ada"}"""
            state.chats.loadAccounts()
            assertTrue(state.offersLivePush)

            state.answerLivePush(false)
            assertFalse(state.offersLivePush)
            assertFalse(state.liveMailPushEnabled)
            val restarted = testState(prefs, core, this)
            restarted.chats.loadAccounts()
            assertFalse(restarted.offersLivePush)
            coroutineContext.cancelChildren()
        }

    @Test
    fun acceptingKeepsAccountsConnectedAndAsksForNotifications() =
        runBlocking {
            val prefs = MemoryAppPreferences()
            val core = FakeCore()
            core.accounts = """{"id":"a","service":"matrix","name":"Ada"}"""
            val host = PushHost()
            val state = testState(prefs, core, this, host)
            state.chats.loadAccounts()
            state.answerLivePush(true)
            assertTrue(state.liveMailPushEnabled)
            assertTrue(loadAppBoolean(prefs, LIVE_MAIL_PUSH_PREF, false))
            assertEquals(listOf(true), host.pushed)
            assertEquals(1, host.permissionRequests)
            assertFalse(state.offersLivePush)
            // Nor after it is turned off in the settings.
            state.setLivePush(false)
            assertFalse(state.offersLivePush)
            coroutineContext.cancelChildren()
        }

    @Test
    fun notAskedWhereItIsOnOrImpossible() =
        runBlocking {
            val core = FakeCore()
            core.accounts = """{"id":"a","service":"matrix","name":"Ada"}"""
            val on = MemoryAppPreferences().also { saveAppBoolean(it, LIVE_MAIL_PUSH_PREF, true) }
            val states =
                listOf(
                    testState(on, core, this),
                    testState(MemoryAppPreferences(), core, this, DefaultMobileHost()),
                )
            for (state in states) {
                state.chats.loadAccounts()
                assertFalse(state.offersLivePush)
            }
            coroutineContext.cancelChildren()
        }

    private class PushHost : DefaultMobileHost() {
        val pushed = mutableListOf<Boolean>()
        var permissionRequests = 0

        override val supportsBackgroundPush = true

        override fun notificationsEnabled() = false

        override fun requestNotificationPermission() {
            permissionRequests++
        }

        override fun syncLiveMailPush(enabled: Boolean) {
            pushed += enabled
        }
    }

    private class FakeCore : MeronCore {
        var accounts = ""

        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String = if (command == "chat.accounts") """{"ok":true,"result":{"services":["matrix"],"accounts":[$accounts]}}""" else """{"ok":true,"result":{}}"""

        override suspend fun protocolVersion() = 1

        override fun events(): CoreEventStream =
            object : CoreEventStream {
                override fun subscribe(listener: (CoreEvent) -> Unit) = CloseableHandle {}
            }
    }

    private fun testState(
        prefs: AppPreferences,
        core: MeronCore,
        scope: CoroutineScope,
        host: MobileHost = PushHost(),
    ) = MeronMobileState(
        scope = scope,
        core = core,
        coreLoaded = true,
        prefs = prefs,
        kanbanPrefs = MemoryAppPreferences(),
        services = FakePlatformServices(),
        locale = FakeLocaleController(),
        mobileHost = host,
        settingsMirror = SettingsMirror(core, prefs) { true },
    )

    private class FakePlatformServices : PlatformServices {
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

    private class FakeLocaleController : LocaleController {
        override fun systemLanguageTag(): String = ""

        override fun applySystem(tag: String) {}

        override fun deviceLanguageTag(): String = "en-US"

        override fun displayName(tag: String): String = tag
    }
}
