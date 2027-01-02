import { t } from '../lib/i18n'
import type { Attachment, ComposerAttachment, Message } from '../types'
import { invoke } from '../lib/bridge'
import { ui$, showToast } from './ui'
import { holdQuit } from './quitHold'
import { threadData$ } from './threadData'
import { thread$ } from './thread'
import { accounts$, isLocalAccountId } from './accounts'
import { bubblesWithServerCopy, mail$, getActiveThread, loadThread, normalizeMessageId } from './mail'
import { isDraftFolder } from './mailFolders'
import { discardSavedDraftCopy } from './mailMoves'
import {
  LOCAL_SEND_PREFIX,
  type PendingSend,
  setPendingSend,
  setPendingSendStatus,
  notePendingSendKnown,
  pendingSendKnown,
  pendingSendBubbles,
  getPendingSend,
  discardPendingSend,
  pendingSendIds,
  unsentRescues,
  setUnsentRescue,
  getUnsentRescue,
  discardUnsentRescue,
  outgoingAttachment,
} from './pendingSends'
import { attachmentSrc, releaseComposerFiles } from '../lib/composerMedia'
import { offerCertificateTrust } from './certificateTrust'
import { settings$ } from './settings'
import { deliveryOf, warnUndelivered } from './undelivered'
import { settleReactions } from './reactions'
import {
  bodyHasReplyQuote,
  draftIdOfFailedSave,
  escapeHtml,
  replyQuote,
  saveComposedDraft,
  textToHtml,
  withDraftReplyQuote,
} from './compose'
import { inlineRichStyles, prepareInlineImages } from '../components/composer/composerHelpers'
import {
  addressQuickReply,
  buildReplyRecipients,
  buildReplyThreading,
  chosenReplyTarget,
  conversationReplyTarget,
  pickReplyTarget,
  quickReplyEncrypts,
  quickReplySigns,
  resolveQuickReplyFrom,
  replySubject,
} from './composeReply'
import { mayQuoteInto, ownSentCrypto } from '../lib/crypto'
import { fitImageSize, imageSize } from '../lib/imageSize'
import { allocateMessageIdentity, compose$, newDraftMessageId } from './composeState'
import {
  cancelQuickReplyDraftSave,
  clearQuickReplyDraftOwnership,
  discardSentDraft,
  draftOpenInComposeTab,
  isQuickReplyBlank,
  pendingQuickReplySendClaims,
  publishSendingDraftIds,
  quickReplyBoxGeneration,
  quickReplyDraftSaveInFlight,
  quickReplyScope,
  waitForQuickReplyRead,
  quickReplyOutgoingText,
  nextQuickReplyOwnershipTick,
  type QuickReplySendClaim,
  quickReplySendHydrationGuards,
  releaseUnsentQuickReplyClaim,
  startFreshQuickReply,
  unconfirmedDraftIds,
  unconfirmedQuickReplyDraftId,
  restoreUnsentBubbles,
} from './quickReply'

// Sending from the quick-reply composer: optimistic bubbles, dispatch, retry,
// and draft cleanup.

const newInlineImageId = () => `meron-image-${Date.now()}-${Math.random().toString(36).substring(2, 9)}@meron`

function prepareConversationAttachments(attachments: ComposerAttachment[]) {
  let hasInlineImages = false
  const prepared = attachments.map((attachment) => {
    if (!attachment.mime.toLowerCase().startsWith('image/')) return attachment
    hasInlineImages = true
    return {
      ...attachment,
      inlineId: attachment.inlineId || newInlineImageId(),
    }
  })
  return { attachments: prepared, hasInlineImages }
}

// Quick reply has no resize handle, so each image is sized here: recipients like
// Gmail otherwise show a phone screenshot at its full pixel size.
const QUICK_REPLY_IMAGE_BOX = { width: 600, height: 480 }

function inlineImageTag(image: ComposerAttachment): string {
  const src = `cid:${escapeHtml(image.inlineId ?? '')}`
  const alt = escapeHtml(image.filename)
  const natural =
    image.width && image.height
      ? { width: image.width, height: image.height }
      : image.data
        ? imageSize(image.data)
        : null
  if (!natural) return `<img src="${src}" alt="${alt}" style="max-width:100%;height:auto">`
  const { width, height } = fitImageSize(natural, QUICK_REPLY_IMAGE_BOX)
  return `<img src="${src}" alt="${alt}" width="${width}" height="${height}" style="max-width:100%;height:auto">`
}

