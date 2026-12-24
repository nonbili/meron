import type { ChatLinkPreview, ChatMessage } from '../../generated/protocol'
import { openExternal } from '../../lib/native'
import { ChatMedia, isPicture } from './ChatMedia'
import { SAFE_LINK } from './ChatText'

function siteOf(url: string) {
  try {
    return new URL(url).hostname
  } catch {
    return ''
  }
}

/** What a link in a message leads to. */
export function ChatLinkCard({
  accountId,
  service,
  available,
  paused,
  message,
  preview,
}: {
  accountId: string
  service: string
  available: boolean
  paused: boolean
  message: ChatMessage
  preview: ChatLinkPreview
}) {
  const { url, site, title, description, picture } = preview
  if (!SAFE_LINK.test(url)) return null
  const host = siteOf(url)
  return (
    <div dir="auto" className="my-1.5 max-w-80 border-l-2 border-accent/60 pl-2.5 text-xs">
      <a
        href={url}
        title={url}
        className="block rounded focus-visible:outline-2 focus-visible:outline-accent/50"
        onClick={(event) => {
          event.preventDefault()
          openExternal(url)
        }}
      >
        {/* What the site is called can be the sender's word, so where it is comes first. */}
        <span className="block truncate font-semibold text-accent">
          {host}
          {site && site.toLowerCase() !== host && <span className="font-normal text-secondary"> · {site}</span>}
        </span>
        {title && <span className="line-clamp-2 font-semibold break-words">{title}</span>}
        {description && <span className="line-clamp-3 break-words text-secondary">{description}</span>}
      </a>
      {picture && isPicture(picture) && (
        <ChatMedia
          key={`${picture.id}:${picture.spoiler}`}
          accountId={accountId}
          service={service}
          available={available}
          paused={paused}
          messageId={message.id}
          index={message.media.length}
          media={picture}
        />
      )}
    </div>
  )
}
