package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.AccountAlias
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.ComposeDraft
import jp.nonbili.meron.shared.ContactSuggestion
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.DraftAttachment
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MessageCrypto
import jp.nonbili.meron.shared.QuickReplySignature
import jp.nonbili.meron.shared.ReplyRecipients
import jp.nonbili.meron.shared.SendStatus
import jp.nonbili.meron.shared.SignatureSpec
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.protocol.ComposeDefaults
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.yield
import kotlin.coroutines.EmptyCoroutineContext
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

/** The signature a compose body carries as accounts and entry points change. */
class ComposeSignatureTest {
    @Test
    fun composingFromContactsReturnsToContacts() {
        val state = composeState()
        state.screen = Screen.Contacts
        state.openComposeTo("Contact <contact@example.com>", "b", returnScreen = Screen.Contacts)
        assertEquals(Screen.Compose, state.screen)
        assertEquals(Screen.Contacts, state.composeReturnScreen)
        assertEquals("Contact <contact@example.com>", state.to)
        assertEquals("\n\nFrom B", state.body)
    }

    @Test
    fun newComposeCarriesTheSendingAccountsSignature() {
        val state = composeState()

        state.openCompose()

        assertEquals("\n\nFrom A", state.body)
    }

    @Test
    fun changingFromSwapsTheSignatureForTheNewAccounts() {
        val state = composeState()
        state.openCompose()
        state.body = "Hello${state.body}"

        state.changeComposeIdentity("b", "b@example.com")

        assertEquals("Hello\n\nFrom B", state.body)
        assertEquals("b", state.composeFromAccountId)
    }

    @Test
    fun changingFromLooksTheRecipientUpAgainUnderTheNewAccount() =
        runBlocking {
            val lookups = Channel<String>(Channel.UNLIMITED)
            val state = composeState(this, FakeCore { command, payload -> if (command == "mail.suggestContacts") lookups.trySend(payload) })
            state.openCompose()
            state.to = "c"
            state.loadRecipientSuggestions("to", state.to)
            assertTrue("\"account\":\"a\"" in withTimeout(5_000) { lookups.receive() })
            state.recipientSuggestions = listOf(ContactSuggestion("", "carol@example.com"))

            state.changeComposeIdentity("b", "b@example.com")

            assertTrue(state.recipientSuggestions.isEmpty())
            val lookup = withTimeout(5_000) { lookups.receive() }
            assertTrue("\"account\":\"b\"" in lookup)
            assertTrue("\"query\":\"c\"" in lookup)
        }

    @Test
    fun aBurstOfTypingLooksUpOnlyTheLastToken() =
        runBlocking {
            val lookups = Channel<String>(Channel.UNLIMITED)
            val state = composeState(this, FakeCore { command, payload -> if (command == "mail.suggestContacts") lookups.trySend(payload) })
            state.openCompose()

            state.loadRecipientSuggestions("to", "c")
            state.loadRecipientSuggestions("to", "ch")

            assertTrue("\"query\":\"ch\"" in withTimeout(5_000) { lookups.receive() })
            delay(RECIPIENT_SUGGESTION_DEBOUNCE_MS * 3)
            assertTrue(lookups.tryReceive().isFailure)
        }

    @Test
    fun deviceContactsAreSuggestedOnceTheUserAllowsThem() =
        runBlocking {
            val contacts = FakeDeviceContacts()
            val state = composeState(this, services = FakePlatformServices(contacts))
            state.openCompose()

            state.loadRecipientSuggestions("to", "da")
            state.recipientSuggestionJob?.join()
            assertTrue(state.recipientSuggestions.isEmpty())

            state.changeSuggestDeviceContacts(true)
            assertFalse(state.suggestDeviceContacts)
            assertTrue(state.deviceContactsRefused)

            contacts.answer = true
            state.changeSuggestDeviceContacts(true)
            assertTrue(state.suggestDeviceContacts)
            assertFalse(state.deviceContactsRefused)
            state.loadRecipientSuggestions("to", "da")
            state.recipientSuggestionJob?.join()
            assertEquals(listOf(ContactSuggestion("Dan", "dan@example.com")), state.recipientSuggestions)

            // Taken back in the system settings.
            contacts.granted = false
            state.loadRecipientSuggestions("to", "da")
            state.recipientSuggestionJob?.join()
            assertTrue(state.recipientSuggestions.isEmpty())
        }

    @Test
    fun aRefusalIsForgottenOnceAccessIsAllowedInTheSystemSettings() {
        val contacts = FakeDeviceContacts()
        val state = composeState(services = FakePlatformServices(contacts))
        state.changeSuggestDeviceContacts(true)
        assertTrue(state.deviceContactsRefused)

        contacts.granted = true
        state.changeSuggestDeviceContacts(true)
        state.changeSuggestDeviceContacts(false)

        assertFalse(state.deviceContactsRefused)
    }

    @Test
    fun anEmptyTokenClearsTheListWithoutALookup() =
        runBlocking {
            val lookups = Channel<String>(Channel.UNLIMITED)
            val state = composeState(this, FakeCore { command, payload -> if (command == "mail.suggestContacts") lookups.trySend(payload) })
            state.openCompose()
            state.recipientSuggestions = listOf(ContactSuggestion("", "carol@example.com"))

            state.loadRecipientSuggestions("to", "a@example.com, ")

            assertTrue(state.recipientSuggestions.isEmpty())
            delay(RECIPIENT_SUGGESTION_DEBOUNCE_MS * 3)
            assertTrue(lookups.tryReceive().isFailure)
        }