export function conversationHtmlBody(text: string, attachments: ComposerAttachment[]): string {
  const images = attachments.filter((a) => a.inlineId && a.mime.toLowerCase().startsWith('image/'))
  if (images.length === 0) return ''
  const body = textToHtml(text)
  // One paragraph for all images, so readers lay them side by side when they fit.
  return `${body}<p>${images.map(inlineImageTag).join(' ')}</p>`
}

/** Sends the quick reply, or with `sendAt` (epoch seconds) puts it in the
 * outbox to go out then. A scheduled reply shows no bubble: it is listed under
 * Scheduled, not in the conversation, until it is sent. */
export function sendReply(sendAt?: number): Promise<void> {
  // From the click on: until the core has the reply, this window is all that
  // does, and quitting would lose it.
  return holdUntilSettled(prepareAndSend(sendAt))
}

/** Keeps the app from quitting while `work` puts a reply out. Work that answers
 * false failed without leaving a bubble to retry. */
async function holdUntilSettled(work: Promise<void | false>) {
  const release = holdQuit(settleQuickReplySends)
  const failedSends = () => pendingSendBubbles().flatMap((m) => (m.send_status === 'failed' ? [m.id] : []))
  const failedBefore = new Set(failedSends())
  let failed = true
  try {
    const answer = await work
    failed = answer === false || failedSends().some((id) => !failedBefore.has(id))
  } finally {
    // One that failed is still here to retry: the app stays open to say so.
    release(failed)
  }
}

/** Saves a reply that never went out as a draft. Until it lands, this window is
 * all that has it, so the app may not quit meanwhile. */
async function retryRescue(tempId: string) {
  const release = holdQuit(settleQuickReplySends)
  try {
    await getUnsentRescue(tempId)?.retry()
  } finally {
    release(!!getUnsentRescue(tempId))
  }
}

