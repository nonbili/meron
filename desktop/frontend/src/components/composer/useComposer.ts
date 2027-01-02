import { threadWindowSession } from '../../lib/windowSession'
import { standaloneCompose } from '../../lib/composeWindow'
import { useEffect, useRef, useState } from 'react'
import { encryptionBlocksSend, recipientAddresses, useRecipientKeys } from '../crypto/EncryptToggle'
import { confirmKeyChanges } from '../../states/crypto'
import { Extension, useEditor } from '@tiptap/react'
import { Plugin, TextSelection } from '@tiptap/pm/state'
import { DOMParser as PMDOMParser, DOMSerializer } from '@tiptap/pm/model'
import type { Editor } from '@tiptap/react'
import { liftTarget } from '@tiptap/pm/transform'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { useScheduledTranslation } from '../scheduled/labels'
import { confirmAction, showToast } from '../../states/ui'
import { incompleteRecipients } from '../../lib/recipientInput'
import { settings$ } from '../../states/settings'
import type { ComposeDraft, ComposerAttachment } from '../../types'
import {
  sendComposed,
  appendSentMessage,
  saveComposedDraft,
  draftIdOfFailedSave,
  updateComposeDraft,
  finishClosingMessageTab,
  composedContent,
  closeComposeTabKeepingDraft,
  announceSavedDrafts,
  resolveSignatureFor,
  signatureOptionsFor,
} from '../../states/compose'
import {
  bodyWithSwappedSignature,
  selectedSignatureOption,
  signatureForms,
  signatureSwitch,
  switchedSignature,
  withConvertedRestoreAnchor,
  withRestoreAnchor,
  type ComposeBody,
  type SignatureSwitch,
  type SignatureTracking,
} from '../../lib/signature'
import { warnUndelivered } from '../../states/undelivered'
import { compose$, newDraftMessageId } from '../../states/composeState'
import { htmlToText } from '../../lib/html'
import { isTyping } from '../../lib/shortcuts'
import { invoke } from '../../lib/bridge'
import { isExternalFileDrop } from '../../lib/useFileDrop'
import {
  readAttachment,
  reportUnattachedFiles,
  settleAttachment,
  takeWithinAttachmentLimits,
} from '../../lib/attachFiles'
import { contextualErrorMessage } from '../../lib/errors'
import { draftSaveErrorMessage } from '../../lib/draftSaveErrors'
import { discardSavedDraftCopy } from '../../states/mailMoves'
import { discardClosedDraft, discardSentDraft } from '../../states/quickReply'
import {
  attachmentSrc,
  claimComposerFiles,
  composerFileKeys,
  pickStagedFiles,
  releaseComposerFiles,
  releaseStagedFiles,
  stagedAttachment,
  type AttachableFile,
} from '../../lib/composerMedia'
import { LOCAL_SEND_PREFIX } from '../../states/pendingSends'
import { getComposeSession, registerComposeSession, setDraftUnsaved } from '../../states/composeSessions'
import { accounts$, isSendableAccount } from '../../states/accounts'
import { ResizableImage } from './composerImage'
import { composerContentExtensions } from './composerSchema'
import {
  clipboardHasImageMarkup,
  createInlineId,
  extractClipboardImages,
  inlineRichStyles,
  needsClipboardImageFallback,
  prepareInlineImages,
  readClipboardImages,
  readNativeClipboardImage,
  replaceEditorContentDiff,
  textToHtml,
  type NativeClipboardImage,
} from './composerHelpers'

// Stands in for the caret while the body is converted between rich and plain
// text: a private-use character, which neither conversion touches, and one
// the body doesn't hold already (pasted text can).
function caretMarkFor(text: string): string {
  let code = 0xe000
  while (text.includes(String.fromCharCode(code)) && code < 0xf8ff) code++
  return String.fromCharCode(code)
}

const isFocused = (el: HTMLElement | null) => !!el && el.ownerDocument.activeElement === el

/** The offset in `text` of an offset in a textarea showing it: the textarea
 * has every line break as LF, and a draft seeded from elsewhere (a mailto:
 * body) can still hold CRLF or CR until it is edited. */
function draftOffsetOf(text: string, offset: number): number {
  let at = 0
  for (let seen = 0; at < text.length && seen < offset; seen++) {
    at += text[at] === '\r' && text[at + 1] === '\n' ? 2 : 1
  }
  return at
}

/** Where the rich body's caret falls in its plaintext conversion. */
function plainCaretOf(editor: Editor): number | undefined {
  // The plain body, not the document's text: an inline image's filename is in it.
  const mark = caretMarkFor(htmlToText(editor.getHTML()))
  const tr = editor.state.tr.insertText(mark, editor.state.selection.to)
  const container = document.createElement('div')
  container.append(DOMSerializer.fromSchema(editor.schema).serializeFragment(tr.doc.content))
  const at = htmlToText(container.innerHTML).indexOf(mark)
  return at < 0 ? undefined : at
}

/** Where the plaintext caret falls in the rich body converted from `text`
 * (the editor's document by now). The marked text is converted on the side
 * and only gives which paragraph the caret is in and how far into it: the
 * editor drops whitespace at a paragraph's edges, which the marker can keep in
 * the copy, so the offset is clamped to the paragraph the editor holds. */
function richCaretOf(editor: Editor, text: string, caret: number): number | undefined {
  const mark = caretMarkFor(text)
  const container = document.createElement('div')
  container.innerHTML = textToHtml(text.slice(0, caret) + mark + text.slice(caret))
  let block = -1
  let offset = 0
  let found = false
  PMDOMParser.fromSchema(editor.schema)
    .parse(container)
    .descendants((node) => {
      if (found) return false
      if (!node.isTextblock) return true
      block++
      let inBlock = -1
      node.forEach((child, childOffset) => {
        if (inBlock < 0 && child.isText) {
          const at = (child.text ?? '').indexOf(mark)
          if (at >= 0) inBlock = childOffset + at
        }
      })
      if (inBlock >= 0) {
        found = true
        offset = inBlock
      }
      return false
    })
  if (!found) return undefined
  let at: number | undefined
  let index = -1
  editor.state.doc.descendants((node, pos) => {
    if (at !== undefined) return false
    if (!node.isTextblock) return true
    index++
    if (index === block) at = pos + 1 + Math.min(offset, node.content.size)
    return false
  })
  return at
}

