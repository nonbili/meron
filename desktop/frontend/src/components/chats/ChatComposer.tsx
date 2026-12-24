import { Paperclip, SendHorizontal, X } from 'lucide-react'
import { observable } from '@legendapp/state'
import { useValue } from '@legendapp/state/react'
import { useEffect, useRef, useState, type ClipboardEvent } from 'react'
import type { Chat, ChatMessage } from '../../generated/protocol'
import { chatCommand, chatKey, chats$, draftKey } from '../../states/chats'
import { addAttachments, attached$, attachToChat, detachFromChat } from '../../states/chatFiles'
import { showToast } from '../../states/ui'
import { errorMessage } from '../../lib/errors'
import { isMac } from '../../lib/shortcuts'
import { pickStagedFiles, stagedAttachment } from '../../lib/composerMedia'
import type { ComposerAttachment } from '../../types'
import { IconButton } from '../button/IconButton'
import { extractClipboardImages, readClipboardImages } from '../chat/quickReplyClipboard'
import { AttachmentImagePreview } from '../composer/AttachmentImagePreview'
import { needsClipboardImageFallback, readNativeClipboardImage } from '../composer/composerHelpers'
import { PendingAttachmentList } from '../composer/PendingAttachmentList'
import { maskedText, messageText } from './ChatBubble'
import { format, type Look, type TextChange } from './compose'
import { FormatMenu } from './FormatMenu'
import { useChatLabels } from './labels'
import { useMentions } from './useMentions'
import { useTyping } from './useTyping'

/** What the next message is about. */
export type Composing = { kind: 'reply' | 'edit'; message: ChatMessage } | null

/** Whom a name in the text means. */
type Mention = { text: string; id: string }

/** Unsent text by chat, for as long as the app runs, and the chats whose text
 *  is being sent: one can be left and opened again meanwhile. */
export const drafts$ = observable({
  text: {} as Record<string, string>,
  /** Whom the names in each mean. */
  mentions: {} as Record<string, Mention[]>,
  /** The message each is a reply to. */
  replies: {} as Record<string, ChatMessage>,
  sending: {} as Record<string, boolean>,
})

const NONE: ComposerAttachment[] = []
const LOOKS: Record<string, Look | undefined> = { b: 'bold', i: 'italic', 'shift+x': 'strikethrough' }