async function prepareAndSend(sendAt?: number): Promise<void | false> {
  const scope = quickReplyScope
  const pending = waitForQuickReplyRead()
  if (pending) await pending
  if (scope !== quickReplyScope) return
  const composerText = quickReplyOutgoingText()
  const attachments = compose$.composerAttachments.get()
  const activeT = getActiveThread()
  const selectedAcc = ui$.selectedAccount.get()

  // A box holding only the seeded signature is not a reply worth sending.
  if (isQuickReplyBlank() || !activeT) return

  const replyAccountId = activeT.account_id || selectedAcc
  const accounts = accounts$.get()
  const activeAcc = accounts.find((acc) => acc.id === replyAccountId) || accounts[0] || null
  if (!replyAccountId || replyAccountId === 'unified') return
  if (activeAcc?.provider === 'rss' || activeAcc?.auth_type === 'rss' || isLocalAccountId(replyAccountId)) return

  // Claim the box now, synchronously: the thread load and identity allocation
  // below are awaits the user can keep typing through, and an autosave that
  // starts in that window is writing text this send never took. Stamping the
  // claim at the click keeps such a save out of the handover below — and takes
  // the draft id as it stood at the click for the same reason. Only a draft that
  // reached the server: a save still on the wire has nothing to discard yet, so
  // it hands its id over when it lands (see performQuickReplyDraftSave).
  const claimTick = nextQuickReplyOwnershipTick()
  const boxGeneration = quickReplyBoxGeneration
  const matchingLoadedDraft = mail$.messages
    .peek()
    .filter(
      (message) =>
        message.thread_id === activeT.thread_id &&
        isDraftFolder(message.folder_id, message.account_id) &&
        !!message.message_id &&
        (message.body ?? '') === composerText,
    )
    .sort((left, right) => right.date - left.date)[0]
  const claim: QuickReplySendClaim = {
    threadId: activeT.thread_id,
    tick: claimTick,
    // Hydration normally owns the draft explicitly. Fall back to the loaded row
    // only when it is unambiguously this reply: ownership can be lost across a
    // component remount, but leaving the matching copy behind renders the sent
    // message twice and keeps the thread's Draft badge set.
    draftId: compose$.quickReplyDraftSaved.peek()
      ? compose$.quickReplyDraftId.peek()
      : (matchingLoadedDraft?.message_id ?? ''),
    // A copy a failed autosave may have left: cleaned up once the reply is out,
    // but never taken for the safety net above.
    unconfirmedDraftId: '',
    generation: boxGeneration,
  }
  const unconfirmedBoxDraftId = unconfirmedQuickReplyDraftId()
  if (unconfirmedBoxDraftId && normalizeMessageId(unconfirmedBoxDraftId) !== normalizeMessageId(claim.draftId)) {
    claim.unconfirmedDraftId = unconfirmedBoxDraftId
  }
  pendingQuickReplySendClaims.push(claim)
  // The draft leaves the box with the send, right now rather than at the guard:
  // anything the user does during the awaits below — typing on, escalating to
  // the full editor — must start from a draft of its own, not from the copy this
  // send is about to discard. Releasing the claim hands it back.
  if (claim.draftId) {
    clearQuickReplyDraftOwnership()
    // The box stops hiding the draft the moment it lets go of it, so the claim
    // has to take that over now rather than when the guard appears — otherwise a
    // slow allocation shows the draft beside the reply being sent.
    publishSendingDraftIds()
  }
  // The debounced save of the text being sent is redundant now, and if it fired
  // during the awaits below it would land a draft with nothing left pointing at
  // it — the original stranded-draft symptom. Typing on re-arms it.
  cancelQuickReplyDraftSave()

  const text = composerText
  // Whether this reply is encrypted, decided now: the awaits below let the user
  // open another thread, whose choice must not decide for this reply (its send,
  // or the draft a failed send is rescued into). The thread load can only raise
  // it, below.
  let encrypt = quickReplyEncrypts()
  const sign = quickReplySigns()
  // The user's choice for this reply, if any (the box forgets it once cleared).
  const encryptChosen = compose$.quickReplyEncrypt.peek()?.threadId === activeT.thread_id
  const prepared = prepareConversationAttachments(attachments)
  const sendAttachments = prepared.attachments
  const html = prepared.hasInlineImages ? conversationHtmlBody(text, sendAttachments) : ''
  const subject = replySubject(activeT.subject, pickReplyTarget(activeT))
  const tempId = `${LOCAL_SEND_PREFIX}${Date.now()}`
  // Recipients and threading follow the reply target, which the thread load
  // below can change; the From indicator's pick, else the alias the original
  // was delivered to. Ignore this send's own bubble after it is inserted: in a
  // sent-only thread, conversationReplyTarget otherwise falls back to that newest local
  // message while it is still waiting for its Message-ID.
  // Who the box had added from its recipient line, read now: it is cleared below.
  const added = compose$.quickReplyAdded.peek()
  // Likewise the message chosen to answer; one chosen later is the next reply's.
  const chosen = chosenReplyTarget(activeT.thread_id)
  const addressReply = () => {
    const target = chosen ?? conversationReplyTarget(activeT, tempId)
    const { to, cc, bcc, replyTo } = addressQuickReply(target, added)
    const { in_reply_to, references } = buildReplyThreading(target)
    return { target, to, cc, bcc, replyTo, in_reply_to, references, from: resolveQuickReplyFrom(target, activeAcc) }
  }
  let addressed = addressReply()

  // Render the sent bubble optimistically — right at the click, before the
  // thread load, the identity allocation and the SMTP round-trip below — so
  // sending feels instant. The first two can take seconds (the load fetches
  // Message-IDs over IMAP), and a reply that vanishes from the box only to
  // reappear later reads as lost. The bubble starts without a Message-ID and
  // with the recipients as they stand now; both are patched in once known. Its
  // status starts as "sending" and flips to "sent" or "failed" once the backend
  // responds.
  const sent: Message = {
    id: tempId,
    account_id: replyAccountId,
    folder_id: activeT.folder_id,
    thread_id: activeT.thread_id,
    message_id: '',
    references: addressed.references,
    from_name: 'You',
    from_addr: addressed.from || activeAcc?.email || '',
    to: addressed.to,
    cc: addressed.cc,
    bcc: addressed.bcc,
    subject,
    preview: text || (sendAttachments.length > 0 ? `[Attachment: ${sendAttachments[0].filename}]` : ''),
    body: text,
    date: Math.floor(Date.now() / 1000),
    unread: false,
    starred: false,
    has_attachments: sendAttachments.length > 0,
    send_status: 'sending',
    // An encrypted send shows its lock at once, as its Sent copy will.
    crypto: encrypt ? ownSentCrypto() : undefined,
    // Inline the just-sent attachment bytes as a data: URL so the chat bubble
    // can display the image immediately — without waiting for IMAP sync to
    // pull the message back from Sent and assign it a media key. Treated as
    // local media by the renderer (no remote-image gate).
    attachments: sendAttachments.map((a) => ({
      filename: a.filename,
      mime: a.mime,
      size: a.size,
      key: null,
      staged_key: a.key,
      url: a.mime.startsWith('image/') || a.mime.startsWith('video/') ? attachmentSrc(a) : undefined,
    })),
  }
  // Read now: another conversation may be open by the time this goes out.
  const shownBefore = mail$.messages.peek().map((message) => message.id)
  if (sendAt === undefined) {
    mail$.messages.push(sent)
    thread$.pendingOwnSendId.set(tempId)
  }

  // Clear the composer optimistically, in the same tick as the click: nothing
  // has happened since that could make the box anyone else's. On a failed SMTP
  // send the message stays in the pane with a "failed" status (retry from the
  // bubble or delete from the context menu), so we don't restore the draft.
  // Retry replays the stored PendingSend payload below, not the (now-cleared)
  // composer text, so clearing here doesn't affect retry.
  const box = {
    text: compose$.composer.peek(),
    attachments,
    from: compose$.quickReplyFrom.peek(),
    added,
    chosen: compose$.quickReplyChosen.peek(),
    signatureOff: compose$.quickReplySignatureOff.peek(),
    signatureUnmanaged: compose$.quickReplySignatureUnmanaged.peek(),
    signatureKey: compose$.quickReplySignatureKey.peek(),
    sign: compose$.quickReplySign.peek(),
    encryptChoice: compose$.quickReplyEncrypt.peek(),
  }
  // The next reply in this thread starts with the default recipients.
  compose$.quickReplyAdded.set(null)
  clearQuickReplyDraftOwnership()
  // The next reply in this thread starts fresh, with the signature on.
  startFreshQuickReply()
  const clearedGeneration = quickReplyBoxGeneration

  const dropUnsentBubble = () => {
    const index = mail$.messages.peek().findIndex((message) => message.id === tempId)
    if (index >= 0) mail$.messages.splice(index, 1)
  }
  // Nothing went out and the box is someone else's now, so the reply cannot go
  // back where it came from — and without a claimed draft the bubble is its
  // only copy. Write it out as a draft of its own, and keep the bubble standing
  // (failed, so it doesn't read as sent) until that lands: a rescue that fails
  // too — the identity allocation this save needs is often the very thing that
  // just failed — must not take the last copy down with it. The bubble's Retry
  // then re-runs this, so the reply is recoverable once the backend is back.
  // One id across the rescue's attempts: a failed save may have written its copy
  // anyway, and a retry under a fresh id would put the reply in Drafts twice.
  // The same goes for a copy an autosave of this reply may have left.
  let rescueDraftId = ''
  const rescueUnsentQuickReply = async (): Promise<void> => {
    // Registered before the first await (see abortUnsent), so deleting the
    // bubble mid-rescue is seen here rather than missing the registration and
    // resurrecting it afterwards.
    const rescue = getUnsentRescue(tempId)
    if (!rescue || rescue.cancelled) return
    rescue.inFlight = true
    let savedDraftId = ''
    try {
      // An autosave that started before the click may still be writing this
      // very reply; it hands its id to the claim when it lands. Wait for that
      // rather than racing it — a second draft alongside the one it saves is
      // the same reply twice in Drafts. The claim has to stay in the pending
      // list until then for the handover to find it.
      while (quickReplyDraftSaveInFlight) await quickReplyDraftSaveInFlight
      // A scheduled reply leaves nothing to retry, and its last edits may not
      // have reached the claim's draft: write them over it.
      if (!claim.draftId || sendAt !== undefined) {
        const ownDraftId = draftOpenInComposeTab(claim.draftId) ? '' : claim.draftId
        savedDraftId = await saveComposedDraft({
          accountId: replyAccountId,
          from: addressed.from,
          to: addressed.to,
          cc: addressed.cc,
          bcc: addressed.bcc,
          replyTo: addressed.replyTo,
          subject,
          rich: false,
          content: withDraftReplyQuote(text, chosen),
          inReplyTo: addressed.in_reply_to,
          references: addressed.references,
          draftMessageId: rescueDraftId || ownDraftId || claim.unconfirmedDraftId || newDraftMessageId(),
          attachments: box.attachments,
          encrypt,
          sign,
        })
        unconfirmedDraftIds.delete(normalizeMessageId(savedDraftId))
      }
    } catch (saveError) {
      console.error('Failed to save unsent quick reply as a draft:', saveError)
      rescueDraftId = draftIdOfFailedSave(saveError) ?? rescueDraftId
      if (rescueDraftId) unconfirmedDraftIds.add(normalizeMessageId(rescueDraftId))
      rescue.inFlight = false
      // The bubble is still the reply: say so, since the thrown send error goes
      // nowhere the user can see. Its Retry runs this again.
      if (!rescue.cancelled) showToast(t('compose.toast.sendFailed'), 'error')
      return
    } finally {
      // Whether or not a copy reached the server, the claim is done: left in
      // the pending list it would keep hiding its draft and could adopt the id
      // of a save for the reply the user has moved on to.
      releaseUnsentQuickReplyClaim(claim)
    }
    discardUnsentRescue(tempId)
    dropUnsentBubble()
    // The user deleted the bubble while this was on the wire — they threw the
    // reply away, so the copy it just wrote (its own, or the one the autosave
    // handed over) goes with it.
    const strandedDraftId = rescue.cancelled ? savedDraftId || claim.draftId : ''
    if (strandedDraftId) {
      await discardSavedDraftCopy({
        threadId: activeT.thread_id,
        messageId: '',
        folderId: '',
        accountId: replyAccountId,
        draftMessageId: strandedDraftId,
      })
    }
  }

  // A send that dies before anything went out takes its bubble back down and
  // puts the reply back in the box — unless the user has typed or navigated
  // since, in which case the box is theirs and the reply lives on in a draft:
  // the one the claim took, or the one the rescue writes for it.
  const abortUnsent = (error: unknown): unknown => {
    if (quickReplyBoxGeneration === clearedGeneration) {
      compose$.composer.set(box.text)
      compose$.composerAttachments.set(box.attachments)
      compose$.quickReplyFrom.set(box.from)
      compose$.quickReplyAdded.set(box.added)
      compose$.quickReplyChosen.set(box.chosen)
      compose$.quickReplySignatureOff.set(box.signatureOff)
      compose$.quickReplySignatureUnmanaged.set(box.signatureUnmanaged)
      compose$.quickReplySignatureKey.set(box.signatureKey)
      compose$.quickReplySign.set(box.sign)
      compose$.quickReplyEncrypt.set(box.encryptChoice)
      // The box holds the claim's reply again, so releasing hands it back.
      claim.generation = quickReplyBoxGeneration
      dropUnsentBubble()
      releaseUnsentQuickReplyClaim(claim)
    } else if (claim.draftId && sendAt === undefined) {
      // The box has moved on, but the reply survives in the draft the claim
      // took and is about to unsuppress — the bubble is redundant.
      dropUnsentBubble()
      releaseUnsentQuickReplyClaim(claim)
    } else {
      // The bubble is the reply until the rescue lands a copy on the server, so
      // it stands as failed and the rescue is registered before it starts:
      // deleting the bubble in that window has to reach the rescue. Releases
      // the claim itself, once the autosave it may be waiting on has had its
      // chance to hand a draft over.
      // A scheduled reply had none until now.
      if (sendAt !== undefined && ui$.selectedThread.peek() === activeT.thread_id) mail$.messages.push(sent)
      setSendStatus(tempId, 'failed')
      const bubble = mail$.messages.peek().find((message) => message.id === tempId) ?? sent
      setUnsentRescue(tempId, {
        threadId: activeT.thread_id,
        bubble: { ...bubble, send_status: 'failed' },
        retry: rescueUnsentQuickReply,
        inFlight: false,
        cancelled: false,
      })
      void retryRescue(tempId)
    }
    return error
  }

  const failSchedule = (error: unknown): false => {
    abortUnsent(error)
    showToast(error instanceof Error ? error.message : t('compose.toast.sendFailed'), 'error')
    return false
  }

  // Guarantee the open thread is loaded *with Message-IDs* before choosing a
  // reply target. A message synced from its envelope (e.g. one opened straight
  // from a notification) carries no Message-ID until its body is fetched —
  // upsert_messages persists only the recipient lists. If we reply off such a
  // header-less copy (or fall back to the thread card, which also has no
  // Message-ID), buildReplyThreading produces empty In-Reply-To/References and
  // the reply starts an orphan thread on the recipient's side. Loading the
  // thread runs each message through read_cached_or_fetch, which back-fills the
  // Message-ID. Checking only for *a* loaded message isn't enough — it's
  // satisfied by the header-less copy we need to refetch.
  const hasThreadingTarget = () =>
    mail$.messages.get().some((m) => m.thread_id === activeT.thread_id && (m.message_id || '').trim())
  if (!hasThreadingTarget()) {
    try {
      await loadThread(activeT.thread_id)
    } catch (error) {
      if (sendAt !== undefined) return failSchedule(error)
      throw abortUnsent(error)
    }
    addressed = addressReply()
  }

  // The quote goes out with the mail but stays out of the box and the bubble:
  // the conversation already shows the message it answers.
  let outgoing = { body: text, html, attachments: sendAttachments }
  // The load may have shown the reply target to be encrypted mail; still this
  // thread's choice only.
  // The box is cleared by now, so this reads the target, not the next reply.
  if (!encryptChosen) encrypt ||= !!addressed.target?.crypto?.encrypted
  // A decrypted original is never quoted into an unencrypted reply ("Re:
  // What's up Johnny?"): its text would go out in the clear.
  const quote = mayQuoteInto(addressed.target, encrypt) ? replyQuote(addressed.target, !!chosen) : undefined
  // A saved quoted reply carried back into the box already holds its quote.
  if (quote && !bodyHasReplyQuote(text, quote)) {
    const body = text.trim() ? `${text.replace(/\n+$/, '')}\n\n${quote.text}` : quote.text
    // The box is plain text: only an HTML original makes the reply HTML, and not
    // when plain text was chosen.
    if ((!quote.rich || settings$.composeFormat.peek() === 'plain') && !html) {
      outgoing = { ...outgoing, body }
    } else {
      // The original's inline images are served from the media cache; they go
      // out as attachments of this reply, like a forward's.
      const prepared = await prepareInlineImages(
        inlineRichStyles(`${html || textToHtml(text)}${quote.html}`),
        sendAttachments,
      )
      outgoing = { body, html: prepared.html, attachments: prepared.attachments }
    }
  }

  if (sendAt !== undefined) {
    const files = outgoing.attachments.map(outgoingAttachment)
    try {
      await invoke('scheduled.create', {
        id: claim.draftId || newDraftMessageId(),
        send_at: sendAt,
        // The core discards it once the reply is safely in the outbox, even if
        // that has to wait for a connection.
        ...(claim.draftId && !draftOpenInComposeTab(claim.draftId) ? { draft_id: claim.draftId } : {}),
        account_id: replyAccountId,
        from: addressed.from,
        to: addressed.to,
        cc: addressed.cc,
        bcc: addressed.bcc,
        reply_to: addressed.replyTo,
        subject,
        body: outgoing.body,
        html: outgoing.html,
        in_reply_to: addressed.in_reply_to,
        references: addressed.references,
        encrypt,
        plain: !encrypt,
        ...(sign === undefined || encrypt ? {} : { sign }),
        attachments: files,
      })
    } catch (error) {
      return failSchedule(error)
    }
    // The outbox keeps copies of its own.
    releaseComposerFiles({ keys: files.flatMap((file) => (file.key ? [file.key] : [])) })
    guardSendingDraft(tempId, claim, replyAccountId)
    showToast(t('scheduled.saved'))
    finishAfterSend(tempId)
    return
  }

  let messageId: string
  try {
    messageId = await allocateMessageIdentity(replyAccountId, false)
  } catch (error) {
    throw abortUnsent(error)
  }
  const payload: PendingSend = {
    account_id: replyAccountId,
    to: addressed.to,
    cc: addressed.cc,
    bcc: addressed.bcc,
    reply_to: addressed.replyTo,
    subject,
    body: outgoing.body,
    html: outgoing.html,
    in_reply_to: addressed.in_reply_to,
    references: addressed.references,
    from: addressed.from,
    message_id: messageId,
    encrypt,
    // The quick reply always decides, so it always says.
    plain: !encrypt,
    // Encrypted mail is always signed; unset follows the account's default.
    ...(sign === undefined || encrypt ? {} : { sign }),
    attachments: outgoing.attachments.map(outgoingAttachment),
  }
  // Carry the real Message-ID and References chain on the bubble so a follow-up
  // reply sent before this one syncs back threads against it
  // (buildReplyThreading reads message_id + references) instead of starting a
  // fresh thread. The bubble may be gone by now — a thread switch during the
  // awaits above drops it from the list — in which case there is nothing to
  // patch; the send itself is unaffected.
  const identity = {
    message_id: messageId,
    references: addressed.references,
    to: addressed.to,
    cc: addressed.cc,
    bcc: addressed.bcc,
    from_addr: addressed.from || activeAcc?.email || '',
  }
  patchBubble(tempId, identity)
  guardSendingDraft(tempId, claim, replyAccountId)
  setPendingSend(tempId, payload, {
    ...sent,
    ...identity,
  })
  notePendingSendKnown(tempId, shownBefore)

  await dispatchSend(tempId)
}

