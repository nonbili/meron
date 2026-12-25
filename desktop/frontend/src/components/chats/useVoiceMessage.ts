import { useEffect, useRef, useState } from 'react'
import type { Chat } from '../../generated/protocol'
import { stagedAttachment, uploadComposerFile } from '../../lib/composerMedia'
import { errorMessage } from '../../lib/errors'
import { useTranslation } from '../../lib/i18n'
import { canRecordVoice, recordVoice, type VoiceRecording } from '../../lib/voiceRecorder'
import { drafts$, keepDraft } from '../../states/chatDrafts'
import { addAttachments, sentFile } from '../../states/chatFiles'
import { chatCommand, chatKey, draftKey } from '../../states/chats'
import { showToast } from '../../states/ui'
import type { Composing } from './ChatComposer'

/** Recording a voice message, which goes as a message of its own. One that isn't
 *  sent waits among the attachments, as when the chat is left meanwhile. */
export function useVoiceMessage({
  chat,
  thread,
  composing,
  onDone,
  onSent,
}: {
  chat: Chat
  thread: string
  composing: Composing
  onDone: (done: NonNullable<Composing>) => void
  onSent: () => void
}) {
  const { t } = useTranslation()
  const key = draftKey(chatKey(chat), thread)
  const [recording, setRecording] = useState<VoiceRecording | null>(null)
  const current = useRef<VoiceRecording | null>(null)
  const starting = useRef(false)
  const left = useRef(false)
  const allowed = useRef(chat.can_send)
  allowed.current = chat.can_send
  // A message that is being changed stays so meanwhile.
  const reply = composing?.kind === 'reply' ? composing : null

  /** Takes it, so that it is dealt with once. */
  const take = () => {
    const taken = current.current
    current.current = null
    if (!left.current) setRecording(null)
    return taken
  }

  const finish = async (send: boolean) => {
    const taken = take()
    if (!taken) return
    if (send) drafts$.sending[key].set(true)
    try {
      const { file, durationMs } = await taken.stop()
      const staged = await uploadComposerFile(file)
      const attachment = { ...stagedAttachment(staged), mime: file.type, voiceMs: durationMs }
      if (!send) return addAttachments(key, [attachment])
      const sent = await chatCommand('chat.send', {
        account_id: chat.account_id,
        chat_id: chat.id,
        text: '',
        markup: true,
        mentions: [],
        reply_to: reply?.message.id ?? 0,
        ...(thread && { thread }),
        files: [sentFile(attachment)],
      })
      // To be tried again.
      if (!sent) return addAttachments(key, [attachment])
      if (reply) onDone(reply)
      // The core forgets a draft with each message. This one is still being written.
      if (drafts$.text[key].peek()) keepDraft(key)
      if (!left.current) onSent()
    } catch (error) {
      showToast(errorMessage(error, t('composer.voiceNote.failed')), 'error')
    } finally {
      if (send) drafts$.sending[key].delete()
    }
  }

  const start = async () => {
    if (starting.current || current.current) return
    starting.current = true
    // Or it would be heard in the message.
    document.querySelectorAll<HTMLMediaElement>('audio, video').forEach((playing) => playing.pause())
    try {
      const begun = await recordVoice(() => void finish(false))
      if (left.current || !allowed.current) return begun.cancel()
      current.current = begun
      setRecording(begun)
    } catch (error) {
      const refused = error instanceof DOMException && error.name === 'NotAllowedError'
      showToast(t(refused ? 'composer.voiceNote.denied' : 'composer.voiceNote.failed'), 'error')
    } finally {
      starting.current = false
    }
  }

  const leave = useRef(finish)
  leave.current = finish
  useEffect(() => {
    left.current = false
    return () => {
      left.current = true
      void leave.current(false)
    }
  }, [])

  // There is nothing to end it with any more.
  useEffect(() => {
    if (!chat.can_send) void leave.current(false)
  }, [chat.can_send])

  return {
    available: canRecordVoice(),
    recording,
    start,
    send: () => finish(true),
    discard: () => take()?.cancel(),
  }
}
