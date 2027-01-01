package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.AccountAlias
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MessageCrypto
import jp.nonbili.meron.shared.MobileCommand
import jp.nonbili.meron.shared.ProxySpec
import jp.nonbili.meron.shared.SendStatus
import jp.nonbili.meron.shared.SignatureSpec
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.protocol.ComposeDefaults
import jp.nonbili.meron.shared.protocol.DraftForwards
import jp.nonbili.meron.shared.toReplyMailParams
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.yield
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

class ComposeSaveLifecycleTest {
    @Test
    fun unauthenticatedEncryptedMailCannotBeForwardedOrEditedAsNew() =
        runBlocking {
            val state = state(SaveCore(), this)
            state.body = "Current composer"
            val generation = state.composeSessionGeneration
            val message =
                MessageBody(
                    "untrusted",
                    from = "sender",
                    to = "me",
                    subject = "s",
                    body = "unauthenticated secret",
                    crypto =
                        jp.nonbili.meron.shared
                            .MessageCrypto(encrypted = true),
                )
            for (forward in listOf(true, false)) {
                state.openMessageCompose(message, forward)
                assertEquals(generation, state.composeSessionGeneration)
                assertEquals("Current composer", state.body)
            }
        }

    @Test
    fun openPgpUnwrapsNativeResponseEnvelope() =
        runBlocking {
            val result = state(SaveCore(), this).pgp("pgp.account.state", kotlinx.serialization.json.buildJsonObject {})
            assertEquals("true", result["enabled"].toString())
            assertEquals(null, result["result"])
        }

    @Test
    fun partialDeliveryWarnsWithoutOfferingAResend() =
        runBlocking {
            val state = state(SaveCore(), this)
            state.warnUndelivered("""{"ok":true,"undelivered":["blind@example.com"]}""")
            assertTrue(state.errorBanner.orEmpty().contains("blind@example.com"))
            assertEquals(null, state.pendingComposeSend)
            state.errorBanner = null
            state.warnUndelivered("""{"id":1,"result":{"ok":true,"undelivered":["native@example.com"]}}""")
            assertTrue(state.errorBanner.orEmpty().contains("native@example.com"))
            assertEquals(null, state.pendingComposeSend)
            state.errorBanner = null
            state.warnUndelivered("""{"ok":true,"unconfirmed":["maybe@example.com"]}""")
            assertTrue(state.errorBanner.orEmpty().contains("maybe@example.com"))
            assertTrue(state.errorBanner.orEmpty().contains("duplicate"))
        }