    @Test
    fun changingToAnAccountWithoutOneDropsTheSignature() {
        val state = composeState()
        state.openCompose()
        state.body = "Hello${state.body}"

        state.changeComposeIdentity("c", "c@example.com")

        assertEquals("Hello", state.body)
    }

    @Test
    fun anEditedSignatureIsLeftAloneOnAChangeOfFrom() {
        val state = composeState()
        state.openCompose()
        state.body = "Hello\n\nFrom A, but mine now"

        state.changeComposeIdentity("b", "b@example.com")

        assertEquals("Hello\n\nFrom A, but mine now", state.body)
    }

    @Test
    fun mailtoAndComposeToBothGetTheSignature() {
        val state = composeState()

        state.openMailtoCompose(ComposeDraft(to = "x@example.com", subject = "Hi", body = "Sent from a link"))
        assertEquals("Sent from a link\n\nFrom A", state.body)
        assertEquals("x@example.com", state.to)

        state.openComposeTo("y@example.com", "b")
        assertEquals("\n\nFrom B", state.body)
        assertEquals("y@example.com", state.to)
    }

    @Test
    fun aFreshComposeKeepsNothingFromTheReplyBeforeIt() {
        val state = composeState()
        // What escalating a quick reply leaves behind.
        state.composeFromAccountId = "b"
        state.composeFromEmail = "b@example.com"
        state.composeInReplyTo = "<parent@example.com>"
        state.composeReferences = "<root@example.com> <parent@example.com>"

        state.openCompose()

        assertEquals("", state.composeFromAccountId)
        assertEquals("", state.composeFromEmail)
        assertEquals("", state.composeInReplyTo)
        assertEquals("", state.composeReferences)
        // Seeded for the account it will actually send from.
        assertEquals("\n\nFrom A", state.body)
    }

    @Test
    fun aBodyTheAppDidNotComposeNeverCollectsASecondSignature() {
        val state = composeState()
        state.openCompose()
        // "Edit as new" and saved drafts replace the body wholesale; they mark
        // the draft unmanaged because it may already end in a signature.
        state.body = "Hello\n\nFrom A"
        state.composeSignature = null

        state.changeComposeIdentity("b", "b@example.com")

        assertEquals("Hello\n\nFrom A", state.body)
    }

    @Test
    fun anAccountWithoutOneStillPicksUpTheNextAccountsSignature() {
        val state = composeState()
        state.selectedCoreAccountId = "c"
        state.openCompose()
        assertEquals("", state.body)

        state.changeComposeIdentity("b", "b@example.com")

        assertEquals("\n\nFrom B", state.body)
    }

    @Test
    fun forwardingKeepsNothingFromTheReplyBeforeIt() {
        val state = composeState()
        state.composeInReplyTo = "<parent@example.com>"
        state.composeReferences = "<root@example.com> <parent@example.com>"

        // Only the state reset matters here; the message fetch needs a core.
        state.clearComposeDraftState()

        assertEquals("", state.composeInReplyTo)
        assertEquals("", state.composeReferences)
        assertNull(state.composeSignature)
    }

    @Test
    fun addingASignatureLeavesTheUsersOwnWhitespaceAlone() {
        val state = composeState()
        state.selectedCoreAccountId = "c"
        state.openCompose()
        state.body = "  indented start\n\nand a trailing space \n"

        state.changeComposeIdentity("a", "a@example.com")

        assertEquals("  indented start\n\nand a trailing space \n\nFrom A", state.body)
    }

    @Test
    fun aRestoreInvalidatesTheSignatureBeforeReloading() {
        val state = composeState()
        state.appSignatureLoaded = true

        // Restore invalidates existing reads before its exact reload jobs start,
        // so a compose cannot seed against the pre-restore signature.
        state.invalidateBackupReloads()

        assertFalse(state.appSignatureLoaded)
    }

    @Test
    fun staleSignatureWaiterCannotOverwriteTheNewestCompose() =
        runBlocking {
            val state = composeState(this)
            state.appSignatureLoaded = false

            state.openMailtoCompose(ComposeDraft(to = "old@example.com"))
            state.openMailtoCompose(ComposeDraft(to = "new@example.com"))
            state.appSignatureLoaded = true
            state.appSignatureLoadCompletion.complete(Unit)
            yield()

            assertEquals("new@example.com", state.to)
        }

    @Test
    fun incomingMailtoIsConsumableAndAcceptsAnEqualEventAgain() {
        val events = IncomingMailtoEvents()
        val draft = ComposeDraft(to = "same@example.com")

        events.offer(draft)
        assertEquals(draft, events.draft)
        events.consume()
        assertNull(events.draft)
        events.offer(draft)

        assertEquals(draft, events.draft)
    }

    @Test
    fun accountSwitchIsImmediateWhileSignatureReconciliationIsPending() {
        val state = composeState()
        state.openCompose()
        state.appSignatureLoaded = false

        state.changeComposeIdentity("b", "b@example.com")

        assertEquals("b", state.composeFromAccountId)
        assertEquals("b@example.com", state.composeFromEmail)
        assertEquals("\n\nFrom A", state.body)
        assertEquals(true, state.composeSignaturePending)
    }

    @Test
    fun theReplyBarKeepsTheSignatureOutOfItsBoxAndSendsIt() {
        val state = quickReplyState()
        state.clearQuickReplyText()

        assertEquals("", state.quickReplyBody)
        assertTrue(state.quickReplyIsBlank())

        state.quickReplyBody = "t2"
        assertEquals("t2\n\nFrom A", state.quickReplyOutgoingText())
    }

    @Test
    fun anAccountThatSendsNoneSendsTheReplyAsTyped() {
        val state = quickReplyState(accountId = "c")
        state.quickReplyBody = "t2"

        assertEquals("t2", state.quickReplyOutgoingText())
    }