// From this point the current quick reply belongs to the send. Keep background
// thread refreshes from hydrating its still-persisted draft back into the
// editor until the send and the post-send discard settle. This is keyed by the
// send so navigation cannot accidentally reopen the race. The claim becomes the
// guard, carrying whatever a save that landed meanwhile handed to it.
function guardSendingDraft(tempId: string, claim: QuickReplySendClaim, accountId: string) {
  pendingQuickReplySendClaims.splice(pendingQuickReplySendClaims.indexOf(claim), 1)
  quickReplySendHydrationGuards.set(tempId, {
    threadId: claim.threadId,
    accountId,
    draftId: claim.draftId,
    unconfirmedDraftId: claim.unconfirmedDraftId,
    claimTick: claim.tick,
    inFlight: true,
    suppressDraft: true,
  })
  publishSendingDraftIds()
}

// Set the send lifecycle status on the optimistic message with the given id.
function setSendStatus(tempId: string, status: Message['send_status']) {
  setPendingSendStatus(tempId, status)
  patchBubble(tempId, { send_status: status })
}

function patchBubble(tempId: string, patch: Partial<Message>) {
  const idx = mail$.messages.peek().findIndex((m) => m.id === tempId)
  if (idx >= 0) mail$.messages[idx].assign(patch)
  // A conversation out of view keeps its page, which would come back with what
  // the bubble had when it was left.
  for (const [threadId, data] of Object.entries(threadData$.peek())) {
    const at = data?.messages.findIndex((m) => m.id === tempId) ?? -1
    if (at >= 0) threadData$[threadId].messages[at].assign(patch)
  }
}

