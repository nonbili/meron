import { useCallback, useEffect, useRef, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { compose$ } from '../../states/composeState'
import {
  cancelQuickReplyDraftSave,
  discardQuickReplyDraftIfEmpty,
  isQuickReplyBlank,
  quickReplyCaretOffset,
  quickReplyScope,
  saveQuickReplyDraft,
  saveQuickReplyDraftNow,
  scheduleQuickReplyDraftSave,
  waitForQuickReplyRead,
} from '../../states/quickReply'
import { sendReply } from '../../states/quickReplySend'
import { confirmKeyChanges } from '../../states/crypto'
import { quickReplyEncrypts, quickReplyRecipients, quickReplyTarget } from '../../states/composeReply'
import { recipientAddresses } from '../crypto/EncryptToggle'
import { showToast, ui$ } from '../../states/ui'
import { kanban$, kanbanThreadTabOnScreen } from '../../states/kanban'
import { closeConversationToCard } from '../kanban/closeConversationToCard'
import {
  readAttachment,
  reportUnattachedFiles,
  settleAttachment,
  takeWithinAttachmentLimits,
} from '../../lib/attachFiles'
import { settings$, isSendKey } from '../../states/settings'
import type { ComposerAttachment } from '../../types'
import {
  attachableMime,
  pickStagedFiles,
  releaseComposerFiles,
  releaseStagedFiles,
  stagedAttachment,
  withStagedImageSize,
  type AttachableFile,
} from '../../lib/composerMedia'
import { needsClipboardImageFallback } from '../composer/composerHelpers'
import {
  extractClipboardImages,
  logComposerPaste,
  readClipboardImages,
  readNativeClipboardImage,
  type NativeClipboardImage,
} from './quickReplyClipboard'

const QUICK_REPLY_MAX_VISIBLE_LINES = 12
const QUICK_REPLY_LINE_HEIGHT_PX = 20
const QUICK_REPLY_VERTICAL_PADDING_PX = 14
const QUICK_REPLY_MAX_HEIGHT_PX =
  QUICK_REPLY_MAX_VISIBLE_LINES * QUICK_REPLY_LINE_HEIGHT_PX + QUICK_REPLY_VERTICAL_PADDING_PX

function sameAttachmentContent(left: readonly ComposerAttachment[], right: readonly ComposerAttachment[]): boolean {
  return (
    left.length === right.length &&
    left.every(
      (attachment, index) =>
        attachment.id === right[index].id &&
        attachment.filename === right[index].filename &&
        attachment.mime === right[index].mime &&
        attachment.size === right[index].size &&
        attachment.key === right[index].key &&
        attachment.data === right[index].data &&
        attachment.inlineId === right[index].inlineId,
    )
  )
}

function attachmentSnapshot(attachments: readonly ComposerAttachment[]): ComposerAttachment[] {
  return attachments.map((attachment) => ({ ...attachment }))
}

function appendQuickReplyAttachment(attachment: ComposerAttachment) {
  compose$.composerAttachments.set((attachments) => [...attachments, attachment])
  if (ui$.selectedThread.peek()) scheduleQuickReplyDraftSave()
}

/** Gives an image in the reply its pixel size once it is read: the quick
 *  reply sends every image inline, sized from it. */
async function fillImageSize(attachment: ComposerAttachment) {
  const sized = await withStagedImageSize(attachment)
  if (sized === attachment) return
  compose$.composerAttachments.set((attachments) =>
    attachments.map((a) => (a.id === attachment.id ? { ...a, width: sized.width, height: sized.height } : a)),
  )
}

/** Adds files to the chat reply as attachments: from the file picker, a pasted
 *  image, or files dropped onto the conversation (MessagePane). Reading a file
 *  takes a moment; one read after the reader moved to another conversation is
 *  left out, not attached to that conversation's reply. So is what goes over
 *  the size limits. The reader is told. */
export function addQuickReplyAttachments(files: ArrayLike<AttachableFile>) {
  const scope = quickReplyScope
  logComposerPaste(
    'adding attachments',
    Array.from(files).map((file) => ({
      name: file.name,
      type: attachableMime(file),
      size: file.size,
    })),
  )
  const attached = compose$.composerAttachments.peek().reduce((bytes, attachment) => bytes + attachment.size, 0)
  const key = `reply:${scope}`
  const taken = takeWithinAttachmentLimits(key, Array.from(files), attached)
  if (taken.length < files.length) {
    releaseStagedFiles(Array.from(files).filter((file) => !taken.includes(file)))
    reportUnattachedFiles()
  }
  for (const file of taken) {
    readAttachment(file)
      .then(({ attachment }) => {
        if (quickReplyScope !== scope) {
          releaseComposerFiles({ keys: attachment.key ? [attachment.key] : [] })
          return reportUnattachedFiles()
        }
        // In the reply at once, so a send right now takes it along; its pixel
        // size, for sizing it in the message, follows.
        appendQuickReplyAttachment(attachment)
        void fillImageSize(attachment)
      }, reportUnattachedFiles)
      .finally(() => settleAttachment(key, file))
  }
}

// State and behaviour for the quick-reply box: per-thread draft hydration and
// autosave, attachment handling (file picker + sync/async/native paste), the
// auto-growing textarea, the reply-focus shortcut and send. The component renders
// the returned values.
export function useQuickReply() {
  const { t } = useTranslation()
  const composer = useValue(compose$.composer)
  const composerAttachments = useValue(compose$.composerAttachments)
  const sendShortcut = useValue(settings$.sendShortcut)
  const selectedThreadId = useValue(ui$.selectedThread)
  // The box's text scales with both text size settings; its height follows.
  const fontScale = useValue(settings$.fontScale)
  const messageFontScale = useValue(settings$.messageFontScale)

  const textareaRef = useRef<HTMLTextAreaElement | null>(null)
  const replyFocus = useValue(ui$.replyFocus)
  const lastImagePasteAtRef = useRef(0)
  const lastHydratedThreadRef = useRef('')
  const suppressNextDraftSaveRef = useRef(false)
  const previousAttachmentsRef = useRef(attachmentSnapshot(composerAttachments))
  const [sendingReply, setSendingReply] = useState(false)

  // Sends the reply, or schedules it for `sendAt` (epoch seconds).
  const handleSendReply = useCallback(
    async (sendAt?: number) => {
      if (sendingReply) return
      setSendingReply(true)
      try {
        // A recipient's key changed since the last encrypted mail: ask first,
        // before the send claims the box's draft.
        const scope = quickReplyScope
        const pending = waitForQuickReplyRead()
        if (pending) await pending
        while (scope === quickReplyScope) {
          const target = quickReplyTarget()
          if (!target || !quickReplyEncrypts()) {
            await sendReply(sendAt)
            break
          }
          const { to, cc, bcc } = quickReplyRecipients()
          if (!(await confirmKeyChanges(target.account_id, recipientAddresses(to, cc, bcc)))) break
          if (scope !== quickReplyScope) break
          const current = quickReplyRecipients()
          if (
            quickReplyTarget()?.account_id === target.account_id &&
            current.to === to &&
            current.cc === cc &&
            current.bcc === bcc
          ) {
            await sendReply(sendAt)
            break
          }
        }
      } finally {
        setSendingReply(false)
      }
    },
    [sendingReply],
  )

  useEffect(() => {
    const textarea = textareaRef.current
    if (!textarea) return
    textarea.style.height = 'auto'
    textarea.style.height = `${Math.min(textarea.scrollHeight, QUICK_REPLY_MAX_HEIGHT_PX)}px`
  }, [composer, fontScale, messageFontScale])

  // Focus the box when the "r" shortcut fires (ignore the initial 0 value),
  // with the caret at the end of the text.
  useEffect(() => {
    if (replyFocus === 0) return
    const textarea = textareaRef.current
    textarea?.focus()
    const caret = quickReplyCaretOffset()
    textarea?.setSelectionRange(caret, caret)
  }, [replyFocus])

  // Thread changes reset the box in state. Ignore the reset and any draft
  // already hydrated for the incoming thread in this effect flush.
  useEffect(() => {
    if (lastHydratedThreadRef.current === selectedThreadId) return
    lastHydratedThreadRef.current = selectedThreadId
    previousAttachmentsRef.current = attachmentSnapshot(compose$.composerAttachments.peek())
    suppressNextDraftSaveRef.current = true
    queueMicrotask(() => {
      if (lastHydratedThreadRef.current === selectedThreadId) suppressNextDraftSaveRef.current = false
    })
  }, [selectedThreadId])

  // Save or discard the current quick reply after text changes. Keyed on
  // `composer` only (not `selectedThreadId`), and scheduled against
  // `lastHydratedThreadRef.current`, so thread-switch resets do not autosave.
  useEffect(() => {
    const owner = lastHydratedThreadRef.current
    if (!owner) return
    if (suppressNextDraftSaveRef.current) {
      suppressNextDraftSaveRef.current = false
      return
    }
    if (isQuickReplyBlank()) {
      cancelQuickReplyDraftSave()
      void discardQuickReplyDraftIfEmpty()
    } else {
      scheduleQuickReplyDraftSave()
    }
  }, [composer])

  // Encryption switched on after the reply was autosaved: save it again, so
  // the plain copy on the server is replaced by an encrypted one. Not for a
  // draft restored from an encrypted copy (`draft`), which is encrypted there.
  const encryptChoice = useValue(compose$.quickReplyEncrypt)
  const previousEncryptChoiceRef = useRef(encryptChoice)
  useEffect(() => {
    if (previousEncryptChoiceRef.current === encryptChoice) return
    previousEncryptChoiceRef.current = encryptChoice
    if (!encryptChoice?.on || encryptChoice.draft) return
    if (!lastHydratedThreadRef.current || isQuickReplyBlank()) return
    scheduleQuickReplyDraftSave()
  }, [encryptChoice])

  // Attachments are a discrete action rather than a keystroke stream, so save
  // (or discard, if that was the last thing keeping the draft non-empty)
  // immediately instead of waiting out the debounce.
  useEffect(() => {
    if (sameAttachmentContent(previousAttachmentsRef.current, composerAttachments)) return
    previousAttachmentsRef.current = attachmentSnapshot(composerAttachments)
    const owner = lastHydratedThreadRef.current
    if (!owner) return
    cancelQuickReplyDraftSave()
    if (isQuickReplyBlank()) {
      void discardQuickReplyDraftIfEmpty()
    } else {
      void saveQuickReplyDraft()
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [composerAttachments])

  const addAttachmentFiles = addQuickReplyAttachments

  const pickAttachmentFiles = async () => {
    try {
      const scope = quickReplyScope
      const files = await pickStagedFiles(t('composer.actions.attachFiles'))
      if (files.length === 0) return
      if (scope !== quickReplyScope) {
        releaseStagedFiles(files)
        return reportUnattachedFiles()
      }
      addAttachmentFiles(files)
    } catch (error) {
      showToast(error instanceof Error ? error.message : t('chat.failedToChooseFiles'), 'error')
    }
  }

  const addNativeClipboardImage = (image: NativeClipboardImage) => {
    const key = `reply:${quickReplyScope}`
    const attached = compose$.composerAttachments.peek().reduce((bytes, attachment) => bytes + attachment.size, 0)
    if (takeWithinAttachmentLimits(key, [image], attached).length === 0) {
      releaseComposerFiles({ keys: [image.key] })
      return reportUnattachedFiles()
    }
    settleAttachment(key, image)
    // In the reply at once, so a send right now takes it along; its pixel
    // size, for sizing it in the message, follows.
    const attachment = stagedAttachment({ ...image, name: image.filename })
    appendQuickReplyAttachment(attachment)
    void fillImageSize(attachment)
  }

  const handleComposerPaste = (e: React.ClipboardEvent) => {
    logComposerPaste('paste event fired')
    const images = extractClipboardImages(e.clipboardData)
    if (images.length > 0) {
      e.preventDefault()
      lastImagePasteAtRef.current = Date.now()
      addAttachmentFiles(images)
    }
    logComposerPaste('paste event image count', images.length)
  }

  // WebKitGTK frequently leaves the synchronous paste event without image
  // data. Fall back to the async Clipboard API on Ctrl/Cmd+V only on Linux.
  const handleComposerKeyDown = async (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (isSendKey(e, sendShortcut)) {
      e.preventDefault()
      void handleSendReply()
      return
    }
    if (isPaneEscape(e)) {
      // Esc closes the kanban conversation from the box, as it does from
      // anywhere else in the pane (AppHotkeys stands down while typing). The
      // reply is kept: the pending autosave runs now, before closing clears it.
      e.preventDefault()
      // Close only what Esc was pressed in: a tab picked meanwhile is the
      // user's next conversation, not this one.
      const paneThreadId = kanban$.paneThreadId.peek()
      const activeTab = compose$.activeTab.peek()
      await saveQuickReplyDraftNow()
      if (kanban$.paneThreadId.peek() === paneThreadId && compose$.activeTab.peek() === activeTab) {
        closeConversationToCard()
      }
      return
    }
    const isPaste = (e.ctrlKey || e.metaKey) && (e.key === 'v' || e.key === 'V')
    if (isPaste) {
      logComposerPaste('paste shortcut keydown', {
        key: e.key,
        ctrlKey: e.ctrlKey,
        metaKey: e.metaKey,
        target: e.currentTarget.tagName,
      })
    }
    if (!isPaste || !needsClipboardImageFallback()) return

    const scope = quickReplyScope
    const pasteStartedAt = Date.now()
    void readClipboardImages()
      .then((images) => {
        if (scope !== quickReplyScope || lastImagePasteAtRef.current >= pasteStartedAt) return
        logComposerPaste('async clipboard image count', images.length)
        if (images.length === 0) {
          return readNativeClipboardImage().then((image) => {
            if (!image || scope !== quickReplyScope || lastImagePasteAtRef.current >= pasteStartedAt) return
            lastImagePasteAtRef.current = Date.now()
            addNativeClipboardImage(image)
          })
        }
        lastImagePasteAtRef.current = Date.now()
        addAttachmentFiles(images)
      })
      .catch((error) => {
        logComposerPaste('async clipboard read failed', error)
        if (scope !== quickReplyScope) return
        void readNativeClipboardImage()
          .then((image) => {
            if (!image || scope !== quickReplyScope || lastImagePasteAtRef.current >= pasteStartedAt) return
            lastImagePasteAtRef.current = Date.now()
            addNativeClipboardImage(image)
          })
          .catch((nativeError) => {
            logComposerPaste('native clipboard read failed', nativeError)
          })
      })
  }

  return {
    composer,
    composerAttachments,
    sendShortcut,
    sendingReply,
    textareaRef,
    handleSendReply,
    pickAttachmentFiles,
    handleComposerPaste,
    handleComposerKeyDown,
  }
}

// A bare Esc in the box while a kanban board shows a card's conversation, in
// Current or kept in a tab of its own. With another tab in front the pane
// belongs to that tab, which Esc doesn't close.
function isPaneEscape(e: React.KeyboardEvent<HTMLTextAreaElement>): boolean {
  if (e.key !== 'Escape' || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return false
  // An Esc that ends an IME composition belongs to the IME.
  if (e.nativeEvent.isComposing || e.keyCode === 229) return false
  if (!kanban$.activeBoardId.peek()) return false
  return Boolean(kanbanThreadTabOnScreen() || (kanban$.paneThreadId.peek() && !compose$.activeTab.peek()))
}