    @Test
    fun theSignatureCanBeLeftOffOneReply() {
        val state = quickReplyState()
        state.quickReplyBody = "t2"

        state.toggleQuickReplySignature()
        assertEquals("t2", state.quickReplyOutgoingText())

        state.toggleQuickReplySignature()
        assertEquals("t2\n\nFrom A", state.quickReplyOutgoingText())

        state.toggleQuickReplySignature()
        state.clearQuickReplyText()
        assertEquals(QuickReplySignature.On, state.quickReplySignature)
    }

    @Test
    fun aSavedDraftComesBackWithoutItsSignatureAndGoesOutWithOne() {
        val state = quickReplyState()

        // From the full composer, left unsent (#149).
        state.hydrateFrom("t2\n\nFrom A")

        assertEquals("t2", state.quickReplyBody)
        assertEquals("draft-1", state.quickReplyDraftId)
        assertEquals("t2\n\nFrom A", state.quickReplyOutgoingText())
    }

    @Test
    fun aDraftSavedWithoutTheSignatureStaysWithoutIt() {
        val state = quickReplyState()

        state.hydrateFrom("t2")

        assertEquals(QuickReplySignature.Off, state.quickReplySignature)
        assertEquals("t2", state.quickReplyOutgoingText())
    }

    @Test
    fun aDraftWithAnEditedSignatureGoesOutAsWritten() {
        val state = quickReplyState()
        val saved = "t2\n\nFrom A\nbut mine now"

        state.hydrateFrom(saved)
        state.toggleQuickReplySignature()

        assertEquals(QuickReplySignature.Unmanaged, state.quickReplySignature)
        assertEquals(saved, state.quickReplyOutgoingText())
    }

    @Test
    fun deletingAnEditedSignatureHandsItBackToTheSwitch() {
        val state = quickReplyState()
        state.hydrateFrom("t2\n\nFrom A\nbut mine now")

        state.onQuickReplyBodyChange("t2")
        assertEquals(QuickReplySignature.Off, state.quickReplySignature)

        state.hydrateFrom("t2\n\nFrom A\nbut mine now")
        state.onQuickReplyBodyChange("")
        assertEquals(QuickReplySignature.On, state.quickReplySignature)
    }

    @Test
    fun emptyingAnUnsignedDraftStartsAFreshSignedReply() {
        val state = quickReplyState()
        state.hydrateFrom("t2")

        state.quickReplyBody = ""
        state.discardQuickReplyDraftIfEmpty()

        assertEquals("", state.quickReplyDraftId)
        assertEquals(QuickReplySignature.On, state.quickReplySignature)
    }

    @Test
    fun theSignatureGoesAboveAQuoteTheDraftHolds() {
        val quote = "${attribution()}\n> Original message"
        val state = quickReplyState()

        state.hydrateFrom("t2\n\n$quote", quoteStart = 4)
        assertEquals(QuickReplySignature.Off, state.quickReplySignature)
        state.toggleQuickReplySignature()
        assertEquals("t2\n\nFrom A\n\n$quote", state.quickReplyOutgoingText())

        state.hydrateFrom("t2\n\nFrom A\n\n$quote", quoteStart = 12)
        assertEquals("t2\n\n$quote", state.quickReplyBody)
        assertEquals("t2\n\nFrom A\n\n$quote", state.quickReplyOutgoingText())

        state.openQuickReplyInFullEditor()
        assertEquals("t2\n\nFrom A\n\n$quote", state.body)
    }

    @Test
    fun aReplySavedBeforeItsSignatureIsKnownWaitsForIt() =
        runBlocking {
            val saves = Channel<String>(Channel.UNLIMITED)
            val state = quickReplyState(this, accountId = "d", core = FakeCore { command, payload -> if (command == "mail.saveDraft") saves.trySend(payload) })
            state.appSignatureLoaded = false
            state.quickReplyBody = "t2"
            state.quickReplyDraftId = "draft-1"
            state.autoSaveQuickReplyDraft()
            yield()
            assertTrue(saves.tryReceive().isFailure)

            // Moved on to another conversation meanwhile.
            state.clearQuickReplyText()
            state.selectedCoreThread = null
            state.landAppSignature("<p>App wide</p>")

            assertTrue("t2\\n\\nApp wide" in withTimeout(5_000) { saves.receive() })
        }

    @Test
    fun aDraftWhoseAttachmentsAreLoadingIsNotBlank() {
        val state = quickReplyState()
        state.hydrateFrom("", attachments = true)
        state.quickReplyAttachmentsLoad = CompletableDeferred()

        state.discardQuickReplyDraftIfEmpty()

        assertFalse(state.quickReplyIsBlank())
        assertEquals("draft-1", state.quickReplyDraftId)
    }

    @Test
    fun aDraftDoesNotLeaveTheBarBeforeItsAttachmentsLoad() {
        val state = quickReplyState()
        state.hydrateFrom("t2")
        state.quickReplyAttachmentsLoad = CompletableDeferred()

        state.sendQuickReply()
        state.openQuickReplyInFullEditor()

        assertFalse(state.quickReplySendInFlight)
        assertEquals("t2", state.quickReplyBody)
        assertEquals("draft-1", state.quickReplyDraftId)
    }

