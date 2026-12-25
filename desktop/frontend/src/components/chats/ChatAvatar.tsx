import { Bookmark, NotebookPen, type LucideIcon } from 'lucide-react'
import type { Chat } from '../../generated/protocol'
import { mediaUrl } from '../../lib/composerMedia'
import { Avatar } from '../avatar/Avatar'

const TO_SELF: Record<string, LucideIcon> = { signal: NotebookPen, telegram: Bookmark }

/** The picture of a chat. The one with oneself has an icon, as in the
 *  service's own app: one's own picture there would look like a person. */
export function ChatAvatar({
  chat,
  service,
  title,
  size,
}: {
  chat: Chat | undefined
  service: string
  title: string
  size: number
}) {
  const Own = chat?.to_self ? TO_SELF[service] : undefined
  return (
    <Avatar
      // Its picture may be known before it is known to be that chat.
      key={Own ? 'own' : 'picture'}
      name={title}
      src={!Own && chat?.avatar ? mediaUrl(chat.avatar) : undefined}
      size={size}
      fallback={Own && <Own size={Math.round(size * 0.5)} />}
    />
  )
}
