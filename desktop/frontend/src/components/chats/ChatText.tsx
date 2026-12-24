import { useState, type ReactNode } from 'react'
import type { ChatTextRun } from '../../generated/protocol'
import { findBareUrls } from '../../lib/linkify'
import { openExternal } from '../../lib/native'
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

/** Text with the addresses in it as links, for services that don't mark them. */
function withLinks(text: string): ReactNode {
  const parts: ReactNode[] = []
  let at = 0
  for (const { start, end, href } of findBareUrls(text)) {
    parts.push(
      text.slice(at, start),
      <Link key={start} url={href}>
        {text.slice(start, end)}
      </Link>,
    )
    at = end
  }
  parts.push(text.slice(at))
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

function Run({ run }: { run: ChatTextRun }) {
  const has = (style: string) => run.styles.includes(style)
  if (has('pre') && !has('spoiler'))
    return (
      <code className="my-1 block overflow-x-auto rounded-lg bg-black/[0.05] px-2.5 py-1.5 font-mono text-[0.8125rem] whitespace-pre dark:bg-white/[0.07]">
        {run.text}
      </code>
    )
  let node: ReactNode = run.url ? (
    <Link url={run.url}>{run.text}</Link>
  ) : has('code') ? (
    <code className="rounded bg-black/[0.05] px-1 font-mono text-[0.8125rem] dark:bg-white/[0.07]">{run.text}</code>
  ) : (
    withLinks(run.text)
  )
  if (has('bold')) node = <strong className="font-semibold">{node}</strong>
  if (has('italic')) node = <em>{node}</em>
  if (has('underline')) node = <u>{node}</u>
  if (has('strikethrough')) node = <s>{node}</s>
  if (has('mention')) node = <span className="font-medium text-accent">{node}</span>
  if (has('quote')) node = <span className="border-l-2 border-accent/50 pl-2 text-secondary">{node}</span>
  if (has('spoiler')) node = <Spoiler text={run.text}>{node}</Spoiler>
  return node
}

export function ChatText({ runs }: { runs: ChatTextRun[] }) {
  return (
    <div dir="auto" className="text-sm leading-relaxed break-words whitespace-pre-wrap">
      {runs.map((run, index) => (
        <Run key={index} run={run} />
      ))}
    </div>
  )
}