    @Test
    fun aDraftWhoseAttachmentsCannotBeReadIsLeftAlone() =
        runBlocking {
            val saves = Channel<String>(Channel.UNLIMITED)
            val state = quickReplyState(this, core = FakeCore { command, payload -> if (command == "mail.saveDraft") saves.trySend(payload) })
            state.hydrateFrom("t2")
            state.quickReplyAttachmentsLoad = CompletableDeferred<List<DraftAttachment>?>().apply { complete(null) }
            state.toggleQuickReplySignature()
            repeat(5) { yield() }
            assertTrue(saves.tryReceive().isFailure)

            state.quickReplyAttachmentsLoad = null
            state.releaseQuickReplyDraft()

            assertEquals("", state.quickReplyDraftId)
            assertTrue(state.quickReplyIsBlank())
        }

    @Test
    fun editsLeftBehindBeforeAFailedAttachmentLoadAreSavedApart() =
        runBlocking {
            val saves = Channel<String>(Channel.UNLIMITED)
            val state = quickReplyState(this, core = FakeCore { command, payload -> if (command == "mail.saveDraft") saves.trySend(payload) })
            state.hydrateFrom("t2")
            val load = CompletableDeferred<List<DraftAttachment>?>()
            state.quickReplyAttachmentsLoad = load
            state.onQuickReplyBodyChange("t2 edited")
            state.flushQuickReplyAutosave()
            yield()

            // Moved on to another conversation meanwhile.
            state.clearQuickReplyText()
            state.quickReplyThreadId = ""
            state.quickReplyDraftId = ""
            state.selectedCoreThread = null
            load.complete(null)

            val saved = withTimeout(5_000) { saves.receive() }
            assertTrue("t2 edited" in saved)
            assertFalse("draft-1" in saved)
        }

    @Test
    fun aLateSignatureIsNotTakenForAnEditWhenTheAttachmentsFail() =
        runBlocking {
            val state = quickReplyState(this, accountId = "d")
            state.appSignatureLoaded = false
            state.hydrateFrom("t2\n\nFrom App")
            state.landAppSignature("<p>From App</p>")
            withTimeout(5_000) { while (state.quickReplyBody != "t2") delay(5) }

            state.releaseQuickReplyDraft()

            assertTrue(state.quickReplyIsBlank())
        }

    @Test
    fun theSwitchOnAnEmptyBarStartsNoNewReply() {
        val state = quickReplyState()
        val generation = state.quickReplyGeneration

        state.toggleQuickReplySignature()

        assertEquals(QuickReplySignature.Off, state.quickReplySignature)
        assertEquals(generation, state.quickReplyGeneration)
    }

    @Test
    fun aDraftSavedWhileItsAttachmentsLoadKeepsThem() =
        runBlocking {
            val saves = Channel<String>(Channel.UNLIMITED)
            val state = quickReplyState(this, core = FakeCore { command, payload -> if (command == "mail.saveDraft") saves.trySend(payload) })
            state.hydrateFrom("t2", attachments = true)
            val load = CompletableDeferred<List<DraftAttachment>?>()
            state.quickReplyAttachmentsLoad = load
            state.toggleQuickReplySignature()
            yield()
            assertTrue(saves.tryReceive().isFailure)

            // Moved on to another conversation meanwhile.
            state.clearQuickReplyText()
            state.selectedCoreThread = null
            load.complete(listOf(DraftAttachment(id = "1", displayName = "plan.pdf", mimeType = "application/pdf", sizeBytes = 1, dataBase64 = "AA==")))

            val saved = withTimeout(5_000) { saves.receive() }
            assertTrue("t2\\n\\nFrom A" in saved)
            assertTrue("plan.pdf" in saved)
        }

    @Test
    fun aDraftHoldingOnlyASignatureIsNotTakenForAnEmptyBar() {
        val state = quickReplyState()

        // An attachment-only reply: blank, leaving the thread would discard it
        // before its attachment has loaded.
        state.hydrateFrom("From A")

        assertFalse(state.quickReplyIsBlank())
        assertEquals("From A", state.quickReplyOutgoingText())
    }

    @Test
    fun aDraftLoadedBeforeTheAppSignatureLandsIsLookedAtAgain() =
        runBlocking {
            val state = quickReplyState(this, accountId = "d")
            state.appSignatureLoaded = false
            state.hydrateFrom("t2\n\nApp wide")
            assertEquals("t2\n\nApp wide", state.quickReplyBody)

            state.landAppSignature("<p>App wide</p>")
            yield()

            assertEquals("t2", state.quickReplyBody)
            assertEquals("t2\n\nApp wide", state.quickReplyOutgoingText())
        }

    @Test
    fun aLateAppSignatureDoesNotOverwriteWhatTheUserTyped() =
        runBlocking {
            val state = quickReplyState(this, accountId = "d")
            state.appSignatureLoaded = false
            state.hydrateFrom("t2\n\nApp wide")
            state.quickReplyBody = "already typing"

            state.landAppSignature("<p>App wide</p>")
            yield()

            assertEquals("already typing", state.quickReplyBody)
        }

    @Test
    fun aReplyIsNotSentBeforeItsSignatureIsKnown() {
        val state = quickReplyState(accountId = "d")
        state.appSignatureLoaded = false
        state.quickReplyBody = "t2"

        state.sendQuickReply()

        assertFalse(state.quickReplySendInFlight)
        assertEquals("t2", state.quickReplyBody)
    }

    @Test
    fun rewritingTheSignatureChangesWhatAnOpenReplySends() {
        // Account "d" follows the app-wide signature rather than its own.
        val state = quickReplyState(accountId = "d")
        state.appSignatureHtml = "<p>App wide</p>"
        state.quickReplyBody = "half typed"

        state.appSignatureHtml = "<p>Rewritten</p>"

        assertEquals("half typed\n\nRewritten", state.quickReplyOutgoingText())
    }

