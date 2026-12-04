import { useConversationView } from './conversationView'
import { useEffect, useState } from 'react'
import { compose$ } from '../../states/composeState'
import { releaseComposerFiles } from '../../lib/composerMedia'
import type { ComposerAttachment } from '../../types'
import { AttachmentImagePreview } from '../composer/AttachmentImagePreview'
import { PendingAttachmentList } from '../composer/PendingAttachmentList'

// Preview deck of the quick-reply's pending attachments. Renders nothing empty.
export function QuickReplyAttachments({
  attachments,
  onRemoved,
}: {
  attachments: ComposerAttachment[]
  onRemoved?: () => void
}) {
  const [previewAttachment, setPreviewAttachment] = useState<ComposerAttachment | null>(null)
  const { active, scope } = useConversationView()
  useEffect(() => setPreviewAttachment(null), [active, scope])
  if (attachments.length === 0) return null

  return (
    <>
      <div className="flex flex-wrap gap-2 mb-1 p-1 bg-black/[0.02] dark:bg-white/[0.02] rounded-xl border border-border/10 max-h-40 overflow-y-auto select-none">
        <PendingAttachmentList
          attachments={attachments}
          onRemove={(id) => {
            const removed = attachments.find((att) => att.id === id)
            compose$.composerAttachments.set(attachments.filter((att) => att.id !== id))
            // Unless a saved draft still holds it.
            if (removed?.key) releaseComposerFiles({ keys: [removed.key] })
            onRemoved?.()
          }}
          onPreviewImage={setPreviewAttachment}
        />
      </div>
      {active && previewAttachment && (
        <AttachmentImagePreview attachment={previewAttachment} onClose={() => setPreviewAttachment(null)} />
      )}
    </>
  )
}