const sendsInFlight = new Set<Promise<unknown>>()

/** Waits for the replies and reactions being sent, and for those that never went out to be
 * saved to Drafts instead, for signing out. False when one failed: a draft of
 * it may be older than what was sent. */
export async function settleQuickReplySends(): Promise<boolean> {
  const reactionsSent = await settleReactions()
  await Promise.all(unsentRescues().map(([id]) => retrySend(id)))
  const busy = () =>
    // Being prepared for sending, saved instead, or sent.
    pendingQuickReplySendClaims.length > 0 ||
    unsentRescues().some(([, rescue]) => rescue.inFlight) ||
    sendsInFlight.size > 0
  while (busy()) await new Promise((resolve) => setTimeout(resolve, 100))
  return reactionsSent && unsentRescues().length === 0 && pendingSendIds().length === 0
}

// Fire the `mail.send` bridge call for a pending message and reconcile its
// status. On success the payload is dropped; on failure it's kept so the user
// can retry. Shared by the initial send and retrySend().
async function dispatchSend(tempId: string) {
  const payload = getPendingSend(tempId)
  if (!payload) return
  const guard = quickReplySendHydrationGuards.get(tempId)
  if (guard) {
    guard.inFlight = true
    guard.suppressDraft = true
    publishSendingDraftIds()
  }
  setSendStatus(tempId, 'sending')
  try {
    // The bubble keeps showing the message's files until the server's copy
    // replaces it.
    const request = invoke('mail.send', { ...payload, sent_preview: tempId })
    sendsInFlight.add(request)
    const result = await request.finally(() => sendsInFlight.delete(request))
    // deleteMessage forgot the payload of a bubble the user threw away while
    // it was sending: nothing shows its files. A bubble merely out of view (the
    // reader moved to another conversation) keeps them until the server's copy
    // replaces it (loadThread), or until the next run.
    const thrownAway = !getPendingSend(tempId)
    discardPendingSend(tempId)
    setSendStatus(tempId, 'sent')
    if (thrownAway) releaseComposerFiles({ sent: tempId })
    warnUndelivered(deliveryOf(result))
    finishAfterSend(tempId)
  } catch (error) {
    settleFailedQuickReplySendGuard(tempId)
    setSendStatus(tempId, 'failed')
    if (getPendingSend(tempId)) {
      // Its copy may have come, and taken the bubble's place, while this waited.
      letGoOfDelivered(mail$.messages.peek())
      if (!getPendingSend(tempId)) return
      restoreUnsentBubbles(mail$.messages.peek())
    }
    // The bubble was thrown away while this send was out (deleteMessage forgot
    // its payload): nothing will retry it.
    if (!getPendingSend(tempId))
      releaseComposerFiles({ keys: payload.attachments.flatMap((a) => (a.key ? [a.key] : [])) })
    const message = error instanceof Error ? error.message : t('compose.toast.sendFailed')
    // A submission server whose certificate we cannot validate (a local bridge
    // with a self-signed one, or one that rotated since setup) is unreachable
    // until that certificate is pinned. Offer it and retry on acceptance
    // instead of leaving a failed bubble the user can only retry into the same
    // failure.
    if (await offerCertificateTrust(payload.account_id, message, () => holdUntilSettled(dispatchSend(tempId)))) return
    showToast(message, 'error')
  }
}