    @Test
    fun escalatingLeavesTheSignatureToTheComposer() {
        val state = quickReplyState()
        state.quickReplyBody = "t2"

        state.openQuickReplyInFullEditor()

        // Inserted and tracked by the composer, so a later change of identity
        // can swap it.
        assertEquals("t2\n\nFrom A", state.body)
        assertEquals("From A", state.composeSignature?.text)
        assertEquals("", state.quickReplyBody)
    }

    @Test
    fun escalatingAReplyOfOnlyAnAttachmentLeavesSomethingToKeep() {
        val state = quickReplyState()
        state.quickReplyAttachments = listOf(DraftAttachment(id = "1", displayName = "note.m4a"))

        state.openQuickReplyInFullEditor()

        assertEquals(1, state.attachments.size)
        assertFalse(state.composeIsBlank())
    }

    @Test
    fun escalatingWithTheSignatureOffLeavesItOff() {
        val state = quickReplyState()
        state.quickReplyBody = "t2"
        state.toggleQuickReplySignature()

        state.openQuickReplyInFullEditor()
        assertEquals("t2", state.body)

        state.changeComposeIdentity("b", "b@example.com")
        assertEquals("t2", state.body)
        assertEquals(QuickReplySignature.On, state.quickReplySignature)
    }

    @Test
    fun escalatingAnEditedSignatureDoesNotProduceASecond() {
        val state = quickReplyState()
        state.hydrateFrom("t2\n\nFrom A\nbut mine now")

        state.openQuickReplyInFullEditor()

        assertEquals("t2\n\nFrom A\nbut mine now", state.body)
        assertNull(state.composeSignature)
    }

    @Test
    fun aQuotedReplyFoldsTheQuoteAwayUnderTheSignature() =
        runBlocking {
            val state = quickReplyState(this)
            state.quoteReplies = true

            state.replyToMessage(state.messages.single(), replyAll = false)
            yield()

            assertEquals("\n\nFrom A", state.body)
            assertEquals("\n\n${attribution()}\n> Original message", state.composeFoldedQuote?.text)
            assertTrue(state.composeIsBlank())

            // Unfolded, it joins the body under the signature, and is still not
            // the user's writing.
            state.expandComposeQuote()
            assertEquals("\n\nFrom A\n\n${attribution()}\n> Original message", state.body)
            assertNull(state.composeFoldedQuote)
            assertEquals(attribution(), state.composeQuoteMarker)
            assertTrue(state.composeIsBlank())
            state.body = "Sounds good${state.body}"
            assertFalse(state.composeIsBlank())
        }

    @Test
    fun removingAFoldedQuoteDropsIt() =
        runBlocking {
            val state = quickReplyState(this)
            state.quoteReplies = true
            state.replyToMessage(state.messages.single(), replyAll = false)
            yield()

            state.removeComposeQuote()

            assertNull(state.composeFoldedQuote)
            assertEquals("\n\nFrom A", state.body)
        }

    @Test
    fun anUnquotedReplyStaysEmpty() {
        val state = quickReplyState()

        state.replyToMessage(state.messages.single(), replyAll = false)

        assertEquals("\n\nFrom A", state.body)
    }

    @Test
    fun escalatingAQuotedReplyQuotesUnderTheTextAndSignature() =
        runBlocking {
            val state = quickReplyState(this)
            state.quoteReplies = true
            state.quickReplyBody = "t2"

            state.openQuickReplyInFullEditor()
            yield()

            assertEquals("t2\n\nFrom A", state.body)
            assertEquals("\n\n${attribution()}\n> Original message", state.composeFoldedQuote?.text)
            assertEquals("From A", state.composeSignature?.text)
        }

    @Test
    fun escalatingABarThatAlreadyHoldsItsQuoteDoesNotQuoteAgain() =
        runBlocking {
            val state = quickReplyState(this)
            state.quoteReplies = true
            // A saved quoted reply, hydrated into the bar.
            state.hydrateFrom("t2\n\nFrom A\n\n${attribution()}\n> Original message")

            state.openQuickReplyInFullEditor()
            yield()

            assertEquals("t2\n\nFrom A\n\n${attribution()}\n> Original message", state.body)
            assertNull(state.composeSignature)
            assertNull(state.composeFoldedQuote)
        }

    @Test
    fun escalatingKeepsWhatWasTypedWhileTheQuoteLoaded() =
        runBlocking {
            val state = quickReplyState(this)
            state.quoteReplies = true
            state.quickReplyBody = "t2"

            state.openQuickReplyInFullEditor()
            // Still loading the quote: the bar takes another keystroke.
            state.quickReplyBody = "t2 and more"
            yield()

            assertEquals("t2 and more\n\nFrom A", state.body)
        }

    /** An older message by someone else, quoting an earlier one, above the conversation's newest. */
    private fun MeronMobileState.addOlderMessage(): MessageBody {
        val own = "Bob's point"
        val older =
            MessageBody(
                id = "older",
                folderId = "INBOX",
                from = "Bob",
                fromAddr = "bob@example.com",
                to = "a@example.com",
                subject = "Subject",
                body = "$own\n\nOn Mon, Ann wrote:\n> First",
                bodyQuoteStart = own.length + 2,
                messageId = "older@example.com",
            )
        messages = listOf(older) + messages
        return older
    }

    private fun bobsQuote() = "On ${formatMessageFullTimestamp(0)}, Bob <bob@example.com> wrote:\n> Bob's point"