// Cmd/Ctrl+Enter sends (Composer's handleSendShortcut), but TipTap binds it to
// a line break (HardBreak) and to leaving a code block, and the editor sees the
// key first: the message went out with an extra line. Claiming it in the editor
// leaves the key to the send shortcut. Shift+Enter still breaks a line.
const SendShortcutKey = Extension.create({
  name: 'sendShortcutKey',
  addKeyboardShortcuts() {
    return { 'Mod-Enter': () => true }
  },
})

const ExitPastedLink = Extension.create({
  name: 'exitPastedLink',
  addProseMirrorPlugins() {
    return [
      new Plugin({
        appendTransaction(transactions, _oldState, state) {
          const { empty, $from } = state.selection
          if (!empty || !transactions.some((transaction) => transaction.getMeta('paste'))) return

          // Leave the link at its end, while keeping any surrounding formatting.
          const link = state.schema.marks.link.isInSet(state.storedMarks ?? $from.marks())
          if (link && !link.isInSet($from.nodeAfter?.marks ?? [])) return state.tr.removeStoredMark(link)
        },
      }),
    ]
  },
})

const ComposerBlockquote = Extension.create({
  name: 'composerBlockquote',
  addKeyboardShortcuts() {
    return {
      Enter: () => {
        const { state, view } = this.editor
        const { empty, $from } = state.selection
        const paragraph = $from.parent
        if (!empty || paragraph.type.name !== 'paragraph') return false
        if ($from.node(-1).type.name !== 'blockquote') return false

        // Quoted email can have multiple visual lines in one paragraph.
        let lineStart = 0
        let lineEnd = paragraph.content.size
        paragraph.forEach((node, offset) => {
          if (node.type.name !== 'hardBreak') return
          if (offset < $from.parentOffset) lineStart = offset + node.nodeSize
          else lineEnd = Math.min(lineEnd, offset)
        })
        if (paragraph.textBetween(lineStart, lineEnd, '', '\ufffc').trim()) return false

        // Replace this line and its adjacent breaks with a paragraph that can be lifted.
        const from = Math.max(0, lineStart - 1)
        const to = Math.min(paragraph.content.size, lineEnd + 1)
        let caret = $from.start() + from
        const tr = state.tr.delete(caret, $from.start() + to)
        if (from > 0) {
          tr.split(caret)
          caret += 2
        }
        if (to < paragraph.content.size) tr.split(caret)

        const range = tr.doc.resolve(caret).blockRange()
        const target = range && liftTarget(range)
        if (!range || target == null) return false
        view.dispatch(tr.setSelection(TextSelection.create(tr.doc, caret)).lift(range, target).scrollIntoView())
        return true
      },
    }
  },
  addGlobalAttributes() {
    // Keep the cite type so the conversation view can fold quoted replies.
    return [
      {
        types: ['blockquote'],
        attributes: {
          type: {
            default: null,
            parseHTML: (element) => element.getAttribute('type'),
            renderHTML: (attributes) => (attributes.type ? { type: attributes.type } : {}),
          },
        },
      },
    ]
  },
})