    @Test
    fun encryptedSaveKeepsItsPolicyWhenAnotherComposerOpens() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            state.openCompose()
            state.to = "you@example.com"
            state.subject = "Encrypted draft"
            state.body = "Secret${state.body}"
            state.composeEncrypt = true
            state.autoSaveComposeDraft()
            core.firstSaveStarted.await()
            state.openCompose()
            state.composeEncrypt = false
            core.releaseFirstSave.complete(Unit)
            core.firstSaveFinished.await()
            assertTrue(core.savedPayloads.single().contains("\"encrypt\":true"))
        }

    @Test
    fun fullComposeSavesAreSerialized() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            state.openCompose()
            state.to = "you@example.com"
            state.subject = "First"
            state.body = "First body${state.body}"

            state.autoSaveComposeDraft()
            core.firstSaveStarted.await()
            state.subject = "Second"
            state.autoSaveComposeDraft()
            yield()

            assertEquals(1, core.saveCalls)
            core.releaseFirstSave.complete(Unit)
            core.secondSaveFinished.await()

            assertEquals(2, core.saveCalls)
            assertTrue(core.savedPayloads[0].contains("\"subject\":\"First\""))
            assertTrue(core.savedPayloads[1].contains("\"subject\":\"Second\""))
            assertEquals("draft-1@example.com", state.composeDraftId)
        }

    @Test
    fun obsoleteSaveDiscardsItsAllocatedRemoteDraft() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            state.openCompose()
            state.to = "old@example.com"
            state.subject = "Old"
            state.body = "Old body${state.body}"

            state.autoSaveComposeDraft()
            core.firstSaveStarted.await()
            state.openCompose()
            core.releaseFirstSave.complete(Unit)
            core.discardFinished.await()

            assertTrue(core.discardPayloads.single().contains("draft-1@example.com"))
            assertEquals("", state.composeDraftId)
            assertEquals("", state.to)
        }

    @Test
    fun closingSaveSurvivesOpeningAnotherComposer() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            state.openCompose()
            state.to = "saved@example.com"
            state.subject = "Keep me"
            state.body = "Closing body${state.body}"

            state.closeCompose()
            core.firstSaveStarted.await()
            state.openCompose()
            core.releaseFirstSave.complete(Unit)
            core.firstSaveFinished.await()
            yield()

            assertEquals(1, core.saveCalls)
            assertTrue(core.savedPayloads.single().contains("\"subject\":\"Keep me\""))
            assertTrue(core.discardPayloads.isEmpty())
            assertEquals("", state.to)
        }

    @Test
    fun saveResultCannotCrossAnAccountSwitch() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            state.openCompose()
            state.to = "old@example.com"
            state.subject = "Old account"
            state.body = "Old body${state.body}"

            state.autoSaveComposeDraft()
            core.firstSaveStarted.await()
            state.changeComposeIdentity("b", "b@example.com")
            core.releaseFirstSave.complete(Unit)
            core.discardFinished.await()

            assertEquals("b", state.composeFromAccountId)
            assertEquals("", state.composeDraftId)
            assertEquals("", state.composeDraftAccountId)
            assertTrue(core.discardPayloads.single().contains("draft-1@example.com"))
        }

    @Test
    fun existingIdAutosaveCannotResurrectAfterSend() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            state.openCompose()
            state.to = "you@example.com"
            state.subject = "Send"
            state.body = "Send body${state.body}"
            state.composeDraftId = "existing-a@example.com"
            state.composeDraftSaved = true
            state.composeDraftAccountId = "a"

            state.autoSaveComposeDraft()
            core.firstSaveStarted.await()
            state.sendMail()
            yield()
            assertEquals(0, core.sendCalls)
            core.releaseFirstSave.complete(Unit)
            core.sendFinished.await()
            core.discardFinished.await()
            awaitState { !state.composeSendInFlight && state.composeDraftId.isEmpty() }

            assertEquals("", state.composeDraftId)
            assertEquals(false, state.composeDraftSaved)
            assertEquals(1, core.discardPayloads.size)
            assertTrue(core.discardPayloads.single().contains("existing-a@example.com"))
        }

    @Test
    fun failedPostSendDraftDiscardIsRetried() =
        runBlocking {
            val core = SaveCore().apply { discardFailuresLeft = 1 }
            val state = state(core, this)
            state.sentDraftDiscardRetryDelaysMs = listOf(1L)
            state.openCompose()
            state.to = "you@example.com"
            state.subject = "Send"
            state.body = "Send body${state.body}"
            state.composeDraftId = "existing-a@example.com"
            state.composeDraftSaved = true
            state.composeDraftAccountId = "a"

            state.sendMail()
            core.sendFinished.await()
            core.discardFinished.await()
            withTimeout(1_000) {
                while (state.composeSendInFlight || core.discardPayloads.size < 2) yield()
            }
            awaitState { state.quickReplyConsumedDraftIds.isEmpty() }

            // Retried on its own rather than parked until some later draft save.
            assertTrue(core.discardPayloads.all { it.contains("existing-a@example.com") })
            assertTrue(state.composeDraftCleanupOwners.isEmpty())
            assertEquals("", state.composeDraftId)
        }

    @Test
    fun completedQuickReplySaveSurvivesNavigationWithoutMutatingTheNewThread() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            state.selectedCoreThread =
                ThreadSummary(id = "old", accountId = "a", folder = "INBOX", subject = "Old", sender = "old@example.com")
            state.quickReplyThreadId = "old"
            state.messages =
                listOf(
                    MessageBody(
                        id = "old-message",
                        folderId = "INBOX",
                        from = "Old",
                        fromAddr = "old@example.com",
                        to = "a@example.com",
                        subject = "Old",
                        body = "Original",
                        messageId = "old@example.com",
                    ),
                )
            state.quickReplyBody = "Saved reply"
            state.quickReplyDraftId = "existing-reply@example.com"
            state.quickReplyDraftSaved = true

            state.autoSaveQuickReplyDraft()
            core.firstSaveStarted.await()
            state.selectedCoreThread =
                ThreadSummary(id = "new", accountId = "a", folder = "INBOX", subject = "New", sender = "new@example.com")
            state.quickReplyThreadId = "new"
            state.quickReplyBody = "New thread reply"
            state.quickReplyDraftId = "new-reply@example.com"
            ++state.quickReplyGeneration
            core.releaseFirstSave.complete(Unit)
            core.firstSaveFinished.await()
            yield()

            assertTrue(core.discardPayloads.isEmpty())
            assertEquals("new", state.quickReplyThreadId)
            assertEquals("New thread reply", state.quickReplyBody)
            assertEquals("new-reply@example.com", state.quickReplyDraftId)
        }

    @Test
    fun obsoleteQuickReplySavePublishesItsNewRemoteIdForTheSameEditor() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("First version")

            state.autoSaveQuickReplyDraft()
            core.firstSaveStarted.await()
            state.onQuickReplyBodyChange("Second version")
            core.releaseFirstSave.complete(Unit)
            core.firstSaveFinished.await()
            withTimeout(1_000) {
                while (state.quickReplyDraftId.isBlank()) yield()
            }
            assertEquals("draft-1@example.com", state.quickReplyDraftId)

            state.autoSaveQuickReplyDraft()
            core.secondSaveFinished.await()

            assertEquals(1, core.allocationCalls)
            assertTrue(core.savedPayloads[1].contains("\"draft_id\":\"draft-1@example.com\""))
            assertTrue(core.discardPayloads.isEmpty())
        }

    @Test
    fun quickReplySendWaitingForSaveDiscardsTheNewlyAllocatedDraft() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("Reply")

            state.autoSaveQuickReplyDraft()
            core.firstSaveStarted.await()
            state.sendQuickReply()
            yield()
            assertEquals(0, core.sendCalls)
            core.releaseFirstSave.complete(Unit)
            core.sendFinished.await()
            core.discardFinished.await()

            assertEquals(2, core.allocationCalls)
            assertTrue(core.discardPayloads.single().contains("draft-1@example.com"))
        }

    @Test
    fun quickReplyUsesBackendThreadIdForAutosaveAndSendOwnership() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state, rowId = "account#INBOX#thread", backendThreadId = "account#thread")
            state.onQuickReplyBodyChange("Reply")

            state.autoSaveQuickReplyDraft()
            core.firstSaveStarted.await()
            core.releaseFirstSave.complete(Unit)
            core.firstSaveFinished.await()
            withTimeout(1_000) {
                while (state.quickReplyDraftId.isBlank()) yield()
            }

            assertEquals("draft-1@example.com", state.quickReplyDraftId)
            state.sendQuickReply()
            core.sendFinished.await()
            core.discardFinished.await()
            withTimeout(1_000) {
                while (state.quickReplySendInFlight) yield()
            }

            assertEquals(1, core.saveCalls)
            assertTrue(core.discardPayloads.single().contains("draft-1@example.com"))
        }

    @Test
    fun sendDoesNotClaimAMatchingLoadedDraftWithoutOwnership() =
        runBlocking {
            val unrelatedDraft = consumedDraft().copy(messageId = "meron-draft-full-editor@gmail.com")
            val core = SaveCore().apply { threadReadResponse = threadReadWithConsumedDraft(unrelatedDraft.messageId) }
            val state = state(core, this)
            prepareQuickReply(state)
            state.messages = state.messages + unrelatedDraft
            state.onQuickReplyBodyChange("Reply")

            state.sendQuickReply()
            core.sendFinished.await()
            awaitState { !state.quickReplySendInFlight && core.threadReadCalls > 0 }

            assertTrue(core.discardPayloads.isEmpty())
            assertTrue(state.messages.any { it.id == "draft-row" })
        }

    @Test
    fun schedulingAQuickReplyQueuesItWithoutABubbleAndHandsItsDraftToTheCore() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("Later")
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true

            state.sendQuickReply(4_000_000_000)
            assertTrue(state.quickReplyIsBlank())
            assertTrue(state.messages.none { it.body.startsWith("Later") })
            awaitState { core.schedulePayloads.isNotEmpty() && !state.quickReplySendInFlight }

            val payload = core.schedulePayloads.single()
            assertTrue(payload.contains("\"send_at\":4000000000"))
            assertTrue(payload.contains("\"source_draft_id\":\"reply-draft@example.com\""))
            // A Meron server's name for it.
            assertTrue(payload.contains("\"draft_id\":\"reply-draft@example.com\""))
            assertTrue(payload.contains("original@example.com"))
            assertEquals(0, core.sendCalls)
            assertTrue(core.discardPayloads.isEmpty())
            assertEquals("", state.quickReplyDraftId)
            // Its draft may outlive the queuing: it must not fill the bar again.
            assertTrue("reply-draft@example.com" in state.quickReplyConsumedDraftIds)
        }

    @Test
    fun aQuickReplyThatCannotBeScheduledReturnsToTheBar() =
        runBlocking {
            val core = SaveCore().apply { scheduleFails = true }
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("Later")

            state.sendQuickReply(4_000_000_000)
            awaitState { core.schedulePayloads.isNotEmpty() && !state.quickReplySendInFlight }

            assertEquals("Later", state.quickReplyBody)
            assertEquals("", state.quickReplyFailure)
            assertEquals(null, state.pendingQuickReplySend)
            assertEquals(1, state.messages.size)
        }

    @Test
    fun aReplyThatCannotBeScheduledIsSavedToDraftsOnceTheBarHasMovedOn() =
        runBlocking {
            val core =
                SaveCore().apply {
                    scheduleFails = true
                    holdSchedule = CompletableDeferred()
                }
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("Later")

            state.sendQuickReply(4_000_000_000)
            awaitState { core.schedulePayloads.isNotEmpty() }
            state.onQuickReplyBodyChange("Next")
            state.quickReplyAutosaveJob?.cancel()
            core.holdSchedule?.complete(Unit)
            awaitState { core.savedPayloads.isNotEmpty() && state.locallyDraftedThreadIds.isNotEmpty() }

            assertTrue(core.savedPayloads.single().contains("\"body\":\"Later\\n\\nFrom A\""))
            assertEquals("Next", state.quickReplyBody)
            assertEquals("", state.quickReplyFailure)
            assertTrue(state.messages.none { it.body.startsWith("Later") })
        }

    @Test
    fun rescuingAnUnscheduledReplyLeavesTheDraftOfTheNextOneAlone() =
        runBlocking {
            val core =
                SaveCore().apply {
                    scheduleFails = true
                    holdSchedule = CompletableDeferred()
                    saveFailuresLeft = 1
                }
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            state.sentDraftDiscardRetryDelaysMs = listOf(20L)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("Later")

            state.sendQuickReply(4_000_000_000)
            awaitState { core.schedulePayloads.isNotEmpty() }
            // The next reply keeps the draft, then its thread is left.
            state.onQuickReplyBodyChange("Next")
            state.quickReplyAutosaveJob?.cancel()
            core.holdSchedule?.complete(Unit)
            awaitState { core.savedPayloads.size == 1 && state.messages.any { it.body.startsWith("Later") } }
            // Nothing to retry by hand while the rescue goes on.
            assertEquals(null, state.pendingQuickReplySend)
            state.quickReplyDraftId = ""
            awaitState { core.savedPayloads.size == 2 && state.messages.none { it.body.startsWith("Later") } }

            assertTrue(core.savedPayloads.none { it.contains("reply-draft@example.com") })
        }

    @Test
    fun schedulingLeavesADraftTheFullEditorTookOver() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("Later")

            // The next reply goes to the full editor, draft and all, before
            // the scheduling coroutine has run.
            state.sendQuickReply(4_000_000_000)
            ++state.quickReplyGeneration
            state.quickReplyDraftId = ""
            state.quickReplyDraftSaved = false
            state.composeDraftId = "reply-draft@example.com"
            awaitState { core.schedulePayloads.isNotEmpty() && !state.quickReplySendInFlight }

            assertTrue(!core.schedulePayloads.single().contains("reply-draft@example.com"))
            assertTrue(core.discardPayloads.isEmpty())
        }

    @Test
    fun aReplyWithNoIdentityToScheduleReturnsToTheBarWithoutARetry() =
        runBlocking {
            val core = SaveCore().apply { allocationFails = true }
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("Later")

            state.sendQuickReply(4_000_000_000)
            awaitState { !state.quickReplySendInFlight }

            assertEquals("Later", state.quickReplyBody)
            assertEquals("", state.quickReplyFailure)
        }

    @Test
    fun aReplyThatCannotBeScheduledUpdatesItsDraftAfterLeavingTheThread() =
        runBlocking {
            val core =
                SaveCore().apply {
                    scheduleFails = true
                    holdSchedule = CompletableDeferred()
                }
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("Later, edited")

            state.sendQuickReply(4_000_000_000)
            awaitState { core.schedulePayloads.isNotEmpty() }
            state.selectedCoreThread = state.selectedCoreThread?.copy(id = "other")
            state.quickReplyThreadId = "other"
            state.quickReplyDraftId = ""
            state.quickReplyDraftSaved = false
            ++state.quickReplyGeneration
            core.holdSchedule?.complete(Unit)
            awaitState { core.savedPayloads.isNotEmpty() && state.quickReplyConsumedDraftIds.isEmpty() }

            val payload = core.savedPayloads.single()
            assertTrue(payload.contains("Later, edited"))
            assertTrue(payload.contains("\"draft_id\":\"reply-draft@example.com\""))
        }

    @Test
    fun clearingDraftMarkerRemovesRowAndBackendKeys() =
        runBlocking {
            val state = state(SaveCore(), this)
            prepareQuickReply(state, rowId = "account#INBOX#thread", backendThreadId = "account#thread")
            state.locallyDraftedThreadIds = setOf("account#INBOX#thread", "account#thread")

            state.clearThreadDraftEverywhere("account#thread")

            assertTrue(state.locallyDraftedThreadIds.isEmpty())
        }

    @Test
    fun failedPostSendDiscardKeepsTheStaleDraftOutOfTheReplyBar() =
        runBlocking {
            val core =
                SaveCore().apply {
                    discardFails = true
                    threadReadResponse = threadReadWithConsumedDraft()
                }
            val state = state(core, this)
            state.sentDraftDiscardRetryDelaysMs = emptyList()
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.selectedCoreThread = state.selectedCoreThread?.copy(hasDraft = true)
            state.onQuickReplyBodyChange("Reply")

            state.sendQuickReply()
            core.sendFinished.await()
            core.discardFinished.await()
            withTimeout(1_000) {
                while (state.quickReplySendInFlight || core.threadReadCalls == 0 || state.messages.none { it.id == "draft-row" }) yield()
            }

            // Still on the server, so the thread keeps its draft marker; but the
            // reply already went out, so the copy stays held back from the
            // conversation and the reply bar rather than offered up again.
            assertTrue(state.messages.any { it.id == "draft-row" })
            assertEquals(true, state.selectedCoreThread?.hasDraft)
            assertTrue("reply-draft@example.com" in state.quickReplyConsumedDraftIds)
            assertTrue(state.visibleThreadMessages().none { it.id == "draft-row" })
        }

    @Test
    fun markingDraftUsesBackendKey() =
        runBlocking {
            val state = state(SaveCore(), this)
            prepareQuickReply(state, rowId = "account#INBOX#thread", backendThreadId = "account#thread")

            state.markThreadDraftEverywhere("account#INBOX#thread")

            assertEquals(setOf("account#thread"), state.locallyDraftedThreadIds)
        }

    @Test
    fun reopeningTheThreadWhileTheSentDraftIsBeingDiscardedKeepsTheReplyBarClear() =
        runBlocking {
            val core = SaveCore().apply { holdDiscard = CompletableDeferred() }
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("Reply")

            state.sendQuickReply()
            core.sendFinished.await()
            core.discardFinished.await()

            // The user backs out to another conversation and comes straight
            // back. Reopening resets the reply bar, and the read still returns
            // the consumed draft — the discard has not landed yet — as the
            // conversation tail.
            state.quickReplyThreadId = "other"
            state.quickReplyBody = ""
            state.quickReplyDraftId = ""
            state.quickReplyDraftSaved = false
            state.quickReplyThreadId = "thread"
            state.hydrateQuickReplyFromTailDraft("thread", state.messages + consumedDraft())

            assertEquals("", state.quickReplyBody)
            assertEquals("", state.quickReplyDraftId)

            core.holdDiscard!!.complete(Unit)
            withTimeout(1_000) {
                while (state.quickReplySendInFlight) yield()
            }
            // The hold outlives the send flag by design: it is released only
            // once the refreshes that follow the send have settled.
            awaitState { state.quickReplyConsumedDraftIds.isEmpty() }
        }

    @Test
    fun leavingTheThreadDuringTheSendStillDiscardsTheDraftItConsumed() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("Reply")

            state.sendQuickReply()
            // The user opens another conversation while the send is out, which
            // resets the bar and moves the editor generation on.
            state.quickReplyThreadId = "other"
            state.quickReplyDraftId = ""
            state.quickReplyDraftSaved = false
            ++state.quickReplyGeneration
            withTimeout(5_000) {
                core.sendFinished.await()
                core.discardFinished.await()
            }

            // Nothing points at that draft any more; leaving it is what puts it
            // in Drafts next to the reply it was sent as.
            assertTrue(core.discardPayloads.single().contains("reply-draft@example.com"))
        }

    @Test
    fun aConsumedDraftStaysHiddenOnlyUntilItsDiscardSettles() =
        runBlocking {
            val core = SaveCore().apply { holdDiscard = CompletableDeferred() }
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("Reply")

            state.sendQuickReply()
            withTimeout(5_000) {
                core.sendFinished.await()
                core.discardFinished.await()
            }

            // Reopening clears the bar's id, so only the send's own hold is left
            // to keep the draft it consumed out of the conversation.
            state.quickReplyThreadId = "other"
            state.quickReplyBody = ""
            state.quickReplyDraftId = ""
            state.quickReplyDraftSaved = false
            state.quickReplyThreadId = "thread"
            state.messages = state.messages + consumedDraft()

            assertTrue(state.visibleThreadMessages().none { it.id == "draft-row" })

            core.holdDiscard!!.complete(Unit)
            withTimeout(1_000) {
                while (state.quickReplySendInFlight) yield()
            }
            // Held until the post-send refreshes settle, so the conversation is
            // never painted with the draft beside the reply it was sent as.
            awaitState { state.quickReplyConsumedDraftIds.isEmpty() }
            assertTrue(state.messages.none { it.id == "draft-row" })
            state.messages = state.messages + consumedDraft()
            // A later server-returned row is evidence the discard did not remove
            // that copy; do not hide it indefinitely on a successful response.
            assertTrue(state.visibleThreadMessages().any { it.id == "draft-row" })
        }

    @Test
    fun sendingAForwardNamesTheOriginalAndMarksOnlyItsCopyInThatAccount() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            val original =
                MessageBody(
                    id = "a#INBOX#t#1",
                    from = "Ada",
                    fromAddr = "ada@example.com",
                    to = "a@example.com",
                    subject = "Plan",
                    body = "Original",
                    messageId = "<original@example.com>",
                )
            state.messages =
                listOf(
                    original,
                    original.copy(id = "b#INBOX#t#1"),
                    original.copy(id = "a#INBOX#t#2", messageId = "other@example.com"),
                    original.copy(id = "a#Archive#t#3", messageId = "<ORIGINAL@example.com>"),
                )
            state.openMessageCompose(original, forward = true)
            withTimeout(5_000) { while (state.screen != Screen.Compose) yield() }
            state.to = "you@example.com"
            state.sendMail()
            core.sendFinished.await()
            awaitState { !state.composeSendInFlight }

            assertTrue(core.sendPayloads.single().contains(""""forwards":"original@example.com","forwards_account":"a""""))
            assertEquals(listOf(true, false, false, true), state.messages.map { it.forwarded })
            assertEquals(null, state.composeForwards)
        }

    @Test
    fun aReopenedForwardDraftKeepsTheMessageItForwards() =
        runBlocking {
            val core = SaveCore().apply { releaseFirstSave.complete(Unit) }
            val state = state(core, this)
            val thread =
                ThreadSummary(id = "thread", accountId = "a", folder = "Drafts", subject = "Fwd: Plan", sender = "a@example.com")
            val draft =
                MessageBody(
                    id = "a#Drafts#t#1",
                    folderId = "Drafts",
                    from = "A",
                    fromAddr = "a@example.com",
                    to = "you@example.com",
                    subject = "Fwd: Plan",
                    body = "See below",
                    messageId = "draft@example.com",
                    draftForwards = DraftForwards("original@example.com", "b"),
                )
            state.openDraftCompose(draft, thread)
            withTimeout(5_000) { while (state.screen != Screen.Compose) yield() }
            state.body = "See below, edited"
            state.autoSaveComposeDraft()
            core.firstSaveFinished.await()

            assertTrue(core.savedPayloads.single().contains(""""forwards":"original@example.com","forwards_account":"b""""))

            // What is written next forwards nothing.
            state.clearComposeDraftState()
            assertEquals(null, state.composeForwards)
        }

    @Test
    fun aReopenedDraftIsStillSentFromItsAlias() =
        runBlocking {
            val state = state(SaveCore(), this)
            state.coreAccounts = state.coreAccounts.map { it.copy(aliases = listOf(AccountAlias(email = "alias@example.com"))) }
            val thread =
                ThreadSummary(id = "thread", accountId = "a", folder = "Drafts", subject = "Plan", sender = "alias@example.com")
            val draft =
                MessageBody(
                    id = "a#Drafts#t#1",
                    folderId = "Drafts",
                    from = "A",
                    fromAddr = "alias@example.com",
                    to = "you@example.com",
                    subject = "Plan",
                    body = "Half written",
                    messageId = "draft@example.com",
                )

            state.openDraftCompose(draft, thread)
            withTimeout(5_000) { while (state.screen != Screen.Compose) yield() }
            assertEquals("alias@example.com", state.selectedComposeIdentity()?.email)
        }

    @Test
    fun openingADraftWithoutAMessageIdDoesNotClaimItAsSaved() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            val thread =
                ThreadSummary(id = "thread", accountId = "a", folder = "Drafts", subject = "Subject", sender = "a@example.com")
            val draft =
                MessageBody(
                    id = "draft-row",
                    folderId = "Drafts",
                    from = "A",
                    fromAddr = "a@example.com",
                    to = "you@example.com",
                    subject = "Subject",
                    body = "Half written",
                    messageId = "",
                )

            state.openDraftCompose(draft, thread)
            withTimeout(5_000) { while (state.screen != Screen.Compose) yield() }

            // Nothing on the server answers to this id, so a discard would find
            // nothing and a save must create the draft rather than replace one.
            assertEquals(false, state.composeDraftSaved)
            assertTrue(state.composeDraftId.startsWith("local-draft-"))

            state.openDraftCompose(draft.copy(messageId = "real-draft@example.com"), thread)
            withTimeout(5_000) { while (state.composeDraftId != "real-draft@example.com") yield() }

            assertTrue(state.composeDraftSaved)
        }

    @Test
    fun aDraftWithoutAReadableBodyDoesNotOpenInTheComposer() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            val thread =
                ThreadSummary(id = "thread", accountId = "a", folder = "Drafts", subject = "Subject", sender = "a@example.com")
            val draft =
                MessageBody(
                    id = "draft-row",
                    folderId = "Drafts",
                    from = "A",
                    fromAddr = "a@example.com",
                    to = "you@example.com",
                    subject = "Re: Subject",
                    body = "",
                    messageId = "real-draft@example.com",
                )

            // Its body couldn't be fetched, or decrypted on this device: a blank
            // composer bound to its id would discard it on Back, unseen.
            for (unreadable in listOf(draft.copy(bodyMissing = true), draft.copy(crypto = MessageCrypto(encrypted = true, problem = "no_key")))) {
                val generation = state.composeSessionGeneration
                state.openDraftCompose(unreadable, thread)

                // Turned away before any compose session starts.
                assertEquals(generation, state.composeSessionGeneration)
                assertTrue(state.screen != Screen.Compose)
                assertEquals("", state.composeDraftId)
            }
        }

    @Test
    fun aSendNeverAdoptsTheDraftOfAThreadOpenedWhileItWasOut() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("Reply")

            // Nothing saved yet, so the send has no draft of its own to claim.
            state.sendQuickReply()
            // Another conversation opens while the send is out and hydrates its
            // own saved draft into the bar.
            state.quickReplyThreadId = "other-thread"
            state.quickReplyDraftId = "someone-elses-draft@example.com"
            state.quickReplyDraftSaved = true
            ++state.quickReplyGeneration
            withTimeout(5_000) { core.sendFinished.await() }
            withTimeout(5_000) {
                while (state.quickReplySendInFlight) yield()
            }

            // That draft belongs to a thread this send never touched.
            assertTrue(core.discardPayloads.isEmpty())
            assertEquals("someone-elses-draft@example.com", state.quickReplyDraftId)
        }

    @Test
    fun aDraftRehydratedDuringTheSendIsStillDiscarded() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("Reply")

            state.sendQuickReply()
            // Leaving and reopening the conversation during the send: the read
            // still returns the consumed draft as the tail.
            state.quickReplyThreadId = "other"
            state.quickReplyBody = ""
            state.quickReplyDraftId = ""
            state.quickReplyDraftSaved = false
            state.quickReplyThreadId = "thread"
            state.hydrateQuickReplyFromTailDraft("thread", state.messages + consumedDraft())

            // The hold runs from the click, so the sent text cannot come back
            // into the bar and be mistaken for a newer reply.
            assertEquals("", state.quickReplyDraftId)
            withTimeout(5_000) {
                core.sendFinished.await()
                core.discardFinished.await()
            }
            assertTrue(core.discardPayloads.single().contains("reply-draft@example.com"))
        }

    @Test
    fun aHandedOverDraftIsHeldAndSettledBeforeTheIdentityAllocation() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("Reply")
            // An autosave from before the click landed while the bar had already
            // moved on, so it handed its id to the send rather than the bar.
            state.quickReplySendDraftHandover = "thread" to "handed-over@example.com"

            state.sendQuickReply()
            // Reopening the conversation while the send is still allocating must
            // not pull the text being sent back into the bar.
            state.hydrateQuickReplyFromTailDraft(
                "thread",
                state.messages + consumedDraft().copy(messageId = "handed-over@example.com"),
            )
            assertEquals("", state.quickReplyDraftId)

            withTimeout(5_000) {
                core.sendFinished.await()
                core.discardFinished.await()
            }
            assertTrue(core.discardPayloads.single().contains("handed-over@example.com"))
            assertEquals(null, state.quickReplySendDraftHandover)
        }

    @Test
    fun theClickEmptiesTheBarAndPutsTheBubbleUpBeforeAnyRoundTrip() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("Reply")

            state.sendQuickReply()

            // Nothing has suspended yet, so this is what the user sees the
            // instant they tap: an empty box and their reply already in the
            // conversation, not a bar that sits full while the network works.
            assertEquals(0, core.allocationCalls)
            assertTrue(state.quickReplyIsBlank())
            assertEquals(SendStatus.Sending, state.messages.last().sendStatus)
            assertEquals("Reply\n\nFrom A", state.messages.last().body)
            // The draft stays claimed: a failure falls back on it, and edits
            // made after one have to write into that same copy.
            assertEquals("reply-draft@example.com", state.quickReplyDraftId)

            withTimeout(5_000) {
                core.sendFinished.await()
                core.discardFinished.await()
            }
            awaitState { state.quickReplyDraftId.isEmpty() }
        }

    @Test
    fun aFailedAllocationTakesTheOptimisticBubbleBackDown() =
        runBlocking {
            val core = SaveCore().apply { allocationFails = true }
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("Reply")

            state.sendQuickReply()
            assertEquals(SendStatus.Sending, state.messages.last().sendStatus)
            withTimeout(5_000) { while (state.quickReplySendInFlight) yield() }

            // Nothing was sent, so no bubble should be left claiming otherwise.
            assertTrue(state.messages.none { it.sendStatus == SendStatus.Sending })
        }

    @Test
    fun aFailedAllocationPutsTheReplyBackInTheBar() =
        runBlocking {
            val core = SaveCore().apply { allocationFails = true }
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("Reply")

            state.sendQuickReply()
            assertTrue(state.quickReplyIsBlank())
            withTimeout(5_000) { while (state.quickReplySendInFlight) yield() }

            // No send was dispatched, so Retry has nothing to resend. The reply
            // has to come back to the box or it is simply gone.
            assertEquals("Reply", state.quickReplyBody)
            assertTrue(state.quickReplyFailure.isNotBlank())
        }

    @Test
    fun aReplyStartedDuringTheSendIsSavedOnceTheSendSettles() =
        runBlocking {
            val core = SaveCore().apply { holdSend = CompletableDeferred() }
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("First")

            state.sendQuickReply()
            withTimeout(5_000) { core.sendFinished.await() }
            // The bar is empty from the click, so the next reply gets typed while
            // the first is still going out — and its debounce expires in there,
            // where saving is refused.
            state.onQuickReplyBodyChange("Second")
            delay(1_600)
            assertTrue(state.quickReplyAutosaveDeferred)

            core.holdSend!!.complete(Unit)
            withTimeout(5_000) { while (state.quickReplySendInFlight) yield() }

            // The bar kept the draft for this newer reply, so the send left it
            // alone — which is only correct if the newer text actually reaches it.
            awaitState { core.savedPayloads.any { it.contains("Second") } }
            assertTrue(core.discardPayloads.isEmpty())
        }

    @Test
    fun clearingANewerReplyMidSendKeepsTheSafetyDraft() =
        runBlocking {
            val core =
                SaveCore().apply {
                    sendFails = true
                    holdSend = CompletableDeferred()
                }
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("First")

            state.sendQuickReply()
            withTimeout(5_000) { core.sendFinished.await() }
            // Typed and then thought better of, while the first is still out.
            state.onQuickReplyBodyChange("Second")
            state.onQuickReplyBodyChange("")
            state.discardQuickReplyDraftIfEmpty()

            // That draft is what the failing send falls back on. Refusing it is
            // synchronous — the id stays claimed and nothing is launched.
            assertEquals("reply-draft@example.com", state.quickReplyDraftId)
            yield()
            assertTrue(core.discardPayloads.isEmpty())
            core.holdSend!!.complete(Unit)
            withTimeout(5_000) { while (state.quickReplySendInFlight) yield() }
            assertTrue(core.discardPayloads.isEmpty())
        }

    @Test
    fun aFailedSendMarksItsBubbleEvenAfterTheBarMovesOn() =
        runBlocking {
            val core =
                SaveCore().apply {
                    sendFails = true
                    holdSend = CompletableDeferred()
                }
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("First")

            state.sendQuickReply()
            val bubbleId = state.messages.last().id
            withTimeout(5_000) { core.sendFinished.await() }
            // The user starts their next reply while the first is still out.
            state.onQuickReplyBodyChange("Second")
            core.holdSend!!.complete(Unit)
            withTimeout(5_000) { while (state.quickReplySendInFlight) yield() }

            // "Sending…" is the one thing this bubble must not still claim.
            assertEquals(SendStatus.Failed, state.messages.single { it.id == bubbleId }.sendStatus)
            assertEquals(true, state.pendingQuickReplySend != null)
        }

    @Test
    fun deletingAVisibleDraftKeepsTheBadgeWhileTheBarHoldsItsOwn() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            val draftRow = consumedDraft()
            state.messages = state.messages + draftRow
            state.coreThreads = listOfNotNull(state.selectedCoreThread)
            state.markThreadDraftEverywhere("thread")
            // Saved from the bar, so it is on the server with no row of its own.
            state.quickReplyDraftId = "bar-draft@example.com"
            state.quickReplyDraftSaved = true

            state.deleteMessage(draftRow)
            awaitState { state.status == "Delete complete" }

            assertTrue(state.coreThreads.single().hasDraft)
        }

    @Test
    fun typingAndClearingDuringTheSendStillDiscardsTheConsumedDraft() =
        runBlocking {
            val core = SaveCore().apply { holdSend = CompletableDeferred() }
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("First")

            state.sendQuickReply()
            withTimeout(5_000) { core.sendFinished.await() }
            // Started and thought better of: the generation moves on, but an
            // empty box is not a newer reply holding this draft.
            state.onQuickReplyBodyChange("Second")
            state.onQuickReplyBodyChange("")
            core.holdSend!!.complete(Unit)
            withTimeout(5_000) { while (state.quickReplySendInFlight) yield() }

            // Checked the moment the send settles: the blank bar's own debounced
            // discard is still 1.2s away, so a payload here is the send's doing
            // and nothing else's.
            assertTrue(core.discardPayloads.single().contains("reply-draft@example.com"))
            // And the bar must stop claiming the copy that was just deleted.
            awaitState { state.quickReplyDraftId.isEmpty() }
            assertEquals(false, state.quickReplyDraftSaved)
        }

    @Test
    fun aRetryOwnsTheConversationsDraftTheWayTheFirstAttemptDid() =
        runBlocking {
            val core =
                SaveCore().apply {
                    sendFails = true
                    holdSend = CompletableDeferred()
                }
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("First")

            state.sendQuickReply()
            withTimeout(5_000) { core.sendFinished.await() }
            core.holdSend!!.complete(Unit)
            withTimeout(5_000) { while (state.quickReplySendInFlight) yield() }
            val pending = assertNotNull(state.pendingQuickReplySend)

            // The retry is out; its safety draft is no more disposable than the
            // first attempt's was.
            core.holdSend = CompletableDeferred()
            state.retryQuickReplySend(pending)
            assertEquals("thread", state.quickReplySendThreadId)
            state.quickReplyBody = ""
            state.discardQuickReplyDraftIfEmpty()
            assertEquals("reply-draft@example.com", state.quickReplyDraftId)

            core.holdSend!!.complete(Unit)
            withTimeout(5_000) { while (state.quickReplySendInFlight) yield() }
            assertTrue(core.discardPayloads.isEmpty())
        }

    @Test
    fun sendingWhileAnAutosaveIsMidWriteStillDiscardsTheDraftItWrote() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            // Let the autosave get all the way into the core and block there.
            state.onQuickReplyBodyChange("Reply")
            core.firstSaveStarted.await()

            // The click cancels the autosave job with its write already in
            // flight. The write still lands, so its id has to reach the send —
            // as the bar's draft or as a handover — or nothing discards it.
            state.sendQuickReply()
            core.releaseFirstSave.complete(Unit)

            withTimeout(5_000) {
                core.sendFinished.await()
                core.discardFinished.await()
            }
            assertTrue(core.discardPayloads.single().contains("draft-1@example.com"))
        }

    @Test
    fun deletingTheLastDraftTakesTheThreadsDraftMarkerWithIt() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            val draftRow = consumedDraft()
            state.messages = state.messages + draftRow
            state.coreThreads = listOfNotNull(state.selectedCoreThread)
            state.markThreadDraftEverywhere("thread")
            assertTrue(state.coreThreads.single().hasDraft)

            state.deleteMessage(draftRow)
            awaitState { state.status == "Delete complete" }

            // Returning to the list reloads nothing, so a marker left set here
            // keeps the badge on a row whose draft is gone.
            assertTrue(state.locallyDraftedThreadIds.isEmpty())
            assertEquals(false, state.coreThreads.single().hasDraft)
            assertEquals(false, state.selectedCoreThread?.hasDraft)
        }

    @Test
    fun emptyingTheReplyBarTakesTheThreadsDraftMarkerWithIt() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.coreThreads = listOfNotNull(state.selectedCoreThread)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.markThreadDraftEverywhere("thread")
            assertTrue(state.coreThreads.single().hasDraft)

            state.quickReplyBody = ""
            state.discardQuickReplyDraftIfEmpty()
            withTimeout(5_000) { core.discardFinished.await() }
            awaitState { state.locallyDraftedThreadIds.isEmpty() }

            // The list refresh that follows re-applies the local markers, so a
            // marker left behind here puts the badge straight back on the row.
            assertEquals(false, state.coreThreads.single().hasDraft)
            assertEquals(false, state.selectedCoreThread?.hasDraft)
        }

    @Test
    fun deletingOneOfTwoDraftsKeepsTheThreadsDraftMarker() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            val draftRow = consumedDraft()
            val otherDraft = draftRow.copy(id = "draft-row-2", messageId = "second-draft@example.com")
            state.messages = state.messages + draftRow + otherDraft
            state.coreThreads = listOfNotNull(state.selectedCoreThread)
            state.markThreadDraftEverywhere("thread")

            state.deleteMessage(draftRow)
            awaitState { state.status == "Delete complete" }

            assertTrue(state.coreThreads.single().hasDraft)
        }

    @Test
    fun aFailedAllocationDoesNotLeaveAHandoverForTheNextSend() =
        runBlocking {
            val core = SaveCore().apply { allocationFails = true }
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("Reply")
            state.quickReplySendDraftHandover = "thread" to "handed-over@example.com"

            state.sendQuickReply()
            withTimeout(5_000) {
                while (state.quickReplySendInFlight) yield()
            }

            // Left behind, a later send in this thread would consume it and
            // delete the safety copy of a reply that never went out.
            assertEquals(null, state.quickReplySendDraftHandover)
            assertTrue(state.quickReplyConsumedDraftIds.isEmpty())
            assertTrue(core.discardPayloads.isEmpty())
        }

    @Test
    fun aFailedSendLeavesItsDraftReachableAgain() =
        runBlocking {
            val core = SaveCore().apply { sendFails = true }
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("Reply")

            state.sendQuickReply()
            core.sendFinished.await()
            withTimeout(1_000) {
                while (state.quickReplySendInFlight) yield()
            }

            assertTrue(state.quickReplyConsumedDraftIds.isEmpty())
            assertTrue(core.discardPayloads.isEmpty())

            state.quickReplyThreadId = "other"
            state.quickReplyBody = ""
            state.quickReplyDraftId = ""
            state.quickReplyDraftSaved = false
            state.quickReplyThreadId = "thread"
            state.hydrateQuickReplyFromTailDraft("thread", state.messages + consumedDraft())

            assertEquals("Reply", state.quickReplyBody)
            assertEquals("reply-draft@example.com", state.quickReplyDraftId)
        }

    @Test
    fun existingIdAutosaveCannotResurrectAfterDiscard() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            state.openCompose()
            state.to = "you@example.com"
            state.subject = "Discard"
            state.body = "Discard body${state.body}"
            state.composeDraftId = "existing-a@example.com"
            state.composeDraftSaved = true
            state.composeDraftAccountId = "a"

            state.autoSaveComposeDraft()
            core.firstSaveStarted.await()
            state.discardComposeDraft()
            yield()
            assertEquals(0, core.discardPayloads.size)
            core.releaseFirstSave.complete(Unit)
            core.discardFinished.await()
            awaitState { state.composeDraftId.isEmpty() && !state.composeDraftSaved }

            assertEquals("", state.composeDraftId)
            assertEquals(false, state.composeDraftSaved)
            assertEquals(1, core.discardPayloads.size)
            assertTrue(core.discardPayloads.single().contains("existing-a@example.com"))
        }

    @Test
    fun savedDraftSwitchingAccountsAllocatesBIdAndDiscardsExactAId() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            state.openCompose()
            state.to = "you@example.com"
            state.subject = "Move"
            state.body = "Move body${state.body}"

            state.autoSaveComposeDraft()
            core.firstSaveStarted.await()
            core.releaseFirstSave.complete(Unit)
            core.firstSaveFinished.await()
            withTimeout(1_000) {
                while (state.composeDraftId.isBlank()) yield()
            }
            assertEquals("draft-1@example.com", state.composeDraftId)

            state.changeComposeIdentity("b", "b@example.com")
            assertTrue(state.composeDraftId.startsWith("local-draft-"))
            assertEquals(false, state.composeDraftSaved)
            assertEquals("", state.composeDraftAccountId)
            state.autoSaveComposeDraft()
            core.secondSaveFinished.await()
            core.discardFinished.await()
            awaitState { state.composeDraftId == "draft-2@example.com" && state.composeDraftAccountId == "b" }

            assertEquals("draft-2@example.com", state.composeDraftId)
            assertEquals("b", state.composeDraftAccountId)
            assertTrue(core.savedPayloads[1].contains("\"account_id\":\"b\""))
            assertTrue(core.savedPayloads[1].contains("\"draft_id\":\"draft-2@example.com\""))
            assertEquals(1, core.discardPayloads.size)
            assertTrue(core.discardPayloads.single().contains("\"account_id\":\"a\""))
            assertTrue(core.discardPayloads.single().contains("draft-1@example.com"))
        }

    @Test
    fun signaturePendingBlocksSave() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            state.openCompose()
            state.to = "you@example.com"
            state.subject = "Pending"
            state.body = "Body${state.body}"
            state.composeSignaturePending = true

            state.saveComposeDraft()
            yield()

            assertEquals(0, core.saveCalls)
            assertEquals("Waiting for signature before saving.", state.status)
        }

    @Test
    fun olderAccountAndProxyLoadsCannotApplyAfterNewerLoads() =
        runBlocking {
            val core = ReloadCore()
            val state = state(core, this)

            val oldAccounts = state.listAccounts()
            val oldProxy = state.loadAppProxy()
            core.oldAccountsStarted.await()
            core.oldProxyStarted.await()
            val newAccounts = state.listAccounts()
            val newProxy = state.loadAppProxy()
            core.newAccountsStarted.await()
            core.newProxyStarted.await()

            core.newAccounts.complete("""{"accounts":[{"id":"new","email":"new@example.com"}]}""")
            core.newProxy.complete("""{"proxy":{"mode":"http","host":"new.proxy","port":8080}}""")
            newAccounts?.join()
            newProxy?.join()
            core.oldAccounts.complete("""{"accounts":[{"id":"old","email":"old@example.com"}]}""")
            core.oldProxy.complete("""{"proxy":{"mode":"http","host":"old.proxy","port":8080}}""")
            oldAccounts?.join()
            oldProxy?.join()

            assertEquals("new", state.coreAccounts.single().id)
            assertEquals(ProxySpec("http", "new.proxy", 8080), state.appProxy)
        }

    /**
     * Wait for composer state the core call writes *after* it returns. The
     * `CompletableDeferred`s in [SaveCore] are completed inside the call, which
     * runs on [ioDispatcher], so awaiting one can resume this test before the
     * caller's `withContext` return is even queued on the `runBlocking` loop —
     * a single `yield()` is not a barrier across that.
     */
    private suspend fun awaitState(settled: () -> Boolean) {
        withTimeout(1_000) {
            while (!settled()) yield()
        }
    }

    /** What [core] keeps of unsent mail, by setting. */
    private fun kept(
        core: SaveCore,
        key: String = "mobile_unsent_mail",
    ): List<UnsentMail> = (core.prefs[key] as? kotlinx.serialization.json.JsonArray).orEmpty().map { UnsentMail.fromJson(it as kotlinx.serialization.json.JsonObject) }

    private fun unreachableCore() =
        SaveCore().apply {
            releaseFirstSave.complete(Unit)
            saveFailuresLeft = Int.MAX_VALUE
            saveFailure = "Connection refused (os error 111)"
        }

    @Test
    fun aReplyKeptOffTheServerGoesToWhomItAnsweredWhateverCameInSince() =
        runBlocking {
            val core = unreachableCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("For Sender only")
            state.autoSaveQuickReplyDraft()
            awaitState { state.status == state.trs("mobile.status.draftKeptOnDevice") }
            assertEquals("message", kept(core).single().target?.id)

            // The app was closed, and somebody else has written meanwhile.
            val reopened = state(core, this)
            prepareQuickReply(reopened)
            reopened.messages =
                reopened.messages +
                reopened.messages.single().copy(id = "newer", from = "Other", fromAddr = "other@example.com", messageId = "newer@example.com")
            reopened.restoreUnsentReply("thread")
            awaitState { reopened.quickReplyBody.isNotBlank() }
            assertTrue(reopened.quickReplyBody.startsWith("For Sender only"))
            assertEquals("message", reopened.quickReplyAnswered()?.id)

            // Erased, it doesn't come back.
            reopened.onQuickReplyBodyChange("")
            reopened.discardQuickReplyDraftIfEmpty()
            awaitState { kept(core).isEmpty() }
        }

    @Test
    fun aKeptReplyIsAddressedEvenWhenItsMessageIsNotLoaded() {
        val answered = MessageBody(id = "gone", from = "Ann", fromAddr = "ann@example.com", to = "a@example.com", subject = "Plans", body = "text", messageId = "gone@example.com")
        val target = UnsentReplyTarget.fromJson(UnsentReplyTarget.of(answered).toJson())
        val params = target.message(emptyList()).toReplyMailParams(accountId = "a", body = "Hi")
        assertEquals("ann@example.com", params.to)
        assertEquals("<gone@example.com>", params.inReplyTo)
        assertEquals("Re: Plans", params.subject)
    }

    @Test
    fun editsMadeOffTheServerReplaceTheSavedDraftTheyBelongTo() =
        runBlocking {
            val core = unreachableCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("Later edits")
            state.autoSaveQuickReplyDraft()
            awaitState { kept(core).isNotEmpty() }

            val reopened = state(core, this)
            prepareQuickReply(reopened)
            reopened.quickReplyDraftId = "reply-draft@example.com"
            reopened.quickReplyDraftSaved = true
            reopened.quickReplyBody = "As saved"
            reopened.quickReplyLoadedText = "As saved"
            reopened.restoreUnsentReply("thread")
            awaitState { reopened.quickReplyBody.startsWith("Later edits") }
            assertEquals("reply-draft@example.com", reopened.quickReplyDraftId)
        }

    @Test
    fun aReplyThatFailedWaitsForTheOneBeingWritten() =
        runBlocking {
            val core = unreachableCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.keepUnsent(UnsentMail(key = "sent:1", threadId = "thread", body = "Failed"))
            state.keepUnsent(UnsentMail(key = unsentReplyKey("thread"), threadId = "thread", body = "Newer"))
            state.restoreUnsentReply("thread")
            awaitState { state.quickReplyBody.isNotBlank() }
            assertEquals("Newer", state.quickReplyBody)
            assertTrue(kept(core).any { it.body == "Failed" })
        }

    @Test
    fun aServersProfileKeepsUnsentMailOnThisDevice() =
        runBlocking {
            val server = unreachableCore()
            val device = SaveCore()
            val host =
                object : MobileHost by DefaultMobileHost() {
                    override val deviceCore: MeronCore = device
                    override val profileId = "server-1"
                }
            val state = state(server, this, host)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("Reply")
            state.autoSaveQuickReplyDraft()
            awaitState { kept(device, "mobile_unsent_mail:server-1").isNotEmpty() }
            assertTrue(server.prefs.isEmpty())
        }

    @Test
    fun aFailedReplyKeepsThePrimaryPickedOverTheDefaultAlias() =
        runBlocking {
            fun MeronMobileState.withDefaultAlias() {
                coreAccounts =
                    coreAccounts.map {
                        it.copy(
                            aliases = listOf(AccountAlias(email = "alias@example.com")),
                            composeDefaults = ComposeDefaults(from = "alias@example.com"),
                        )
                    }
                prepareQuickReply(this)
                // Names no address of ours.
                messages = messages.map { it.copy(to = "list@elsewhere.test") }
            }
            val core = SaveCore().apply { sendFails = true }
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            state.withDefaultAlias()
            state.quickReplyFrom = "a@example.com"
            state.onQuickReplyBodyChange("Reply")
            state.sendQuickReply()
            awaitState { !state.quickReplySendInFlight && kept(core).isNotEmpty() }

            val reopened = state(core, this)
            reopened.withDefaultAlias()
            reopened.restoreUnsentReply("thread")
            awaitState { reopened.quickReplyBody == "Reply" }
            assertEquals("", reopened.resolveQuickReplyFrom(reopened.messages.single(), reopened.coreAccounts.first()))
        }

    @Test
    fun aMailIsOnlySaidToBeKeptWhenItIs() =
        runBlocking {
            val core = unreachableCore().apply { prefsFail = true }
            val state = state(core, this)
            state.openCompose()
            state.to = "you@example.com"
            state.body = "Text"
            state.saveComposeDraft()
            awaitState { core.saveCalls == 1 && !state.status.startsWith(state.trs("composer.status.savingDraft")) }
            assertTrue(state.status != state.trs("mobile.status.draftKeptOnDevice"))
            // Written once there is room again, unchanged as it is.
            core.prefsFail = false
            state.saveComposeDraft()
            awaitState { state.status == state.trs("mobile.status.draftKeptOnDevice") }
            assertEquals("Text", kept(core).single().body)
        }

    @Test
    fun aMailIsKeptWhileItIsSentAndGoesOnceItIs() =
        runBlocking {
            val core = SaveCore().apply { holdSend = CompletableDeferred() }
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            state.openCompose()
            state.to = "you@example.com"
            state.subject = "Plans"
            state.body = "Secret"
            state.composeCryptoLocked = true
            state.composeReplyEncrypted = true
            state.sendMail()
            withTimeout(5_000) { core.sendFinished.await() }
            val mail = kept(core).single()
            assertEquals("Secret", mail.body)
            assertTrue(mail.cryptoLocked && mail.replyEncrypted)
            core.holdSend!!.complete(Unit)
            awaitState { kept(core).isEmpty() }
        }

    @Test
    fun recoveredMailIsNotSavedToAnotherAccountUnasked() =
        runBlocking {
            val core = SaveCore()
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            state.keepUnsent(UnsentMail(key = "compose:1", accountId = "removed", to = "you@example.com", body = "Text"))
            state.openCompose()
            awaitState { state.body == "Text" }
            assertEquals(state.trs("mobile.status.unsentAccountGone"), state.status)
            delay(1_600)
            // Nor when it is closed; once another sender is chosen, it is.
            state.closeCompose()
            delay(100)
            assertEquals(0, core.saveCalls)
            assertEquals("removed", kept(core).single().accountId)
            state.openCompose()
            awaitState { state.body == "Text" }
            state.changeComposeIdentity("a", "a@example.com")
            state.autoSaveComposeDraft()
            awaitState { core.saveCalls == 1 }
        }

    @Test
    fun aScheduledReplyIsNotKeptAnyLonger() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("Later")
            state.quickReplyAttachments = emptyList()
            state.keepUnsentOnStop()
            awaitState { kept(core).isNotEmpty() }
            state.sendQuickReply(sendAt = 4_000_000_000)
            awaitState { core.schedulePayloads.isNotEmpty() && !state.quickReplySendInFlight && kept(core).isEmpty() }
        }

    @Test
    fun aReplyIsKeptBeforeTheServerIsAsked() =
        runBlocking {
            val core = SaveCore().apply { allocationFails = true }
            val state = state(core, this)
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("First")
            state.sendQuickReply()
            // Another begun before the server answers.
            state.onQuickReplyBodyChange("Second")
            awaitState { !state.quickReplySendInFlight }
            assertTrue(kept(core).any { it.body.startsWith("First") })
        }

    @Test
    fun anotherReplyTakenToTheEditorLeavesTheMailKeptBefore() =
        runBlocking {
            val core = unreachableCore()
            val state = state(core, this)
            state.openCompose()
            state.to = "you@example.com"
            state.body = "First"
            state.closeCompose()
            awaitState { kept(core).size == 1 && core.saveCalls == 1 }
            prepareQuickReply(state)
            state.onQuickReplyBodyChange("Second")
            state.openQuickReplyInFullEditor()
            awaitState { state.screen == Screen.Compose }
            state.saveComposeDraft()
            awaitState { kept(core).size == 2 }
        }

    @Test
    fun aFailedReplyDoesNotReplaceTheOneSavedInItsDraftSince() =
        runBlocking {
            val core = SaveCore()
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            prepareQuickReply(state)
            state.keepUnsent(UnsentMail(key = "sent:1", threadId = "thread", body = "Failed", draftId = "reply-draft@example.com"))
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("Newer")
            state.autoSaveQuickReplyDraft()
            awaitState { core.saveCalls == 1 && kept(core).singleOrNull()?.draftId == "" }
        }

    @Test
    fun aMailTakenBackDoesNotReturn() =
        runBlocking {
            val core = unreachableCore()
            val state = state(core, this)
            state.openCompose()
            state.to = "you@example.com"
            state.body = "Never mind"
            state.autoSaveComposeDraft()
            awaitState { kept(core).size == 1 && core.saveCalls == 1 }
            state.to = ""
            state.body = ""
            state.keepUnsentOnStop()
            awaitState { kept(core).isEmpty() }
        }

    @Test
    fun aMailPutBackWithoutItsFilesIsNotSavedUntilEdited() =
        runBlocking {
            val core = SaveCore()
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            state.keepUnsent(UnsentMail(key = "compose:1", to = "you@example.com", body = "See attached", filesLeftOut = true))
            state.openCompose()
            awaitState { state.body == "See attached" }
            state.autoSaveComposeDraft()
            state.keepUnsentOnStop()
            assertEquals(0, core.saveCalls)
            assertEquals(true, kept(core).single().filesLeftOut)
            state.body = "See attached."
            state.autoSaveComposeDraft()
            awaitState { core.saveCalls == 1 }
        }

    @Test
    fun aReplyTurnedBackToWhatItWasOpenedWithIsKeptWhenTheServerHasAnother() =
        runBlocking {
            val core = SaveCore()
            core.releaseFirstSave.complete(Unit)
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyBody = "First"
            state.quickReplyLoadedText = "First"
            state.quickReplyDraftId = "reply-draft@example.com"
            state.quickReplyDraftSaved = true
            state.onQuickReplyBodyChange("Second")
            state.autoSaveQuickReplyDraft()
            awaitState { core.saveCalls == 1 && kept(core).isEmpty() && state.quickReplySavedMail != null }
            state.quickReplyBody = "First"
            state.keepUnsentOnStop()
            awaitState { kept(core).singleOrNull()?.body?.startsWith("First") == true }
        }

    @Test
    fun switchingToTheReplyBarBringsBackWhatWasKept() =
        runBlocking {
            val core = unreachableCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.conversationFooter = ConversationFooter.entries.first { it != ConversationFooter.Reply }
            state.keepUnsent(UnsentMail(key = "reply:thread", threadId = "thread", body = "Kept"))
            state.setConversationFooter(ConversationFooter.Reply)
            awaitState { state.quickReplyBody == "Kept" }
        }

    @Test
    fun aReplyOfOnlyFilesIsKeptWhenTheAppStops() =
        runBlocking {
            val core = SaveCore()
            val state = state(core, this)
            prepareQuickReply(state)
            state.quickReplyAttachments =
                listOf(
                    jp.nonbili.meron.shared
                        .DraftAttachment("1", "a.txt", "text/plain", 5, "aGVsbG8="),
                )
            state.keepUnsentOnStop()
            awaitState { kept(core).singleOrNull()?.attachments?.size == 1 }
        }

    private fun state(
        core: MeronCore,
        scope: CoroutineScope,
        host: MobileHost = DefaultMobileHost(),
    ): MeronMobileState =
        MeronMobileState(
            scope = scope,
            core = core,
            coreLoaded = true,
            prefs = TestPreferences(),
            kanbanPrefs = TestPreferences(),
            services = TestPlatformServices(),
            locale = TestLocaleController(),
            mobileHost = host,
            settingsMirror = SettingsMirror(core, TestPreferences()) { true },
        ).apply {
            coreAccounts =
                listOf(
                    AccountSummary(
                        id = "a",
                        email = "a@example.com",
                        signature = SignatureSpec("custom", "<p>From A</p>"),
                    ),
                    AccountSummary(
                        id = "b",
                        email = "b@example.com",
                        signature = SignatureSpec("custom", "<p>From B</p>"),
                    ),
                )
            selectedCoreAccountId = "a"
            appSignatureLoaded = true
        }

    /** The server copy of the quick reply just sent, still sitting in Drafts. */
    private fun consumedDraft(): MessageBody =
        MessageBody(
            id = "draft-row",
            folderId = "Drafts",
            from = "A",
            fromAddr = "a@example.com",
            to = "sender@example.com",
            subject = "Re: Subject",
            body = "Reply",
            messageId = "reply-draft@example.com",
        )

    private fun threadReadWithConsumedDraft(messageId: String = "reply-draft@example.com"): String = """{"messages":[{"id":"message","folder_id":"INBOX","from_addr":"sender@example.com","to":"a@example.com","subject":"Subject","body":"Original","message_id":"original@example.com"},{"id":"draft-row","folder_id":"Drafts","from_addr":"a@example.com","to":"sender@example.com","subject":"Re: Subject","body":"Reply","message_id":"$messageId"}]}"""

    private fun prepareQuickReply(
        state: MeronMobileState,
        rowId: String = "thread",
        backendThreadId: String = "",
    ) {
        state.selectedCoreThread =
            ThreadSummary(
                id = rowId,
                accountId = "a",
                folder = "INBOX",
                subject = "Subject",
                sender = "sender@example.com",
                threadId = backendThreadId,
            )
        state.quickReplyThreadId = backendThreadId.ifBlank { rowId }
        state.messages =
            listOf(
                MessageBody(
                    id = "message",
                    folderId = "INBOX",
                    from = "Sender",
                    fromAddr = "sender@example.com",
                    to = "a@example.com",
                    subject = "Subject",
                    body = "Original",
                    messageId = "original@example.com",
                ),
            )
    }

    private class SaveCore : MeronCore {
        val firstSaveStarted = CompletableDeferred<Unit>()
        val firstSaveFinished = CompletableDeferred<Unit>()
        val releaseFirstSave = CompletableDeferred<Unit>()
        val secondSaveFinished = CompletableDeferred<Unit>()
        val sendFinished = CompletableDeferred<Unit>()
        val discardFinished = CompletableDeferred<Unit>()
        val savedPayloads = Recorded<String>()
        val sendPayloads = Recorded<String>()
        val discardPayloads = Recorded<String>()
        var saveFailuresLeft = 0
        var saveFailure = "save failed"
        val prefs = mutableMapOf<String, kotlinx.serialization.json.JsonElement>()
        var prefsFail = false
        var saveCalls = 0
        var sendCalls = 0
        var discardFails = false

        // Fails this many discards before the rest succeed.
        var discardFailuresLeft = 0
        var allocationFails = false
        var sendFails = false
        val schedulePayloads = Recorded<String>()
        var scheduleFails = false
        var holdSchedule: CompletableDeferred<Unit>? = null
        var holdDiscard: CompletableDeferred<Unit>? = null

        // Set by tests that need the send itself to stay in flight while they act.
        var holdSend: CompletableDeferred<Unit>? = null
        var allocationCalls = 0
        var threadReadCalls = 0
        var threadReadResponse = "{}"

        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String =
            when (command) {
                "pgp.account.state" -> {
                    """{"id":1,"result":{"enabled":true,"key":null,"previous":[]}}"""
                }

                MobileCommand.AllocateIdentity -> {
                    allocationCalls++
                    if (allocationFails) throw RuntimeException("allocation failed")
                    """{"message_id":"draft-$allocationCalls@example.com"}"""
                }

                MobileCommand.SaveDraft -> {
                    savedPayloads += payloadJson
                    saveCalls++
                    if (saveCalls == 1) {
                        firstSaveStarted.complete(Unit)
                        releaseFirstSave.await()
                        firstSaveFinished.complete(Unit)
                    } else {
                        secondSaveFinished.complete(Unit)
                    }
                    if (saveFailuresLeft-- > 0) throw RuntimeException(saveFailure)
                    "{}"
                }

                MobileCommand.DiscardDraft -> {
                    discardPayloads += payloadJson
                    discardFinished.complete(Unit)
                    // Set by tests that need the post-send discard to stay in
                    // flight while they act; nothing to wait on otherwise.
                    holdDiscard?.await()
                    if (discardFails || discardFailuresLeft-- > 0) throw RuntimeException("discard failed")
                    "{}"
                }

                MobileCommand.Send -> {
                    sendPayloads += payloadJson
                    sendCalls++
                    sendFinished.complete(Unit)
                    holdSend?.await()
                    if (sendFails) throw RuntimeException("send failed")
                    "{}"
                }

                MobileCommand.ScheduledCreate -> {
                    schedulePayloads += payloadJson
                    holdSchedule?.await()
                    if (scheduleFails) throw RuntimeException("schedule failed")
                    "{}"
                }

                MobileCommand.ThreadRead -> {
                    threadReadCalls++
                    threadReadResponse
                }

                "app.prefsSet" -> {
                    if (prefsFail) throw RuntimeException("disk full")
                    val params =
                        kotlinx.serialization.json.Json
                            .parseToJsonElement(payloadJson) as kotlinx.serialization.json.JsonObject
                    val key = (params.getValue("key") as kotlinx.serialization.json.JsonPrimitive).content
                    if (key.startsWith("mobile_unsent_mail")) prefs[key] = params.getValue("value")
                    "{}"
                }

                "app.prefsGet" -> {
                    """{"prefs":${kotlinx.serialization.json.JsonObject(prefs)}}"""
                }

                else -> {
                    "{}"
                }
            }

        override fun events(): CoreEventStream =
            object : CoreEventStream {
                override fun subscribe(listener: (CoreEvent) -> Unit): CloseableHandle = CloseableHandle {}
            }

        override suspend fun protocolVersion(): Int = 0
    }

    private class ReloadCore : MeronCore {
        val oldAccountsStarted = CompletableDeferred<Unit>()
        val newAccountsStarted = CompletableDeferred<Unit>()
        val oldProxyStarted = CompletableDeferred<Unit>()
        val newProxyStarted = CompletableDeferred<Unit>()
        val oldAccounts = CompletableDeferred<String>()
        val newAccounts = CompletableDeferred<String>()
        val oldProxy = CompletableDeferred<String>()
        val newProxy = CompletableDeferred<String>()
        private var accountCalls = 0
        private var proxyCalls = 0

        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String =
            when (command) {
                MobileCommand.AccountList -> {
                    accountCalls++
                    if (accountCalls == 1) {
                        oldAccountsStarted.complete(Unit)
                        oldAccounts.await()
                    } else {
                        newAccountsStarted.complete(Unit)
                        newAccounts.await()
                    }
                }

                MobileCommand.AppProxyGet -> {
                    proxyCalls++
                    if (proxyCalls == 1) {
                        oldProxyStarted.complete(Unit)
                        oldProxy.await()
                    } else {
                        newProxyStarted.complete(Unit)
                        newProxy.await()
                    }
                }

                else -> {
                    "{}"
                }
            }

        override fun events(): CoreEventStream =
            object : CoreEventStream {
                override fun subscribe(listener: (CoreEvent) -> Unit): CloseableHandle = CloseableHandle {}
            }

        override suspend fun protocolVersion(): Int = 0
    }

    private class TestPreferences : AppPreferences {
        private val strings = mutableMapOf<String, String>()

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
        ): Boolean = default

        override fun putBoolean(
            key: String,
            value: Boolean,
        ) {}

        override fun getInt(
            key: String,
            default: Int,
        ): Int = default

        override fun putInt(
            key: String,
            value: Int,
        ) {}

        override fun getStringSet(
            key: String,
            default: Set<String>,
        ): Set<String> = default

        override fun putStringSet(
            key: String,
            value: Set<String>,
        ) {}

        override fun remove(key: String) {
            strings.remove(key)
        }
    }

    private class TestPlatformServices : PlatformServices {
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

    private class TestLocaleController : LocaleController {
        override fun systemLanguageTag(): String = ""

        override fun applySystem(tag: String) {}

        override fun deviceLanguageTag(): String = "en-US"

        override fun displayName(tag: String): String = tag
    }
}