/** Mounted anew for each chat. */
export function ChatComposer({
  chat,
  thread,
  composing,
  onDone,
  onSent,
}: {
  chat: Chat
  /** The thread it writes to, or empty. */
  thread: string
  composing: Composing
  onDone: (done: NonNullable<Composing>) => void
  onSent: () => void
}) {
  const label = useChatLabels()
  const key = draftKey(chatKey(chat), thread)
  const input = useRef<HTMLTextAreaElement>(null)
  const mounted = useRef(false)
  const draft = useValue(() => drafts$.text[key].get() ?? '')
  const [edited, setEdited] = useState('')
  /** Those put in while changing a message. */
  const added = useRef<Mention[]>([])
  const busy = useValue(() => !!drafts$.sending[key].get())
  const editing = composing?.kind === 'edit' ? composing.message : null
  const text = editing ? edited : draft
  // Some messages can't be typed again with all their formatting: only their
  // words are changed then.
  const marked = !editing || !!editing.source || !messageText(editing)
  const quotes = useValue(() => chats$.accounts.get().find(({ id }) => id === chat.account_id)?.can_quote ?? false)
  const attached = useValue(() => attached$.files[key].get()) ?? NONE
  const reading = useValue(() => !!attached$.reading[key].get())
  const [preview, setPreview] = useState<ComposerAttachment | null>(null)
  const lastPaste = useRef(0)
  const canAttach = chat.can_send_files && !editing
  // An edit leaves them for the next message.
  const files = editing ? NONE : attached
  const ready = (!!text.trim() || files.length > 0) && !busy && (!!editing || !reading)

  const typing = useTyping(chat)
  const change = (value: string) => {
    // A name that was taken out again doesn't mean anybody when typed later.
    const named = (all: Mention[]) => all.filter((mention) => value.includes(mention.text))
    if (editing) {
      added.current = named(added.current)
      return setEdited(value)
    }
    typing.typed(value)
    const known = drafts$.mentions[key].peek()
    if (known) drafts$.mentions[key].set(named(known))
    if (value) drafts$.text[key].set(value)
    else drafts$.text[key].delete()
  }

  /** Change a part of the text so that it can be undone like typing. */
  const put = ({ start, end, text: words, select }: TextChange) => {
    const element = input.current
    if (!element || busy) return
    element.focus()
    element.setSelectionRange(start, end)
    const command = words ? 'insertText' : 'delete'
    if ((start !== end || words) && !document.execCommand?.(command, false, words)) {
      element.setRangeText(words, start, end, 'end')
      change(element.value)
    }
    // Once the new text is shown, unless more was typed by then.
    const changed = element.value
    requestAnimationFrame(() => {
      if (element.value === changed) element.setSelectionRange(...select)
    })
  }

  const mentions = useMentions(chat, (start, end, member) => {
    if (member.id) {
      const mention = { text: member.text, id: member.id }
      const others = (all: Mention[] = []) => [...all.filter(({ text }) => text !== mention.text), mention]
      if (editing) added.current = others(added.current)
      else drafts$.mentions[key].set(others)
    }
    const caret = start + member.text.length + 1
    put({ start, end, text: `${member.text} `, select: [caret, caret] })
  })

  const look = (look: Look) => {
    const element = input.current
    if (element) put(format(element.value, element.selectionStart, element.selectionEnd, look))
  }

  useEffect(() => {
    mentions.close()
    added.current = []
    if (composing?.kind === 'edit') setEdited(composing.message.source || messageText(composing.message))
    // Not when a reply ends by itself: the user may be typing elsewhere.
    if (composing || !mounted.current) input.current?.focus()
    mounted.current = true
  }, [composing?.kind, composing?.message.id])

  // As tall as its text, up to a point.
  useEffect(() => {
    const element = input.current
    if (!element) return
    element.style.height = 'auto'
    element.style.height = `${Math.min(element.scrollHeight, 200)}px`
  }, [text])

  const submit = async () => {
    if (!ready) return
    mentions.close()
    typing.stop()
    drafts$.sending[key].set(true)
    const account = { account_id: chat.account_id }
    const done = editing
      ? await chatCommand('chat.edit', {
          ...account,
          message_id: editing.id,
          text,
          markup: marked,
          mentions: added.current.filter((mention) => text.includes(mention.text)),
        })
      : await chatCommand('chat.send', {
          ...account,
          chat_id: chat.id,
          text,
          markup: true,
          mentions: (drafts$.mentions[key].peek() ?? []).filter((mention) => text.includes(mention.text)),
          reply_to: composing?.message.id ?? 0,
          ...(thread && { thread }),
          files: files.map(({ key, filename, mime, width = 0, height = 0 }) => ({
            key,
            name: filename,
            mime,
            width,
            height,
          })),
        })
    drafts$.sending[key].delete()
    if (!done) return
    if (!editing) {
      change('')
      drafts$.mentions[key].delete()
      // Any added meanwhile stay.
      attached$.files[key].set((now) => (now ?? []).filter((file) => !files.includes(file)))
      onSent()
    }
    if (composing) onDone(composing)
    input.current?.focus()
  }

  const pick = async () => {
    try {
      attachToChat(key, await pickStagedFiles(label('attach')))
    } catch (error) {
      showToast(errorMessage(error, ''), 'error')
    }
    input.current?.focus()
  }

  const paste = (event: ClipboardEvent<HTMLTextAreaElement>) => {
    const images = extractClipboardImages(event.clipboardData)
    if (!canAttach || !images.length) return
    event.preventDefault()
    lastPaste.current = Date.now()
    attachToChat(key, images)
  }

  // WebKitGTK often leaves a picture out of the paste itself.
  const pasteElsewhere = async () => {
    const started = Date.now()
    const images = await readClipboardImages().catch(() => [])
    const native = images.length ? null : await readNativeClipboardImage().catch(() => null)
    if (lastPaste.current >= started) return
    if (images.length) attachToChat(key, images)
    else if (native) addAttachments(key, [stagedAttachment({ ...native, name: native.filename })])
  }

  if (!chat.can_send)
    return (
      <p className="shrink-0 border-t border-border/60 px-4 py-3 text-center text-xs text-secondary">
        {label('readOnly')}
      </p>
    )

  return (
    <div className="shrink-0 border-t border-border/60 px-4 py-3">
      {composing && (
        <div className="mb-2 flex items-center gap-2 border-l-2 border-accent pl-2 text-xs">
          <span className="min-w-0 flex-1">
            <span className="block truncate font-semibold">
              {editing
                ? label('editing')
                : label('replyingTo', {
                    name: composing.message.outgoing ? label('you') : composing.message.sender_name || label('unknown'),
                  })}
            </span>
            <span className="block truncate text-secondary">{maskedText(composing.message)}</span>
          </span>
          <IconButton
            icon={X}
            size="sm"
            label={label('cancel')}
            onClick={() => {
              onDone(composing)
              input.current?.focus()
            }}
          />
        </div>
      )}
      {files.length > 0 && (
        <div className="mb-2 flex max-h-40 flex-wrap gap-2 overflow-y-auto">
          <PendingAttachmentList
            attachments={files}
            onRemove={(id) => !busy && detachFromChat(key, id)}
            onPreviewImage={setPreview}
          />
        </div>
      )}
      {preview && <AttachmentImagePreview attachment={preview} onClose={() => setPreview(null)} />}
      <div className="relative flex items-end gap-2">
        {mentions.list}
        {canAttach && (
          <IconButton icon={Paperclip} label={label('attach')} disabled={busy} onClick={() => void pick()} />
        )}
        {marked && <FormatMenu blocks={quotes} disabled={busy} onPick={look} />}
        <textarea
          ref={input}
          rows={1}
          dir="auto"
          value={text}
          readOnly={busy}
          placeholder={label('placeholder')}
          aria-label={label('placeholder')}
          onChange={(event) => {
            change(event.target.value)
            mentions.look(event.target.value, event.target.selectionStart)
          }}
          onSelect={({ currentTarget: { selectionStart, selectionEnd } }) =>
            mentions.moved(selectionStart, selectionEnd)
          }
          onBlur={mentions.close}
          onPaste={paste}
          onKeyDown={(event) => {
            // An input method still composing keeps its keys; WebKit reports that as keyCode 229.
            if (event.nativeEvent.isComposing || event.keyCode === 229) return
            if (mentions.onKey(event)) return
            const mod = (isMac ? event.metaKey : event.ctrlKey) && !event.altKey
            const shortcut = mod && marked && LOOKS[`${event.shiftKey ? 'shift+' : ''}${event.key.toLowerCase()}`]
            if (shortcut) {
              event.preventDefault()
              event.stopPropagation()
              look(shortcut)
            } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'v') {
              if (canAttach && needsClipboardImageFallback()) void pasteElsewhere()
            } else if (event.key === 'Enter' && !event.shiftKey && !event.altKey) {
              event.preventDefault()
              void submit()
            } else if (event.key === 'Escape' && composing) {
              event.preventDefault()
              event.stopPropagation()
              onDone(composing)
            }
          }}
          className="max-h-[200px] min-w-0 flex-1 resize-none rounded-xl border border-border bg-chats px-3.5 py-2 text-sm text-primary placeholder-secondary outline-none focus:border-accent"
        />
        <IconButton
          icon={SendHorizontal}
          variant="accent"
          label={label(editing ? 'save' : 'send')}
          disabled={!ready}
          onClick={() => void submit()}
        />
      </div>
    </div>
  )
}
