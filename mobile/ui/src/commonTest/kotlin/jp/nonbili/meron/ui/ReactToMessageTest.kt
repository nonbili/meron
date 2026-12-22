package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MobileCommand
import jp.nonbili.meron.shared.protocol.MessageReaction
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlin.test.Test
import kotlin.test.assertEquals

class ReactToMessageTest {
    private val message =
        MessageBody(id = "a#INBOX#7", from = "Ada", to = "me@example.com", subject = "Lunch", body = "Noon?", canReact = true)

    private fun MeronMobileState.mine() = shownReactions(message, ownReactions).map { it.emoji }

    @Test
    fun aReactionShowsAtOnceAndIsMailedOnceItsUndoHasPassed() =
        runBlocking {
            val core = ReactionCore()
            val state = state(core, this)
            state.reactToMessage(message, "👍", undoMs = 100)
            // Again while it waits: still one mail.
            state.reactToMessage(message, "👍", undoMs = 100)
            assertEquals(listOf("👍"), state.mine())
            assertEquals(emptyList(), core.sent)
            waitUntil { core.sent.isNotEmpty() }
            delay(150)
            // The message may be archived before then: the core has noted it.
            assertEquals(listOf("""{"message":"a#INBOX#7","emoji":"👍","prepare":true}"""), core.prepared)
            assertEquals(listOf("""{"message":"a#INBOX#7","emoji":"👍"}"""), core.sent)
            assertEquals(listOf("👍"), state.mine())
        }

    @Test
    fun anUndoneReactionIsNeverMailed() =
        runBlocking {
            val core = ReactionCore()
            val state = state(core, this)
            state.reactToMessage(message, "👍", undoMs = 1_000)
            waitUntil { state.snackbarHost.currentSnackbarData != null }
            state.snackbarHost.currentSnackbarData?.performAction()
            waitUntil { state.mine().isEmpty() }
            delay(1_200)
            assertEquals(emptyList(), core.sent)
        }

    @Test
    fun aReactionStillHeldBackIsMailedWhenTheScreenGoes() =
        runBlocking {
            val core = ReactionCore()
            val screen = CoroutineScope(coroutineContext + Job())
            val state = state(core, screen)
            state.reactToMessage(message, "👍", undoMs = 60_000)
            waitUntil { state.snackbarHost.currentSnackbarData != null }
            screen.cancel()
            waitUntil { core.sent.isNotEmpty() }
            assertEquals(1, core.sent.size)
        }

    @Test
    fun aReactionThatCouldNotBeSentIsTakenBack() =
        runBlocking {
            val core = ReactionCore(fails = true)
            val state = state(core, this)
            state.reactToMessage(message, "👍", undoMs = 10)
            waitUntil { state.mine().isEmpty() }
            assertEquals(1, core.sent.size)
        }

    @Test
    fun recentReactionsAreKeptLatestFirst() =
        runBlocking {
            val prefs = MemoryAppPreferences()
            val state = state(ReactionCore(), this, prefs)
            listOf("🚣", "🎃", "🚣").forEach { state.rememberReaction(it) }
            assertEquals(listOf("🚣", "🎃"), state.recentReactions)
            assertEquals(listOf("🚣", "🎃"), loadRecentReactions(prefs))
        }

    @Test
    fun aReactionTheCoreKnowsIsShownOnce() {
        val known = message.copy(reactions = listOf(MessageReaction(emoji = "👍", fromName = "Me", fromAddr = "me@example.com", outgoing = true)))
        assertEquals(listOf("👍", "🎉"), shownReactions(known, mapOf(message.id to listOf("👍", "🎉"))).map { it.emoji })
    }

    private suspend fun waitUntil(condition: () -> Boolean) {
        withTimeout(5_000) {
            while (!condition()) delay(5)
        }
    }

    private fun state(
        core: MeronCore,
        scope: CoroutineScope,
        prefs: MemoryAppPreferences = MemoryAppPreferences(),
    ): MeronMobileState =
        MeronMobileState(
            scope = scope,
            core = core,
            coreLoaded = true,
            prefs = prefs,
            kanbanPrefs = MemoryAppPreferences(),
            services = NoopPlatformServices(),
            locale = NoopLocaleController(),
            mobileHost = DefaultMobileHost(),
            settingsMirror = SettingsMirror(core, MemoryAppPreferences()) { true },
        )

    private class ReactionCore(
        private val fails: Boolean = false,
    ) : MeronCore {
        val sent = mutableListOf<String>()
        val prepared = mutableListOf<String>()

        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String {
            if (command == MobileCommand.React && "prepare" in payloadJson) {
                prepared += payloadJson
            } else if (command == MobileCommand.React) {
                sent += payloadJson
                if (fails) throw RuntimeException("smtp unreachable")
            }
            return """{"ok":true}"""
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

    private class NoopLocaleController : LocaleController {
        override fun systemLanguageTag(): String = ""

        override fun applySystem(tag: String) {}

        override fun deviceLanguageTag(): String = "en-US"

        override fun displayName(tag: String): String = tag
    }
}