/** Discards the draft of a reply that is out. Quitting before it is gone would
 * leave the reply looking unsent. */
function finishAfterSend(tempId: string) {
  const release = holdQuit(settleQuickReplySends)
  void finishQuickReplySendLifecycle(tempId).finally(() => release())
}

// A send can fail here and have gone out all the same (the server took the
// reply, and its answer was lost): once its copy shows, there is nothing left
// to retry, and its draft goes.
const letGoOfDelivered = (messages: Message[]) => {
  const failed = pendingSendBubbles().filter((bubble) => bubble.send_status === 'failed')
  if (failed.length === 0) return
  for (const id of bubblesWithServerCopy(failed, messages, pendingSendKnown)) {
    const payload = getPendingSend(id)
    discardPendingSend(id)
    releaseComposerFiles({ keys: payload?.attachments.flatMap((a) => (a.key ? [a.key] : [])) ?? [] })
    finishAfterSend(id)
  }
}
mail$.messages.onChange(({ value }) => letGoOfDelivered(value))

async function finishQuickReplySendLifecycle(tempId: string) {
  const guard = quickReplySendHydrationGuards.get(tempId)
  if (!guard) return
  // An autosave this send overtook is still writing the reply's draft. Let it
  // land — discarding ahead of it would delete nothing and leave the copy
  // behind — and pick up the id it hands over.
  while (quickReplyDraftSaveInFlight) await quickReplyDraftSaveInFlight
  // Both the saved copy and any a failed autosave may have left went out with
  // the reply — except one opened in the full editor while the send was out
  // (from the Drafts list, or after a failure the user retried): it is the
  // user's again, and emptying the editor they are typing in is worse than
  // leaving a draft behind.
  const leftovers = [guard.draftId, guard.unconfirmedDraftId].filter((id) => id && !draftOpenInComposeTab(id))
  await Promise.all(
    leftovers.map((draftMessageId) => {
      unconfirmedDraftIds.delete(normalizeMessageId(draftMessageId))
      return discardSentDraft({
        threadId: guard.threadId,
        messageId: '',
        folderId: '',
        accountId: guard.accountId,
        draftMessageId,
      })
    }),
  )
  if (quickReplySendHydrationGuards.get(tempId) !== guard) return
  // The send is settled either way. A copy the discard couldn't remove yet is
  // not a safety net to hand back like a failed send's: the message went out,
  // so discardSentDraft keeps it suppressed and retries on its own.
  quickReplySendHydrationGuards.delete(tempId)
  publishSendingDraftIds()
}

function settleFailedQuickReplySendGuard(tempId: string) {
  const guard = quickReplySendHydrationGuards.get(tempId)
  if (!guard) return
  guard.inFlight = false
  if (ui$.selectedThread.peek() !== guard.threadId) guard.suppressDraft = false
  publishSendingDraftIds()
}

// Re-attempt a previously failed send, triggered by clicking the failed bubble.
export async function retrySend(messageId: string) {
  // A bubble whose reply never reached the server retries the rescue, not a
  // send that never had a payload. It stays registered throughout — a delete
  // during the attempt must still find it — so a second click is turned away
  // by the in-flight flag instead.
  const rescue = getUnsentRescue(messageId)
  if (rescue) {
    if (!rescue.inFlight) await retryRescue(messageId)
    return
  }
  if (!getPendingSend(messageId)) return
  await holdUntilSettled(dispatchSend(messageId))
}