    @Test
    fun aChosenMessageIsWhatTheBarAnswersUntilLetGo() {
        val state = quickReplyState()
        val older = state.addOlderMessage()
        assertEquals("root", state.quickReplyAnswered()?.id)

        state.chooseReplyTarget(older)
        assertEquals("older", state.quickReplyAnswered()?.id)
        assertEquals("bob@example.com", state.quickReplyRecipients().to)
        // The conversation beside it, and the conversation's own actions, are not affected.
        assertEquals("root", state.conversationActionTarget(state.selectedCoreThread, state.messages)?.id)

        state.clearReplyTarget()
        assertEquals("root", state.quickReplyAnswered()?.id)

        state.chooseReplyTarget(older)
        state.clearQuickReplyText()
        assertNull(state.quickReplyTarget)
    }

    @Test
    fun aDraftOrAnUnsentReplyCannotBeChosen() {
        val state = quickReplyState()
        val root = state.messages.single()

        state.chooseReplyTarget(root.copy(folderId = "Drafts", folderRole = "drafts"))
        state.chooseReplyTarget(root.copy(sendStatus = SendStatus.Sending))
        state.chooseReplyTarget(root.copy(messageId = ""))

        assertNull(state.quickReplyTarget)
    }

    @Test
    fun sendingAnswersAndQuotesOnlyTheChosenMessage() =
        runBlocking {
            val sends = Channel<String>(Channel.UNLIMITED)
            val state = quickReplyState(this, core = FakeCore { command, payload -> if (command == "mail.send") sends.trySend(payload) })
            state.chooseReplyTarget(state.addOlderMessage())
            state.quickReplyBody = "Agreed"

            state.sendQuickReply()

            assertNull(state.quickReplyTarget)
            val sent = withTimeout(5_000) { sends.receive() }
            assertTrue("older@example.com" in sent, sent)
            assertTrue("bob@example.com" in sent, sent)
            assertTrue("> Bob's point" in sent, sent)
            assertFalse("> First" in sent, sent)
        }

    @Test
    fun aSavedReplyComesBackToItsChosenMessage() =
        runBlocking {
            val saves = Channel<String>(Channel.UNLIMITED)
            val state = quickReplyState(this, core = FakeCore { command, payload -> if (command == "mail.saveDraft") saves.trySend(payload) })
            state.quickReplyBody = "Agreed"
            state.chooseReplyTarget(state.addOlderMessage())
            val saved = withTimeout(5_000) { saves.receive() }
            assertTrue("older@example.com" in saved, saved)
            assertTrue("> Bob's point" in saved, saved)

            // Line endings and trailing space don't survive mail.
            state.hydrateFrom("Agreed\n\nFrom A\n\n${bobsQuote()} \n", inReplyTo = "<older@example.com>", to = "bob@example.com")
            assertEquals("older", state.quickReplyTarget?.id)
            assertEquals("Agreed", state.quickReplyBody)
            assertEquals(QuickReplySignature.On, state.quickReplySignature)
        }

    @Test
    fun aSavedReplyWithoutItsQuoteIntactAnswersTheConversation() {
        val state = quickReplyState()
        state.addOlderMessage()

        state.hydrateFrom("Agreed", inReplyTo = "older@example.com")
        assertNull(state.quickReplyTarget)

        val edited = "Agreed\n\n${bobsQuote()}\n\nand more"
        state.hydrateFrom(edited, inReplyTo = "older@example.com")
        assertNull(state.quickReplyTarget)
        assertEquals(edited, state.quickReplyBody)
    }

    @Test
    fun encryptedMailStaysOutOfTheSavedDraftButIsStillAnswered() {
        val state = quickReplyState()
        val older = state.addOlderMessage().copy(crypto = MessageCrypto(encrypted = true, signed = true, trust = "verified"))
        state.messages = listOf(older) + state.messages.drop(1)

        assertEquals("Agreed", withDraftReplyQuote("Agreed", older))
        state.hydrateFrom("Agreed", inReplyTo = "older@example.com", to = "bob@example.com")
        assertEquals("older", state.quickReplyTarget?.id)
    }

    @Test
    fun onlyAClearSwipeLeftAnswers() {
        assertTrue(claimsReplySwipe(dx = -30f, dy = 5f, slop = 10f))
        assertFalse(claimsReplySwipe(dx = 30f, dy = 5f, slop = 10f))
        assertFalse(claimsReplySwipe(dx = -15f, dy = 0f, slop = 10f))
        assertFalse(claimsReplySwipe(dx = -30f, dy = 20f, slop = 10f))
    }

    private fun MeronMobileState.setDefaults(
        accountId: String,
        defaults: ComposeDefaults?,
    ) {
        coreAccounts = coreAccounts.map { if (it.id == accountId) it.copy(composeDefaults = defaults) else it }
    }

    private val defaults = ComposeDefaults(replyTo = "team@example.com", cc = "records@example.com", bcc = "archive@example.com")

    @Test
    fun aNewMessageStartsWithItsAccountsAddressesAndIsStillBlank() {
        val state = composeState()
        state.setDefaults("a", defaults)
        state.setDefaults("b", ComposeDefaults(cc = "b-records@example.com"))

        state.openCompose()
        assertEquals(listOf("records@example.com"), parseRecipients(state.cc).first)
        assertEquals(listOf("archive@example.com"), parseRecipients(state.bcc).first)
        assertEquals("team@example.com", state.replyTo)
        assertTrue(state.composeIsBlank())

        state.changeComposeIdentity("b", "b@example.com")
        assertEquals(listOf("b-records@example.com"), parseRecipients(state.cc).first)
        assertEquals("", state.bcc)
        assertEquals("", state.replyTo)
        assertTrue(state.composeIsBlank())

        // Taking one out is a change of the user's own, for this message.
        state.cc = ""
        assertFalse(state.composeIsBlank())
        state.openCompose()
        assertEquals(listOf("records@example.com"), parseRecipients(state.cc).first)
    }

