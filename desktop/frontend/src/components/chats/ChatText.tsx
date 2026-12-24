import { Check, Copy } from 'lucide-react'
import { Fragment, useEffect, useRef, useState, type ReactNode } from 'react'
import type { ChatTextRun } from '../../generated/protocol'
import { useTranslation } from '../../lib/i18n'
import { findBareUrls } from '../../lib/linkify'
import { copyText, openExternal } from '../../lib/native'
import { useChatLabels } from './labels'

/** What a message may open: never a local file or a script. */
export const SAFE_LINK = /^(https?|mailto|tel):/i

function Link({ url, children }: { url: string; children: ReactNode }) {
  if (!SAFE_LINK.test(url)) return <>{children}</>
  return (
    <a
      href={url}
      // Its words may say something else.
      title={url}
      className="break-words text-accent underline underline-offset-2"
      onClick={(event) => {
        event.preventDefault()
        openExternal(url)
      }}
    >
      {children}
    </a>
  )
}

const MENTION = 'font-medium text-accent'

// What Telegram takes for somebody's name. It isn't part of an address.
const TELEGRAM_NAME = /(^|[^\p{L}\p{N}_@./])(@[a-z][a-z0-9_]{2,31})(?![\p{L}\p{N}_@])/giu

/** Text with the @names in it told apart: Telegram's say whom they mean by
 *  themselves, so nothing else in a message does. */
function withNames(text: string): ReactNode[] {
  const parts: ReactNode[] = []
  let at = 0
  for (const match of text.matchAll(TELEGRAM_NAME)) {
    const start = match.index + match[1].length
    parts.push(
      text.slice(at, start),
      <span key={`@${start}`} className={MENTION}>
        {match[2]}
      </span>,
    )
    at = start + match[2].length
  }
  parts.push(text.slice(at))
  return parts
}

/** Text with the addresses in it as links, for services that don't mark them. */
function withLinks(text: string, names: boolean): ReactNode {
  const plain = (from: number, to?: number) => {
    const part = text.slice(from, to)
    return names ? <Fragment key={`t${from}`}>{withNames(part)}</Fragment> : part
  }
  const parts: ReactNode[] = []
  let at = 0
  for (const { start, end, href } of findBareUrls(text)) {
    parts.push(
      plain(at, start),
      <Link key={start} url={href}>
        {text.slice(start, end)}
      </Link>,
    )
    at = end
  }
  parts.push(plain(at))
  return parts
}

/** What is hidden isn't there until it is uncovered: a link would open. */
function Spoiler({ text, children }: { text: string; children: ReactNode }) {
  const label = useChatLabels()
  const [shown, setShown] = useState(false)
  if (shown) return <span className="rounded bg-hover">{children}</span>
  return (
    <button
      type="button"
      aria-label={label('spoiler')}
      title={label('spoiler')}
      onClick={() => setShown(true)}
      className="cursor-pointer rounded bg-secondary/40 text-transparent select-none"
    >
      <span aria-hidden="true">{text}</span>
    </button>
  )
}

function CodeBlock({ text }: { text: string }) {
  const { t } = useTranslation()
  const [copied, setCopied] = useState(false)
  const reset = useRef<ReturnType<typeof setTimeout>>(undefined)
  useEffect(() => () => clearTimeout(reset.current), [])
  const copy = () =>
    void copyText(text)
      .then(() => {
        setCopied(true)
        clearTimeout(reset.current)
        reset.current = setTimeout(() => setCopied(false), 2000)
      })
      .catch(() => undefined)
  return (
    <span className="relative my-1 block">
      <code className="block overflow-x-auto rounded-lg bg-black/[0.05] py-1.5 pr-9 pl-2.5 font-mono text-[0.8125rem] whitespace-pre dark:bg-white/[0.07]">
        {text}
      </code>
      <button
        type="button"
        onClick={copy}
        aria-label={t('chat.copyCode')}
        title={t('chat.copyCode')}
        className="absolute top-1 right-1 flex h-6 w-6 cursor-pointer items-center justify-center rounded-md bg-raised text-secondary select-none hover:text-primary focus-visible:outline-2 focus-visible:outline-accent/50"
      >
        {copied ? <Check size={13} aria-hidden="true" /> : <Copy size={13} aria-hidden="true" />}
      </button>
    </span>
  )
}

function Run({ run, names }: { run: ChatTextRun; names: boolean }) {
  const has = (style: string) => run.styles.includes(style)
  if (has('pre') && !has('spoiler')) return <CodeBlock text={run.text} />
  let node: ReactNode = run.url ? (
    <Link url={run.url}>{run.text}</Link>
  ) : has('code') ? (
    <code className="rounded bg-black/[0.05] px-1 font-mono text-[0.8125rem] dark:bg-white/[0.07]">{run.text}</code>
  ) : (
    withLinks(run.text, names && !has('mention'))
  )
  if (has('bold')) node = <strong className="font-semibold">{node}</strong>
  if (has('italic')) node = <em>{node}</em>
  if (has('underline')) node = <u>{node}</u>
  if (has('strikethrough')) node = <s>{node}</s>
  if (has('mention')) node = <span className={MENTION}>{node}</span>
  if (has('quote')) node = <span className="border-l-2 border-accent/50 pl-2 text-secondary">{node}</span>
  if (has('spoiler')) node = <Spoiler text={run.text}>{node}</Spoiler>
  return node
}

export function ChatText({ service, runs }: { service: string; runs: ChatTextRun[] }) {
  return (
    <div dir="auto" className="text-sm leading-relaxed break-words whitespace-pre-wrap">
      {runs.map((run, index) => (
        <Run key={index} run={run} names={service === 'telegram'} />
      ))}
    </div>
  )
}
