import { Trash2 } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from '../../lib/i18n'
import { IconButton } from '../button/IconButton'
import { SendButton } from '../chat/ComposerBox'
import { useChatLabels } from './labels'

function time(ms: number) {
  const seconds = Math.max(0, Math.floor(ms / 1000))
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

/** In place of the composer's buttons while a voice message is recorded. */
export function VoiceStrip({
  startedAt,
  onDiscard,
  onSend,
}: {
  startedAt: number
  onDiscard: () => void
  onSend: () => void
}) {
  const { t } = useTranslation()
  const label = useChatLabels()
  const strip = useRef<HTMLDivElement>(null)
  const [now, setNow] = useState(Date.now)
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 200)
    return () => clearInterval(timer)
  }, [])
  // The button that had the focus is gone. Enter sends, as it does a text.
  useEffect(() => {
    strip.current?.focus()
  }, [])
  return (
    <div
      ref={strip}
      role="group"
      aria-label={t('composer.voiceNote.recording')}
      tabIndex={-1}
      onKeyDown={(event) => {
        // The buttons have keys of their own.
        if (event.target !== event.currentTarget) return
        if (event.key === 'Enter') onSend()
        else if (event.key === 'Escape') onDiscard()
        else return
        event.preventDefault()
        event.stopPropagation()
      }}
      className="-mb-1 flex h-8 w-full min-w-0 items-center gap-1 outline-none"
    >
      <span aria-hidden="true" className="mx-2 h-2.5 w-2.5 shrink-0 animate-pulse rounded-full bg-rose-500" />
      <span className="flex-1 text-xs tabular-nums">{time(now - startedAt)}</span>
      <IconButton icon={Trash2} iconSize={16} label={t('composer.voiceNote.discard')} onClick={onDiscard} />
      <SendButton label={label('send')} sending={false} disabled={false} onClick={onSend} />
    </div>
  )
}