    @Test
    fun aNewMessageIsSentFromTheDefaultAlias() {
        val state = composeState()
        state.coreAccounts = state.coreAccounts.map { it.copy(aliases = listOf(AccountAlias(email = "${it.id}-alias@example.com"))) }
        state.setDefaults("a", ComposeDefaults(from = "a-alias@example.com"))
        state.setDefaults("b", ComposeDefaults(from = "b-alias@example.com"))

        state.openCompose()
        assertEquals("a-alias@example.com", state.selectedComposeIdentity()?.email)
        assertTrue(state.composeIsBlank())
        state.body = "Hello"
        assertEquals("a-alias@example.com", state.composeUnsent()?.from)

        state.openComposeTo("ada@example.com", "b")
        assertEquals("b-alias@example.com", state.selectedComposeIdentity()?.email)

        // The account's own address can still be picked.
        state.changeComposeIdentity("b", "b@example.com")
        assertEquals("b@example.com", state.selectedComposeIdentity()?.email)

        // Kept with the account it falls back to once its own can't send.
        state.body = "Hello"
        state.coreAccounts = state.coreAccounts.map { if (it.id == "b") it.copy(needsReconnect = true) else it }
        assertEquals("a" to "a-alias@example.com", state.composeUnsent()?.let { it.accountId to it.from })
    }

    @Test
    fun aReplyInTheComposerGetsTheAddressesOnce() {
        val state = quickReplyState()
        state.setDefaults("a", defaults.copy(cc = "them@example.com"))
        state.quickReplyBody = "Hello"

        state.openQuickReplyInFullEditor()

        assertEquals("", state.cc)
        assertEquals(listOf("archive@example.com"), parseRecipients(state.bcc).first)
        assertEquals("team@example.com", state.replyTo)
        assertEquals("team@example.com", state.currentComposeDraft().replyTo)
    }

    @Test
    fun theReplyBarShowsAndSendsTheAddresses() =
        runBlocking {
            val sends = Channel<String>(Channel.UNLIMITED)
            val state = quickReplyState(this, core = FakeCore { command, payload -> if (command == "mail.send") sends.trySend(payload) })
            state.setDefaults("a", defaults)
            assertEquals(ReplyRecipients("them@example.com", "records@example.com", "archive@example.com"), state.quickReplyRecipients().let { it.copy(cc = it.cc.trim(' ', ','), bcc = it.bcc.trim(' ', ',')) })
            state.quickReplyBody = "Hello"

            state.sendQuickReply()

            assertEquals("archive@example.com", state.messages.last().bcc)
            val sent = withTimeout(5_000) { sends.receive() }
            assertTrue("\"cc\":\"records@example.com\"" in sent, sent)
            assertTrue("\"bcc\":\"archive@example.com\"" in sent, sent)
            assertTrue("\"reply_to\":\"team@example.com\"" in sent, sent)
        }

    @Test
    fun aSavedReplyComesBackToTheBarOnlyWithTheAddressesTheBarWouldGiveIt() {
        val state = quickReplyState()
        state.setDefaults("a", defaults)
        val draft =
            MessageBody(
                id = "draft-row",
                folderId = "Drafts",
                from = "Me",
                to = "them@example.com",
                cc = "Records <records@example.com>",
                bcc = "archive@example.com",
                replyTo = "team@example.com",
                subject = "Re: Subject",
                body = "Agreed",
                messageId = "draft-1",
            )

        // One of them taken out in the full composer: the bar would add it again.
        for (edited in listOf(draft.copy(cc = ""), draft.copy(bcc = ""), draft.copy(replyTo = ""), draft.copy(bcc = "other@example.com"), draft.copy(cc = "${draft.cc}, more@example.com"))) {
            state.hydrateQuickReplyFromTailDraft(state.quickReplyThreadId, state.messages + edited)
            assertEquals("", state.quickReplyDraftId)
        }
        state.hydrateQuickReplyFromTailDraft(state.quickReplyThreadId, state.messages + draft)
        assertEquals("draft-1", state.quickReplyDraftId)
    }

    @Test
    fun onlyWholeAddressesCanBeSavedAsDefaults() {
        assertTrue(areCompleteRecipients(""))
        assertTrue(areCompleteRecipients("Records <records@example.com>, ada@example.com, "))
        assertFalse(areCompleteRecipients("archive@"))
        assertFalse(areCompleteRecipients("Records <records@example.com"))
        assertFalse(areCompleteRecipients("Records <records@example.com> unfinished"))
        assertFalse(areCompleteRecipients("alice, ada@example.com"))
        assertEquals("ada@example.com, bob@example.com", finishedRecipients("ada@example.com, bob@example.com, "))
    }

    @Test
    fun aFailedSaveGoesBackToTheAddressesLastSaved() =
        runBlocking {
            var writes = 0
            val core =
                FakeCore { command, _ ->
                    if (command == "account.setComposeDefaults" && ++writes > 1) error("unavailable")
                }
            val state = composeState(this, core)
            val first = ComposeDefaults(cc = "one@example.com")

            for (next in listOf(first, first.copy(bcc = "two@example.com"), first.copy(bcc = "three@example.com"))) {
                state.saveAccountComposeDefaults(state.coreAccounts.first(), next)
            }
            val shown = state.coreAccounts.first().composeDefaults
            assertEquals("three@example.com", shown?.bcc)
            withTimeout(5_000) { while (state.savedComposeDefaults.isNotEmpty()) delay(5) }

            assertEquals(3, writes)
            assertEquals(first, state.coreAccounts.first().composeDefaults)
        }

