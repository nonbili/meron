import { useEffect, useRef } from 'react'
import { createPortal } from 'react-dom'
import { X } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { useEscapeKey } from '../../lib/useEscapeKey'
import type { ComposerAttachment } from '../../types'
import { composerAttachmentSrc } from './PendingAttachmentList'

export function AttachmentImagePreview({
  attachment,
  onClose,
}: {
  attachment: ComposerAttachment
  onClose: () => void
}) {
  const { t } = useTranslation()
  useEscapeKey(onClose)
  // The preview covers the composer, so it takes the focus: left in the draft,
  // the keys typed would go on editing (or sending) it unseen. Closed, it gives
  // the focus back to where the user was typing.
  const closeRef = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null
    closeRef.current?.focus()
    return () => {
      if (previous?.isConnected) previous.focus()
    }
  }, [])

  return createPortal(
    <div
      className="fixed inset-0 z-50 flex flex-col bg-black/90 backdrop-blur-sm select-none"
      onClick={onClose}
      // With the focus on the preview, a bare key would reach the app's
      // single-key shortcuts (on the window), archiving or deleting the thread
      // behind it. Commands with a modifier (Cmd/Ctrl+W closing the window) go
      // on, and Esc, which closes the preview, is taken before it gets here.
      // Tab stays on the Close button, the preview's only control: moved out to
      // the page behind, the focus would leave these keys unguarded.
      onKeyDown={(event) => {
        if (event.key === 'Tab') event.preventDefault()
        if (!event.ctrlKey && !event.metaKey && !event.altKey) event.stopPropagation()
      }}
      role="dialog"
      aria-modal="true"
    >
      <div className="flex shrink-0 items-center justify-between gap-3 px-4 py-3 text-white/90">
        <span className="min-w-0 truncate text-xs font-semibold">{attachment.filename}</span>
        <button
          ref={closeRef}
          type="button"
          onClick={(event) => {
            event.stopPropagation()
            onClose()
          }}
          className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full hover:bg-white/15 cursor-pointer transition-colors"
          title={t('common.close')}
        >
          <X size={20} />
        </button>
      </div>
      <div className="flex min-h-0 flex-1 items-center justify-center overflow-hidden px-4 pb-4">
        <img
          src={composerAttachmentSrc(attachment)}
          alt={attachment.filename}
          draggable={false}
          onClick={(event) => event.stopPropagation()}
          className="max-h-full max-w-full object-contain"
        />
      </div>
    </div>,
    document.body,
  )
}
