import { Check, Copy } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from '../../lib/i18n'
import { copyText, openExternal } from '../../lib/native'
import { IconButton } from '../button/IconButton'
import { LinkifiedText } from '../field/LinkifiedText'

// A location is often just a meeting link: open it, or copy it. A place with
// a link beside it keeps its text, the link clickable.
export function EventLocation({ location }: { location: string }) {
  const { t } = useTranslation()
  const [copied, setCopied] = useState(false)
  if (!/^https?:\/\/\S+$/.test(location.trim())) {
    return (
      <span className="min-w-0 break-words">
        <LinkifiedText text={location} />
      </span>
    )
  }
  const url = location.trim()
  const copy = async () => {
    await copyText(url).catch(() => undefined)
    setCopied(true)
    setTimeout(() => setCopied(false), 1500)
  }
  return (
    <span className="-my-1 flex min-w-0 items-center gap-1">
      <a
        href={url}
        className="min-w-0 truncate text-accent hover:underline"
        title={url}
        onClick={(event) => {
          event.preventDefault()
          openExternal(url)
        }}
      >
        {url}
      </a>
      <IconButton
        icon={copied ? Check : Copy}
        iconSize={12}
        label={copied ? t('common.copied') : t('chat.actions.copyLinkAddress')}
        size="sm"
        onClick={() => void copy()}
      />
    </span>
  )
}