    @Test
    fun aReopenedDraftKeepsItsOwnAddresses() =
        runBlocking {
            val state = quickReplyState(this)
            state.setDefaults("a", defaults)
            state.setDefaults("b", defaults)
            val draft = state.messages.single().copy(id = "d", folderId = "Drafts", cc = "", bcc = "", replyTo = "elsewhere@example.com", messageId = "draft-1")

            state.openDraftCompose(draft, state.selectedCoreThread!!)
            withTimeout(5_000) { while (state.screen != Screen.Compose) delay(5) }

            assertEquals("", state.cc)
            assertEquals("elsewhere@example.com", state.replyTo)
            state.changeComposeIdentity("b", "b@example.com")
            assertEquals("", state.cc + state.bcc)
            assertEquals("elsewhere@example.com", state.replyTo)
        }

    /** A draft reply at the tail of the conversation, loaded into the bar. */
    private fun MeronMobileState.hydrateFrom(
        saved: String,
        quoteStart: Int? = null,
        attachments: Boolean = false,
        inReplyTo: String = "",
        to: String = "them@example.com",
    ) {
        clearQuickReplyText()
        quickReplyDraftId = ""
        val draft =
            MessageBody(
                id = "draft-row",
                folderId = "Drafts",
                from = "Me",
                to = to,
                subject = "Re: Subject",
                body = saved,
                messageId = "draft-1",
                bodyQuoteStart = quoteStart,
                hasAttachments = attachments,
                inReplyTo = inReplyTo,
            )
        hydrateQuickReplyFromTailDraft(quickReplyThreadId, messages + draft)
    }

    private fun MeronMobileState.landAppSignature(html: String) {
        appSignatureHtml = html
        appSignatureLoaded = true
        appSignatureLoadCompletion.complete(Unit)
    }

    private fun attribution() = "On ${formatMessageFullTimestamp(0)}, Them <them@example.com> wrote:"

    private fun quickReplyState(
        scope: CoroutineScope = CoroutineScope(EmptyCoroutineContext),
        accountId: String = "a",
        core: MeronCore = FakeCore(),
    ): MeronMobileState {
        val state = composeState(scope, core)
        state.coreAccounts = state.coreAccounts + account("d", SignatureSpec("global", ""))
        val thread =
            ThreadSummary(
                id = "t-1",
                accountId = accountId,
                folder = "INBOX",
                subject = "Subject",
                sender = "them@example.com",
            )
        state.selectedCoreThread = thread
        state.quickReplyThreadId = thread.backendThreadId()
        state.messages =
            listOf(
                MessageBody(
                    id = "root",
                    folderId = "INBOX",
                    from = "Them",
                    fromAddr = "them@example.com",
                    to = "$accountId@example.com",
                    subject = "Subject",
                    body = "Original message",
                    messageId = "root@example.com",
                ),
            )
        return state
    }

    private fun composeState(
        scope: CoroutineScope = CoroutineScope(EmptyCoroutineContext),
        core: MeronCore = FakeCore(),
        services: PlatformServices = FakePlatformServices(),
    ): MeronMobileState {
        val state = testState(scope, core, services)
        state.coreAccounts =
            listOf(
                account("a", SignatureSpec("custom", "<p>From A</p>")),
                account("b", SignatureSpec("custom", "<p>From B</p>")),
                account("c", SignatureSpec("none", "<p>Unused</p>")),
            )
        state.selectedCoreAccountId = "a"
        state.appSignatureLoaded = true
        return state
    }

    private fun account(
        id: String,
        signature: SignatureSpec,
    ) = AccountSummary(id = id, email = "$id@example.com", signature = signature)

    private fun testState(
        scope: CoroutineScope,
        core: MeronCore = FakeCore(),
        services: PlatformServices = FakePlatformServices(),
    ): MeronMobileState =
        MeronMobileState(
            scope = scope,
            core = core,
            coreLoaded = true,
            prefs = FakePreferences(),
            kanbanPrefs = FakePreferences(),
            services = services,
            locale = FakeLocaleController(),
            mobileHost = DefaultMobileHost(),
            settingsMirror = SettingsMirror(FakeCore(), FakePreferences()) { true },
        )

    private class FakeDeviceContacts : DeviceContacts {
        var answer = false
        var granted = false

        override fun allowed(): Boolean = granted

        override fun requestAccess(onResult: (Boolean) -> Unit) {
            granted = answer
            onResult(answer)
        }

        override fun search(
            query: String,
            limit: Int,
        ): List<ContactSuggestion> = listOf(ContactSuggestion("Dan", "dan@example.com"))
    }

    private class FakePlatformServices(
        override val deviceContacts: DeviceContacts? = null,
    ) : PlatformServices {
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

    private class FakePreferences : AppPreferences {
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

    private class FakeLocaleController : LocaleController {
        override fun systemLanguageTag(): String = ""

        override fun applySystem(tag: String) {}

        override fun deviceLanguageTag(): String = "en-US"

        override fun displayName(tag: String): String = tag
    }

    private class FakeCore(
        private val onInvoke: (command: String, payloadJson: String) -> Unit = { _, _ -> },
    ) : MeronCore {
        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String {
            onInvoke(command, payloadJson)
            return if (command == "mail.allocateIdentity") """{"message_id":"allocated-1"}""" else "{}"
        }

        override fun events(): CoreEventStream =
            object : CoreEventStream {
                override fun subscribe(listener: (CoreEvent) -> Unit): CloseableHandle = CloseableHandle {}
            }

        override suspend fun protocolVersion(): Int = 0
    }
}