// All of the Composer's behaviour: the tiptap editor, attachment handling
// (paste/drop/file-picker, inline images), rich/plain toggling, autosave, and
// send. The component consumes the returned editor, draft and handlers and is
// left as mostly markup.
export function useComposer(tabId: string) {
  const { t } = useTranslation()
  const scheduled = useScheduledTranslation()
  const tabs = useValue(compose$.tabs)
  const spellCheck = useValue(settings$.spellCheck)
  const tab = tabs.find((t) => t.id === tabId)
  const draft = tab?.compose
  const sessionRef = useRef<ReturnType<typeof getComposeSession> | null>(null)
  if (!sessionRef.current) sessionRef.current = getComposeSession(tabId)
  const session = sessionRef.current

  const [sending, setSending] = useState(false)
  const [closingWindow, setClosingWindow] = useState(!!session.savingToClose)
  const [error, setError] = useState('')
  const [saveStatus, setSaveStatus] = useState<'idle' | 'saving' | 'saved' | 'error'>('idle')

  /**
   * Stop autosaving and wait for whatever is already running. Every exit from
   * the composer goes through this first: a save in flight may be allocating
   * the very draft the caller is about to send or delete, and one queued behind
   * it would recreate the draft moments later.
   */
  const stopSaving = async () => {
    session.savesStopped = true
    await session.saveChain
  }

  /** The draft as the tab holds it now, rather than as this render saw it. */
  const latestDraft = () => compose$.tabs.peek().find((t) => t.id === tabId)?.compose

  /**
   * Delete the server-side copy of a draft: the one the last save actually
   * wrote, which by then is the allocated id rather than the local placeholder
   * the composer opened with.
   *
   * A tab opened from the Drafts list carries `sourceDraft`, whose thread is
   * the draft itself and disappears with it. A reply escalated out of a
   * conversation has no such row — only the tab's conversation, which keeps its
   * card and needs its Draft badge cleared once the draft behind it is gone.
   */
  const remoteDraftOf = (target: ComposeDraft) => {
    const remoteId = target.draftMessageId?.startsWith('local-draft-') ? undefined : target.draftMessageId
    if (!remoteId && !target.sourceDraft) return null
    return {
      threadId: target.sourceDraft?.threadId ?? '',
      messageId: target.sourceDraft?.messageId ?? '',
      folderId: target.sourceDraft?.folderId ?? '',
      accountId: target.accountId,
      draftMessageId: remoteId,
      replyThreadId: target.sourceDraft ? '' : (tab?.threadId ?? ''),
    }
  }
  const discardRemoteDraft = async (target: ComposeDraft) => {
    const remote = remoteDraftOf(target)
    if (remote) {
      if (standaloneCompose || threadWindowSession)
        await invoke(threadWindowSession ? 'threadWindow.discardDraft' : 'composer.discardDraft', {
          draft: remote,
          closed: true,
        })
      else await discardClosedDraft(remote)
    }
  }

  /**
   * Throw the draft away: stop saving and close the tab at once, then let the
   * queue finish before deleting the server copy — a save still running would
   * otherwise put the draft back seconds later. The tab must not wait on that
   * save: a slow Drafts server would leave the close button seemingly dead.
   * A save that allocates a new id after the tab is gone discards its own copy
   * (the tab's account no longer matches), so the snapshot's id is enough here.
   */
  const discardAndClose = async () => {
    setError('')
    const drained = stopSaving()
    const current = latestDraft()
    if (!standaloneCompose && !threadWindowSession) finishClosingMessageTab(tabId)
    try {
      await drained
      const target = standaloneCompose || threadWindowSession ? latestDraft() : current
      if (target) {
        await discardRemoteDraft(target)
        // A saved draft's files went with it; these are the ones never saved,
        // or held under the placeholder id it had until its first save.
        releaseComposerFiles({ keys: composerFileKeys(target), draft: target.draftMessageId })
      }
      if (standaloneCompose || threadWindowSession) finishClosingMessageTab(tabId)
    } catch (err) {
      if (standaloneCompose || threadWindowSession) session.savesStopped = false
      const message = contextualErrorMessage(err, t('composer.status.couldNotDiscardDraft'))
      showToast(message, 'error')
    }
  }
  const [saveError, setSaveError] = useState('')

  /**
   * Esc: close the tab but keep the message in Drafts, unlike the × and
   * Discard (see closeComposeTabKeepingDraft). If the save lands, a toast says
   * where the message went and can reopen the tab, as Esc is easily pressed
   * by accident.
   */
  const closeKeepingDraft = async () => {
    if (standaloneCompose && !latestDraft()?.accountId) {
      await invoke('composer.closeWindow')
      return
    }
    const save = closeComposeTabKeepingDraft(tabId, discardAndClose)
    if ((standaloneCompose || threadWindowSession) && save) {
      setClosingWindow(true)
      try {
        const saved = await save
        if (threadWindowSession && saved) announceSavedDrafts([saved])
      } finally {
        setClosingWindow(false)
      }
      return
    }
    void save?.then((saved) => {
      if (saved) announceSavedDrafts([saved])
    })
  }
  const lastImagePasteAtRef = useRef(0)
  const previousFromEmailRef = useRef(draft?.fromEmail)
  // Captured once so the editor isn't reset on every keystroke / re-render.
  const initialHtml = useRef(draft?.html ?? '').current
  // When the composer opens with recipients already filled (reply/forward/
  // mailto), drop the cursor straight into the body; only a blank new message
  // should land on the To field.
  const focusBody = useRef((draft?.to ?? '').trim().length > 0).current
  // A seeded signature sits at the top of the body, above any quote, so landing
  // at the end would drop the cursor below it — and below the quote. Start puts
  // it on the blank line the signature was inserted under. A quote seeded
  // without a signature (a forward, a quoted reply) still sits below that line.
  const aboveQuote = draft?.signature?.placement === 'aboveQuote'
  const focusAt = useRef(draft?.signature?.html || aboveQuote ? ('start' as const) : ('end' as const)).current

  const editor = useEditor({
    extensions: [...composerContentExtensions(), ExitPastedLink, ComposerBlockquote, SendShortcutKey],
    content: initialHtml,
    editorProps: {
      attributes: {
        // Scales with the message text size, like the messages being answered.
        class:
          'tiptap-body focus:outline-none min-h-[240px] text-[calc(0.875rem*var(--me-message-scale))] leading-relaxed',
        spellcheck: String(spellCheck),
      },
      handlePaste: (_view, event) => {
        const imageFiles = extractClipboardImages(event.clipboardData)
        if (imageFiles.length === 0) {
          if (!needsClipboardImageFallback() || !clipboardHasImageMarkup(event.clipboardData)) return false
          event.preventDefault()
          pasteImageFromClipboard(Date.now(), { inline: true })
          return true
        }
        event.preventDefault()
        lastImagePasteAtRef.current = Date.now()
        addFiles(imageFiles, { inline: true })
        return true
      },
      handleDrop: (view, event, _slice, moved) => {
        if (moved || !event.dataTransfer) return false
        // Files from outside. On Linux they arrive as their file:// addresses
        // only, and Composer gets the files themselves (useFileDrop).
        const hasFiles = (event.dataTransfer.files?.length ?? 0) > 0
        if (!hasFiles && !isExternalFileDrop(event.dataTransfer)) return false
        // Nothing of the drop goes into the body as text. Images go in where
        // they were dropped: the caret is put there for them, here or when
        // Composer has them. Other files Composer attaches.
        event.preventDefault()
        const imageFiles = extractClipboardImages(event.dataTransfer)
        // Only for images, or files not known yet (Linux): a file that is just
        // attached leaves the selection where it was.
        if (imageFiles.length > 0 || !hasFiles) {
          const at = view.posAtCoords({ left: event.clientX, top: event.clientY })
          if (at) view.dispatch(view.state.tr.setSelection(TextSelection.near(view.state.doc.resolve(at.pos))))
        }
        if (imageFiles.length > 0) addFiles(imageFiles, { inline: true, afterSelection: true })
        return true
      },
    },
    autofocus: focusBody ? focusAt : false,
    onUpdate: ({ editor }) => updateComposeDraft(tabId, { html: editor.getHTML() }),
  })

  useEffect(() => {
    if (!draft) return
    registerComposeSession(tabId, discardAndClose, closeKeepingDraft, setClosingWindow)
    // Esc needs this composer's last save, so it goes with the composer; the
    // × still discards a tab whose composer is gone.
    return () => {
      if (session.closeKeepingDraft === closeKeepingDraft) session.closeKeepingDraft = undefined
      if (session.setClosingState === setClosingWindow) session.setClosingState = undefined
    }
  }, [draft, session, tabId])

  useEffect(() => {
    if (editor && !editor.isDestroyed) editor.view.dom.setAttribute('spellcheck', String(spellCheck))
  }, [editor, spellCheck])

  // The plaintext body has the same problem, and an autofocused <textarea>
  // always lands at the end: put the caret just before the signature instead,
  // which is where the message being written belongs.
  const textRef = useRef<HTMLTextAreaElement | null>(null)
  // Only the body the composer opens with focuses itself. One mounted later by
  // the rich/plain switch would take the focus from Subject or a recipient
  // field; it gets it back only when the body had it (refocusRef).
  const autoFocusTextRef = useRef(focusBody)
  useEffect(() => {
    autoFocusTextRef.current = false
  }, [])
  useEffect(() => {
    const el = textRef.current
    if (!el || !focusBody) return
    const signature = draft?.signature?.text
    if (!signature) {
      if (aboveQuote) el.setSelectionRange(0, 0)
      return
    }
    const at = el.value.indexOf(signature)
    if (at < 0) return
    const caret = el.value.slice(0, at).replace(/\s+$/, '').length
    el.setSelectionRange(caret, caret)
    // Mount only: after that the caret belongs to the user.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // Changing the From account rewrites the body's signature in state (see
  // states/compose). The editor holds its own copy of the document, so it has
  // to be re-seeded — the only edit to the body that doesn't come from typing.
  const editorAccountRef = useRef(draft?.accountId)
  useEffect(() => {
    if (!editor || !draft?.rich) return
    if (editorAccountRef.current === draft.accountId) return
    editorAccountRef.current = draft.accountId
    if (draft.html === editor.getHTML()) return
    const { from, to } = editor.state.selection
    editor.commands.setContent(draft.html || '<p></p>', { emitUpdate: false })
    // Keep the caret where the user was typing when the new document is long
    // enough to still hold it; otherwise tiptap leaves it at the start.
    if (to <= editor.state.doc.content.size) editor.commands.setTextSelection({ from, to })
  }, [editor, draft?.accountId, draft?.rich, draft?.html])

  // A draft that moves to another account leaves its Drafts copy behind: the
  // allocated id belongs to the account whose folder holds it, and saving under
  // the new account creates a second copy while the first lingers. Queue the
  // cleanup on the save chain so it cannot overtake a save still writing it.
  useEffect(() => {
    const previous = { accountId: session.savedAccountId, draftMessageId: session.savedDraftMessageId }
    const accountId = draft?.accountId
    if (!accountId || previous.accountId === accountId) {
      if (accountId) {
        session.savedAccountId = accountId
        session.savedDraftMessageId = draft?.draftMessageId
      }
      return
    }
    session.savedAccountId = accountId
    session.savedDraftMessageId = draft?.draftMessageId
    const orphan = previous.draftMessageId
    if (!previous.accountId || !orphan || orphan.startsWith('local-draft-')) return

    // The next save must not reuse the old account's id, so the tab goes back
    // to a placeholder and the old copy is deleted where it actually lives.
    const placeholder = newDraftMessageId()
    // The files go to the placeholder first: discarding the old copy lets go
    // of everything it held.
    const files = composerFileKeys(draft ?? {})
    updateComposeDraft(tabId, { draftMessageId: placeholder })
    session.savedDraftMessageId = undefined
    session.saveChain = session.saveChain.then(async () => {
      await claimComposerFiles(placeholder, files)
      try {
        await discardSavedDraftCopy({
          threadId: '',
          messageId: '',
          folderId: '',
          accountId: previous.accountId,
          draftMessageId: orphan,
        })
      } catch (err) {
        console.error('Discarding the previous account’s draft failed:', err)
      }
    })
  }, [session, tabId, draft?.accountId, draft?.draftMessageId])

  useEffect(() => {
    const sendAsChanged = previousFromEmailRef.current !== draft?.fromEmail
    previousFromEmailRef.current = draft?.fromEmail
    if (session.seenDraft && draft && session.seenDraft !== draft) setDraftUnsaved(tabId, true)
    session.seenDraft = draft
    if (!draft || !draft.accountId || sending || closingWindow) return

    setSaveStatus('idle')
    setSaveError('')
    const saveDraft = async () => {
      // The draft is read from the tab when the save actually runs, never from
      // the render that queued it. A queued save can wait behind a slower one
      // while the user changes the From account or keeps typing: pairing that
      // render's account and headers with the body as it stands now would file
      // one account's message under another's, and reusing that render's draft
      // id would allocate a second server draft.
      if (session.savesStopped) return
      const current = compose$.tabs.peek().find((t) => t.id === tabId)?.compose
      if (!current?.accountId) return

      // Autosaves overlap: a send-as change starts one immediately, and another
      // edit (a change of account, say) can start the next before it lands. Only
      // the newest may report back — an older one completing afterwards would
      // pin the tab to the draft id of a message it no longer describes.
      const generation = ++session.saveGeneration
      const isCurrent = () => generation === session.saveGeneration
      setSaveStatus('saving')
      setSaveError('')
      try {
        let content = composedContent(current)
        let attachments = current.attachments
        if (current.rich) {
          const prepared = await prepareInlineImages(content, attachments)
          content = inlineRichStyles(prepared.html)
          attachments = prepared.attachments
        }
        const draftMessageId = current.draftMessageId
        const savedDraftId = await saveComposedDraft({
          accountId: current.accountId,
          from: current.fromEmail,
          to: current.to.trim(),
          cc: current.cc.trim(),
          bcc: current.bcc.trim(),
          replyTo: current.replyTo.trim(),
          subject: current.subject.trim(),
          rich: current.rich,
          content,
          inReplyTo: current.inReplyTo,
          references: current.references,
          forwards: current.forwards,
          draftMessageId,
          attachments,
          encrypt: current.encrypt,
          decryptedInBody: current.decryptedInBody,
          sign: current.sign,
        })
        // A tab closed mid-save lands here too (no latest draft): nothing will
        // adopt the id, so a freshly allocated copy has to go now.
        const latest = compose$.tabs.peek().find((t) => t.id === tabId)?.compose
        if (latest?.accountId !== current.accountId) {
          if (savedDraftId !== draftMessageId) {
            // The copy took the editor's files along; the editor still lists
            // them, so they go to its own id before that copy is discarded.
            if (latest) await claimComposerFiles(latest.draftMessageId ?? '', composerFileKeys(latest))
            await discardSavedDraftCopy(
              { threadId: '', messageId: '', folderId: '', accountId: current.accountId, draftMessageId: savedDraftId },
              {
                failureMessage: latest
                  ? t('composer.status.couldNotCleanUpPreviousAccountDraft')
                  : t('composer.status.couldNotDiscardDraft'),
              },
            )
          }
          if (isCurrent()) {
            setSaveStatus('idle')
            setSaveError('')
          }
          return
        }
        if (latest === current) setDraftUnsaved(tabId, false)
        // Only the account that allocated an id may attach it to the tab.
        if (savedDraftId !== draftMessageId) updateComposeDraft(tabId, { draftMessageId: savedDraftId })
        if (!isCurrent()) return
        setSaveStatus('saved')
        setSaveError('')
      } catch (err) {
        console.error('Autosave draft failed:', err)
        if (latestDraft()) setDraftUnsaved(tabId, true)
        // Keep the id the failed save was writing under, as a successful one
        // would, so a copy that landed anyway is replaced or discarded later.
        const attemptedId = draftIdOfFailedSave(err)
        const latest = latestDraft()
        if (
          attemptedId &&
          latest?.accountId === current.accountId &&
          latest.draftMessageId === current.draftMessageId &&
          attemptedId !== current.draftMessageId
        ) {
          updateComposeDraft(tabId, { draftMessageId: attemptedId })
        } else if (!latest && attemptedId && attemptedId !== current.draftMessageId) {
          // The tab closed mid-save, so nothing will adopt the id; a copy that
          // landed anyway has to go now, as on the success path.
          await discardSavedDraftCopy(
            { threadId: '', messageId: '', folderId: '', accountId: current.accountId, draftMessageId: attemptedId },
            { failureMessage: t('composer.status.couldNotDiscardDraft') },
          )
        }
        if (!isCurrent()) return
        setSaveStatus('error')
        setSaveError(draftSaveErrorMessage(err))
      }
    }

    // Queue behind whatever save is already running, so two never allocate or
    // write the same draft at once.
    const queueSave = () => {
      session.saveChain = session.saveChain.then(saveDraft, saveDraft)
    }

    // A send-as choice is often the last edit before the composer closes. Start
    // that save immediately so unmounting cannot cancel it with the debounce.
    if (sendAsChanged) {
      queueSave()
      return
    }

    const timer = setTimeout(queueSave, 3000)
    return () => clearTimeout(timer)
  }, [
    draft?.accountId,
    draft?.fromEmail,
    draft?.to,
    draft?.cc,
    draft?.bcc,
    draft?.subject,
    draft?.replyTo,
    draft?.rich,
    draft?.text,
    draft?.html,
    draft?.quote,
    draft?.attachments,
    // Switched on after a plain autosave: the copy on the server is replaced
    // by an encrypted one rather than left there in the clear.
    draft?.encrypt,
    // The sign switch is recorded with the draft.
    draft?.sign,
    sending,
    closingWindow,
    editor,
    session,
  ])

  const update = (partial: Parameters<typeof updateComposeDraft>[1]) => updateComposeDraft(tabId, partial)

  // Toggling the body between rich and plaintext rewrites it through
  // htmlToText/textToHtml, so any signature inside it comes out transformed too.
  // The tracked copy has to go through the very same conversion or it could no
  // longer be found in the body it is supposed to describe (see lib/signature).
  const toggleRich = () => {
    if (!draft) return
    const mark = draft.signature
    // The body is another element in the other mode: the one being typed in
    // unmounts, and the focus would go with it, leaving the next keys to the
    // app's single-key shortcuts. The caret is carried over through the same
    // conversion as the text, by converting the text with a marker at it.
    const hadFocus = bodyHasFocus()
    if (draft.rich) {
      // Rich -> plaintext: capture text fallback.
      const html = editor?.getHTML() ?? draft.html
      const text = htmlToText(html)
      const signature = mark
        ? withConvertedRestoreAnchor({ ...mark, text: htmlToText(mark.html).trim() }, text, (tail) =>
            htmlToText(tail).replace(/^\n+/, ''),
          )
        : mark
      if (hadFocus) refocusRef.current = { caret: editor ? plainCaretOf(editor) : undefined }
      update({ rich: false, html, text, signature })
    } else {
      // Plaintext -> rich: seed editor from the plaintext content.
      const html = textToHtml(draft.text)
      const signature = mark
        ? withConvertedRestoreAnchor({ ...mark, html: textToHtml(mark.text) }, html, textToHtml)
        : mark
      const el = textRef.current
      const caret = el?.selectionEnd
      editor?.commands.setContent(html || '<p></p>')
      if (hadFocus && el && editor) {
        refocusRef.current = { caret: richCaretOf(editor, draft.text, draftOffsetOf(draft.text, caret ?? 0)) }
      }
      update({ rich: true, html, signature })
    }
  }

  // The body to type in, after the controls that would leave the focus
  // nowhere: the rich/plain switch (a new body element), and the quote's
  // controls (gone with the quote). A caret, when given, is a position in the
  // body of the mode it is focused in.
  const refocusRef = useRef<{ caret?: number } | null>(null)
  const bodyHasFocus = () =>
    draft?.rich ? !!editor && !editor.isDestroyed && editor.view.hasFocus() : isFocused(textRef.current)
  // Only when the control had the focus last (pressed from the keyboard, or in
  // a menu): pressed with the mouse, the controls leave it in the field it was in.
  const refocusIfLost = () => {
    const active = document.activeElement as HTMLElement | null
    if (!isTyping(active)) refocusRef.current = {}
  }
  useEffect(() => {
    const pending = refocusRef.current
    if (!pending || !draft) return
    refocusRef.current = null
    if (draft.rich) {
      if (!editor || editor.isDestroyed) return
      if (pending.caret === undefined) {
        editor.view.focus()
        return
      }
      const { doc } = editor.state
      const at = Math.min(pending.caret, doc.content.size)
      editor.view.dispatch(editor.state.tr.setSelection(TextSelection.near(doc.resolve(at))).scrollIntoView())
      editor.view.focus()
      return
    }
    const el = textRef.current
    if (!el) return
    el.focus()
    if (pending.caret !== undefined) {
      const at = Math.min(pending.caret, el.value.length)
      el.setSelectionRange(at, at)
    }
  })

  // The signature switch takes the tracked signature out of the body or puts
  // the account's back, through the same swap as a change of From account. A
  // rich editor holds its own copy of the document, so it is re-seeded, with the
  // caret kept where the user was when the new document still holds it.
  const account = useValue(() => accounts$.get().find((acc) => acc.id === draft?.accountId))
  useValue(settings$.signature)
  const accountSignature = resolveSignatureFor(account)
  // The draft's html follows every edit (the editor's onUpdate), as the From
  // swap relies on too.
  const body: ComposeBody | null = draft ? { rich: draft.rich, html: draft.html, text: draft.text } : null
  const signatureState: SignatureSwitch | null = body ? signatureSwitch(body, draft?.signature) : null
  const applySignature = (switched: { body: ComposeBody; tracking: SignatureTracking }) => {
    if (draft?.rich && editor) {
      // Only the signature's part of the document, outside the undo history:
      // what was typed before stays undoable, and Undo can't bring back a
      // signature the tracking says is gone (the switch would add a second).
      replaceEditorContentDiff(editor, switched.body.html || '<p></p>')
    }
    update({ html: switched.body.html, text: switched.body.text, signature: switched.tracking })
  }

  // A folded quote is unfolded into the end of the body, where the user can trim
  // it like any other text; from then on it is part of the body.
  const expandQuote = () => {
    const quote = draft?.quote
    // A decrypted original's quote is not offered while encryption is off.
    if (!quote || (draft.sensitiveSource && !draft.encrypt)) return
    // A decrypted original's quote now sits in the body: from here on the
    // draft can only go out (and be saved) encrypted.
    const decrypted = draft.sensitiveSource ? { decryptedInBody: true } : {}
    refocusIfLost()
    if (draft.rich && editor) {
      const before = editor.getHTML()
      editor.chain().insertContentAt(editor.state.doc.content.size, `<p></p>${quote.html}`).run()
      const html = editor.getHTML()
      // A signature switched off goes back above the quote, not under it.
      const signature = withRestoreAnchor(draft.signature, html.startsWith(before) ? html.slice(before.length) : '')
      update({ html, quote: undefined, signature, ...decrypted })
    } else {
      const text = composedContent(draft)
      const signature = withRestoreAnchor(draft.signature, text.endsWith(quote.text) ? quote.text : '')
      update({ text, quote: undefined, signature, ...decrypted })
    }
  }
  const switchSignature = (on: boolean) => {
    if (!draft || !body) return
    const switched = switchedSignature(body, draft.signature, accountSignature, on)
    if (switched) applySignature(switched)
  }
  // The account's other signatures, each one this body can carry (an
  // image-only one has no plaintext form). Picking one swaps it for the one in
  // the body, or puts it where the switched-off one went.
  const signatureOptions = signatureOptionsFor(account).filter((option) =>
    draft?.rich ? option.html : signatureForms(option.html).text,
  )
  const selectedSignatureKey =
    signatureState === 'on' ? (selectedSignatureOption(signatureOptions, draft?.signature)?.key ?? null) : null
  const selectSignature = (key: string | null) => {
    if (!draft || !body) return
    if (key === null) return switchSignature(false)
    const option = signatureOptions.find((candidate) => candidate.key === key)
    if (!option) return
    const next = signatureForms(option.html)
    const switched =
      signatureState === 'on'
        ? bodyWithSwappedSignature(body, draft.signature, next)
        : switchedSignature(body, draft.signature, next, true)
    if (switched && switched.tracking !== undefined) applySignature(switched)
  }

  const removeAttachment = (id: string) => {
    if (!draft) return
    refocusIfLost()
    const removed = draft.attachments.find((a) => a.id === id)
    update({ attachments: draft.attachments.filter((a) => a.id !== id) })
    // Unless a saved draft still holds it, or the text shows it. A send on its
    // way may still read it: the startup sweep takes it if nothing else does.
    if (removed?.key && !sending && !composerFileKeys({ html: draft.html }).includes(removed.key))
      releaseComposerFiles({ keys: [removed.key] })
  }

  const removeQuote = () => {
    refocusIfLost()
    update({ quote: undefined })
  }

  // Inline images replace the selection; with `afterSelection` (a drop) they go
  // in after it, so a dropped image never replaces one that is still selected
  // from the last insertion. The selection is read when each image is ready:
  // the body may have been edited while its file was written.
  const addFiles = (files: ArrayLike<AttachableFile>, options: { inline?: boolean; afterSelection?: boolean } = {}) => {
    const attachmentsNow = () => compose$.tabs.get().find((t) => t.id === tabId)?.compose?.attachments ?? []
    const insertImage = (src: string, alt: string, attachmentId: string) => {
      try {
        const chain = editor!.chain().focus()
        const placed = options.afterSelection
          ? chain.insertContentAt(editor!.state.selection.to, { type: ResizableImage.name, attrs: { src, alt } }).run()
          : chain.setImage({ src, alt }).run()
        if (placed) return
      } catch (err) {
        console.error('Failed to insert inline image:', err)
      }
      // Not in the body: keep it as an ordinary attachment, not an inline part
      // nothing refers to.
      update({
        attachments: attachmentsNow().map((a) => (a.id === attachmentId ? { ...a, inlineId: undefined } : a)),
      })
    }
    const taken = takeWithinAttachmentLimits(
      tabId,
      Array.from(files),
      attachmentsNow().reduce((bytes, attachment) => bytes + attachment.size, 0),
    )
    if (taken.length < files.length) {
      releaseStagedFiles(Array.from(files).filter((file) => !taken.includes(file)))
      reportUnattachedFiles()
    }
    // Every file is read and attached as soon as it can be; only placing the
    // inline images waits its turn, so they keep the order they came in.
    let placing: Promise<void> = Promise.resolve()
    for (const file of taken) {
      const ready = readAttachment(file).then(({ attachment }) => {
        if (!compose$.tabs.peek().some((t) => t.id === tabId && t.compose)) {
          // The composer closed while the file was on its way.
          releaseComposerFiles({ keys: attachment.key ? [attachment.key] : [] })
          throw new Error('composer closed')
        }
        const shouldInline = !!options.inline && attachment.mime.toLowerCase().startsWith('image/') && !!editor
        const next: ComposerAttachment = { ...attachment, inlineId: shouldInline ? createInlineId() : undefined }
        update({ attachments: [...attachmentsNow(), next] })
        settleAttachment(tabId, file)
        // The body shows the attachment's own file.
        return shouldInline ? { src: attachmentSrc(next), next } : null
      })
      // Reported when its turn comes below; until then a failure is not one
      // nobody handles. A file that never attached is settled here.
      ready.catch(() => settleAttachment(tabId, file))
      placing = placing
        .then(() => ready)
        .then((image) => {
          if (image) insertImage(image.src, image.next.filename, image.next.id)
        })
        .catch((err) => {
          // A folder, or a file that can't be read.
          console.error('Failed to attach file:', err)
          reportUnattachedFiles()
        })
    }
    session.pendingEdits.add(placing)
    void placing.finally(() => session.pendingEdits.delete(placing))
  }

  const addNativeClipboardImage = (image: NativeClipboardImage, options: { inline?: boolean } = {}) => {
    const shouldInline = !!options.inline && image.mime.toLowerCase().startsWith('image/') && !!editor
    const next: ComposerAttachment = {
      ...stagedAttachment({ ...image, name: image.filename }),
      inlineId: shouldInline ? createInlineId() : undefined,
    }
    update({
      attachments: [...(compose$.tabs.get().find((t) => t.id === tabId)?.compose?.attachments ?? []), next],
    })
    if (shouldInline)
      editor!
        .chain()
        .focus()
        .setImage({ src: attachmentSrc(next), alt: image.filename })
        .run()
  }

  const pickAttachmentFiles = async () => {
    try {
      const files = await pickStagedFiles(t('composer.actions.attachFiles'))
      if (files.length > 0) addFiles(files)
    } catch (error) {
      showToast(error instanceof Error ? error.message : t('chat.failedToChooseFiles'), 'error')
    }
  }

  const pickInlineImages = async () => {
    try {
      const files = await pickStagedFiles(t('composer.actions.insertInlineImages'), { images: true })
      if (files.length > 0) addFiles(files, { inline: true })
    } catch (error) {
      showToast(error instanceof Error ? error.message : t('chat.failedToChooseImages'), 'error')
    }
  }

  const handlePaste = (e: React.ClipboardEvent) => {
    const imageFiles = extractClipboardImages(e.clipboardData)
    if (imageFiles.length > 0) {
      e.preventDefault()
      lastImagePasteAtRef.current = Date.now()
      addFiles(imageFiles)
    } else if (needsClipboardImageFallback() && clipboardHasImageMarkup(e.clipboardData)) {
      e.preventDefault()
      pasteImageFromClipboard(Date.now(), { inline: false })
    }
  }

  // WebKitGTK often doesn't expose pasted images via the synchronous paste
  // event's clipboardData. Only Linux needs the asynchronous fallback: reading
  // the clipboard on macOS triggers WebKit's Paste permission prompt and can
  // swallow normal text/HTML pastes that happen to contain an image.
  const handleKeyDown = (e: React.KeyboardEvent) => {
    const isPaste = (e.ctrlKey || e.metaKey) && (e.key === 'v' || e.key === 'V')
    if (!isPaste || !needsClipboardImageFallback()) return

    pasteImageFromClipboard(Date.now(), { inline: !!draft?.rich })
  }

  const pasteImageFromClipboard = (pasteStartedAt: number, options: { inline: boolean }) => {
    void readClipboardImages()
      .then((images) => {
        if (lastImagePasteAtRef.current >= pasteStartedAt) return
        if (images.length === 0) {
          return readNativeClipboardImage().then((image) => {
            if (!image || lastImagePasteAtRef.current >= pasteStartedAt) return
            lastImagePasteAtRef.current = Date.now()
            addNativeClipboardImage(image, options)
          })
        }
        lastImagePasteAtRef.current = Date.now()
        addFiles(images, options)
      })
      .catch(() => {
        void readNativeClipboardImage()
          .then((image) => {
            if (!image || lastImagePasteAtRef.current >= pasteStartedAt) return
            lastImagePasteAtRef.current = Date.now()
            addNativeClipboardImage(image, options)
          })
          .catch(() => undefined)
      })
  }

  // End-to-end encryption: the key check for the recipients as typed. An
  // encrypted message never goes out while a recipient has no key.
  const encryptionKeys = useRecipientKeys(
    draft?.accountId ?? '',
    recipientAddresses(draft?.to ?? '', draft?.cc ?? '', draft?.bcc ?? ''),
    draft?.fromEmail,
  )
  const encryptionBlocked = encryptionBlocksSend(!!draft?.encrypt, encryptionKeys)
  const canSend = !sending && !!draft?.accountId && !!draft?.to.trim() && !encryptionBlocked

  const submit = async (sendAt?: number) => {
    if (!canSend || !draft) return
    setSending(true)
    setError('')
    const incomplete = incompleteRecipients(draft.to, draft.cc, draft.bcc, draft.replyTo)
    if (
      incomplete.length > 0 &&
      !(await confirmAction({
        title: t('composer.invalidRecipient.title'),
        message: t('composer.invalidRecipient.message', { addresses: incomplete.join(', ') }),
        confirmLabel: t('crypto.keyChange.sendAnyway'),
      }))
    ) {
      setSending(false)
      return
    }
    // A recipient's key changed since the last encrypted mail: ask first.
    if (
      draft.encrypt &&
      !(await confirmKeyChanges(draft.accountId, recipientAddresses(draft.to, draft.cc, draft.bcc)))
    ) {
      setSending(false)
      return
    }
    await stopSaving()
    // Re-read after the wait: the fields stay editable while a save drains, and
    // sending this render's copy would silently drop whatever was typed (or the
    // account picked) in the meantime.
    let current = latestDraft()
    if (!current) {
      setSending(false)
      return
    }
    const accountId = current.accountId
    const account = accounts$.peek().find((candidate) => candidate.id === accountId)
    if (!current.to.trim() || !isSendableAccount(account)) {
      session.savesStopped = false
      setError(
        !current.to.trim()
          ? t('composer.status.addRecipientBeforeSending')
          : t('composer.status.chooseAvailableAccount'),
      )
      setSending(false)
      return
    }
    let subject = current.subject.trim()
    if (
      !subject &&
      !(await confirmAction({
        title: t('threads.noSubject'),
        message: sendAt === undefined ? t('composer.noSubjectConfirm') : scheduled('noSubject'),
        confirmLabel: sendAt === undefined ? t('buttons.send') : scheduled('sendLater'),
      }))
    ) {
      session.savesStopped = false
      setSending(false)
      return
    }
    // The confirmation itself is another await while fields remain editable.
    // Re-read once more so confirming never sends stale recipients or content.
    current = latestDraft()
    const confirmedAccount = accounts$.peek().find((candidate) => candidate.id === current?.accountId)
    if (!current?.to.trim() || !isSendableAccount(confirmedAccount)) {
      session.savesStopped = false
      setError(
        !current?.to.trim()
          ? t('composer.status.addRecipientBeforeSending')
          : t('composer.status.chooseAvailableAccount'),
      )
      setSending(false)
      return
    }
    subject = current.subject.trim()
    try {
      let content = composedContent(current)
      let attachments = current.attachments
      if (current.rich) {
        const prepared = await prepareInlineImages(content, attachments)
        content = inlineRichStyles(prepared.html, { linkify: true })
        attachments = prepared.attachments
      }
      const sentPreview = `${LOCAL_SEND_PREFIX}${Date.now()}`
      const delivery = await sendComposed({
        ...(sendAt === undefined
          ? { sentPreview }
          : {
              schedule: { id: current.draftMessageId, sendAt, sourceDraftId: remoteDraftOf(current)?.draftMessageId },
            }),
        accountId: current.accountId,
        from: current.fromEmail,
        to: current.to.trim(),
        cc: current.cc.trim(),
        bcc: current.bcc.trim(),
        replyTo: current.replyTo.trim(),
        subject,
        rich: current.rich,
        content,
        inReplyTo: current.inReplyTo,
        references: current.references,
        forwards: current.forwards,
        attachments,
        encrypt: current.encrypt,
        decryptedInBody: current.decryptedInBody,
        sign: current.sign,
      })
      if (sendAt !== undefined) {
        releaseComposerFiles({ draft: current.draftMessageId })
        const remote = remoteDraftOf(current)
        if (remote) {
          if (standaloneCompose || threadWindowSession)
            await invoke(threadWindowSession ? 'threadWindow.discardDraft' : 'composer.discardDraft', {
              draft: remote,
            }).catch(console.error)
          else void discardSentDraft(remote)
        }
        showToast(scheduled('saved'))
        finishClosingMessageTab(tabId)
        return
      }
      // When this tab is a reply to the open conversation, drop the sent message
      // into the thread immediately so it shows without waiting for the next sync.
      const shown =
        !!tab?.threadId &&
        appendSentMessage({
          id: sentPreview,
          threadId: tab.threadId,
          accountId: current.accountId,
          from: current.fromEmail,
          to: current.to.trim(),
          cc: current.cc.trim(),
          bcc: current.bcc.trim(),
          subject,
          rich: current.rich,
          content,
          references: current.references,
          attachments,
          encrypt: current.decryptedInBody || current.encrypt,
        })
      // The preview, if any, holds the message's files now; the composer's own
      // hold goes, whatever happens to its server copy.
      releaseComposerFiles({ draft: current.draftMessageId, ...(shown ? {} : { sent: sentPreview }) })
      // The message is out, so the tab closes now rather than after the draft
      // cleanup: a slow Drafts server must not hold a delivered message on
      // "Sending". discardSentDraft takes the copy over before the tab lets go
      // of it, keeping it hidden — and out of the quick reply — until it's gone.
      const remote = remoteDraftOf(current)
      if (remote) {
        if (standaloneCompose || threadWindowSession)
          await invoke(threadWindowSession ? 'threadWindow.discardDraft' : 'composer.discardDraft', { draft: remote })
        else void discardSentDraft(remote)
      }
      if (!warnUndelivered(delivery)) showToast(t('chat.messageSent'))
      finishClosingMessageTab(tabId)
    } catch (err) {
      // The composer stays open on failure, so autosaving resumes with it.
      session.savesStopped = false
      setError(contextualErrorMessage(err, t('compose.toast.sendFailed')))
    } finally {
      setSending(false)
    }
  }

  return {
    tab,
    draft,
    editor,
    focusBody,
    autoFocusText: autoFocusTextRef.current,
    textRef,
    sending,
    closingWindow,
    error,
    saveStatus,
    saveError,
    canSend,
    encryptionKeys,
    update,
    toggleRich,
    signatureState,
    accountSignature,
    switchSignature,
    signatureOptions,
    selectedSignatureKey,
    selectSignature,
    expandQuote,
    removeQuote,
    removeAttachment,
    addFiles,
    pickAttachmentFiles,
    pickInlineImages,
    handlePaste,
    handleKeyDown,
    submit,
    closeKeepingDraft,
  }
}
