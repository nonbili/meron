import { useValue } from '@legendapp/state/react'
import { ArrowLeft, Clock, Paperclip, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import type { CSSProperties, PointerEventHandler } from 'react'
import { invoke } from '../../lib/bridge'
import { useTranslation } from '../../lib/i18n'
import { accountLabel } from '../../lib/kanbanData'
import { useNarrowWindow } from '../../lib/useNarrowWindow'
import { clsx } from '../../lib/utils'
import { accounts$ } from '../../states/accounts'
import {
  needsAttention,
  pollScheduled,
  scheduledView$,
  type ScheduledContent,
  type ScheduledMessage,
} from '../../states/scheduled'
import { confirmAction, showToast, ui$ } from '../../states/ui'
import { IconButton } from '../button/IconButton'
import { HtmlMessageView } from '../chat/HtmlMessageView'
import { useScheduledTranslation } from './labels'
import { SendTimeDialog } from './SendTimeDialog'

const dateFormat = () => new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' })

/** A queued message waiting out a retry reads as its own state. */
function statusOf(item: ScheduledMessage) {
  return item.status === 'queued' && item.retry_at ? 'retrying' : item.status
}

/**
 * The list half of the Scheduled view, in the thread list's place and width.
 * Each row is one message: its time and state stand where a thread's date and
 * preview would.
 */
export function ScheduledList({
  width,
  onResizeStart,
}: {
  width?: number
  onResizeStart?: PointerEventHandler<HTMLDivElement>
}) {
  const { t } = useTranslation()
  const scheduled = useScheduledTranslation()
  const narrow = useNarrowWindow()
  const accounts = useValue(accounts$)
  const items = useValue(scheduledView$.items)
  const loadError = useValue(scheduledView$.loadError)
  const selected = useValue(scheduledView$.selected)

  useEffect(() => {
    let closed = false
    let timeout: ReturnType<typeof setTimeout>
    const poll = async () => {
      await pollScheduled(() => closed)
      if (!closed) timeout = setTimeout(poll, 2_000)
    }
    void poll()
    return () => {
      closed = true
      clearTimeout(timeout)
    }
  }, [])

  const format = dateFormat()
  return (
    <section
      aria-label={scheduled('title')}
      className={clsx(
        'relative flex w-full shrink-0 flex-col bg-chats min-[769px]:w-[var(--thread-list-width)] min-[769px]:border-r min-[769px]:border-border/60',
        narrow && selected && 'max-[768px]:hidden',
      )}
      style={width ? ({ '--thread-list-width': `${width}px` } as CSSProperties) : undefined}
    >
      {onResizeStart && (
        <div
          className="absolute right-0 top-0 z-30 hidden h-full w-2 translate-x-1 cursor-col-resize min-[769px]:block"
          onPointerDown={onResizeStart}
          title={t('layout.resizeThreadList')}
        >
          <div className="mx-auto h-full w-px bg-transparent hover:bg-accent" />
        </div>
      )}
      <div className="flex h-12 shrink-0 items-center gap-2 border-b border-border/60 pl-4 pr-2">
        <Clock size={16} className="shrink-0 text-secondary" aria-hidden="true" />
        <h2 className="min-w-0 flex-1 truncate text-[0.9375rem] font-semibold">{scheduled('title')}</h2>
        {/* Back to mail: on a narrow window without a title bar the rail is
          hidden, and this is the only way out. */}
        <IconButton label={t('buttons.close')} icon={X} size="sm" onClick={() => ui$.scheduledOpen.set(false)} />
      </div>
      {loadError && (
        <p role="alert" className="px-4 py-2 text-sm text-rose-500">
          {loadError}
        </p>
      )}
      {!items && !loadError && (
        <p role="status" className="px-4 py-3 text-sm text-secondary">
          {scheduled('loading')}
        </p>
      )}
      {items?.length === 0 && <p className="px-4 py-3 text-sm text-secondary">{scheduled('empty')}</p>}
      <ul className="min-h-0 flex-1 overflow-y-auto">
        {items?.map((item) => {
          const active = item.id === selected
          const attention = needsAttention(item)
          return (
            <li key={item.id}>
              <button
                type="button"
                aria-current={active ? 'true' : undefined}
                onClick={() => scheduledView$.selected.set(item.id)}
                className={clsx(
                  'flex w-full flex-col gap-1 px-4 py-2.5 text-left',
                  active ? 'bg-active' : 'hover:bg-hover',
                )}
              >
                <span className="flex min-w-0 items-baseline gap-2">
                  <span className="min-w-0 flex-1 truncate text-[0.875rem] font-semibold text-primary">{item.to}</span>
                  <span
                    className={clsx(
                      'shrink-0 text-[0.75rem]',
                      attention ? 'font-medium text-rose-500' : 'text-secondary',
                    )}
                  >
                    {item.status === 'queued' && !item.retry_at
                      ? format.format(item.send_at * 1000)
                      : scheduled(statusOf(item))}
                  </span>
                </span>
                <span className="truncate text-[0.75rem] text-primary/85 dark:text-secondary">
                  {item.subject || t('threads.noSubject')}
                </span>
                {accounts.length > 1 && (
                  <span className="truncate text-[0.6875rem] text-secondary/80">
                    {accountLabel(item.account, accounts)}
                  </span>
                )}
              </button>
            </li>
          )
        })}
      </ul>
    </section>
  )
}

/** The reader half: the picked message as it will go out, and what can still be done with it. */
export function ScheduledReader() {
  const { t } = useTranslation()
  const scheduled = useScheduledTranslation()
  const narrow = useNarrowWindow()
  const accounts = useValue(accounts$)
  const items = useValue(scheduledView$.items)
  const selected = useValue(scheduledView$.selected)
  const item = items?.find((candidate) => candidate.id === selected)
  const [content, setContent] = useState<{ id: string; message: ScheduledContent } | null>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [rescheduling, setRescheduling] = useState(false)

  useEffect(() => {
    setError('')
    setRescheduling(false)
    if (!selected) return
    let current = true
    invoke<ScheduledContent>('scheduled.read', { id: selected })
      .then((message) => current && setContent({ id: selected, message }))
      .catch((err) => current && setError(String(err)))
    return () => {
      current = false
    }
  }, [selected])

  if (!item) {
    return (
      <div className="flex flex-1 items-center justify-center p-6 text-sm text-secondary max-[768px]:hidden">
        {scheduled('select')}
      </div>
    )
  }

  const mutate = async (
    method: 'scheduled.reschedule' | 'scheduled.sendNow' | 'scheduled.cancel' | 'scheduled.dismiss',
    time?: number,
  ) => {
    setBusy(true)
    setError('')
    try {
      const uncertain =
        item.status === 'uncertain' && (method === 'scheduled.sendNow' || method === 'scheduled.reschedule')
      if (
        uncertain &&
        !(await confirmAction({
          title: scheduled('uncertain'),
          message: scheduled('confirmDuplicate'),
          confirmLabel: t('buttons.send'),
        }))
      )
        return
      if (
        method === 'scheduled.dismiss' &&
        item.status !== 'partial' &&
        item.status !== 'unsaved' &&
        !(await confirmAction({
          title: scheduled('discardMessage'),
          message: scheduled('confirmDiscard'),
          confirmLabel: scheduled('discardMessage'),
          tone: 'danger',
        }))
      )
        return
      await invoke(method, { id: item.id, send_at: time, confirm_uncertain: uncertain })
      if (method === 'scheduled.cancel') showToast(scheduled('restored'))
      await pollScheduled(() => false)
    } catch (err) {
      setError(String(err))
    } finally {
      setBusy(false)
    }
  }

  const accountAvailable = accounts.some((account) => account.id === item.account)
  const editable =
    accountAvailable && (item.status === 'queued' || item.status === 'failed' || item.status === 'uncertain')
  const recovery = item.status === 'cancelled' || item.status === 'orphaned'
  // Already out: only the notice about it is left to clear.
  const sent = item.status === 'partial' || item.status === 'unsaved'
  const attention = needsAttention(item)
  const message = content?.id === item.id ? content.message : null
  const buttonClass =
    'rounded-lg px-2.5 py-1.5 text-xs font-medium text-primary ring-1 ring-border hover:bg-hover disabled:opacity-50'

  return (
    <div
      className={clsx(
        'relative flex min-w-0 flex-1 flex-col overflow-hidden bg-chat',
        narrow && !selected && 'max-[768px]:hidden',
      )}
    >
      {/* What happens to the message and when, with what can still be done
        about it: the banner that stands in for a conversation's action bar. */}
      <div
        className={clsx('shrink-0 border-b border-border/60 px-4 py-3', attention ? 'bg-rose-500/10' : 'bg-accent/5')}
      >
        <div className="flex items-start gap-2">
          {narrow && (
            <IconButton
              icon={ArrowLeft}
              label={scheduled('back')}
              size="md"
              radius="lg"
              className="-ml-2 shrink-0"
              onClick={() => scheduledView$.selected.set('')}
            />
          )}
          <div className="min-w-0 flex-1">
            <p className={clsx('text-sm font-medium', attention ? 'text-rose-600 dark:text-rose-400' : 'text-primary')}>
              {item.status === 'queued' && !item.retry_at
                ? scheduled('sendsAt', { time: dateFormat().format(item.send_at * 1000) })
                : `${scheduled(statusOf(item))} · ${dateFormat().format(item.send_at * 1000)}`}
            </p>
            {item.status === 'unsaved' && <p className="mt-0.5 text-xs text-secondary">{scheduled('unsavedHint')}</p>}
            {item.detail && (
              <p className="mt-0.5 whitespace-pre-line break-words text-xs text-secondary">{item.detail}</p>
            )}
            {!accountAvailable && item.status !== 'orphaned' && (
              <p className="mt-0.5 text-xs text-secondary">{scheduled('orphaned')}</p>
            )}
          </div>
        </div>
        <div className="mt-2 flex flex-wrap gap-1.5">
          {editable && (
            <>
              <button className={buttonClass} disabled={busy} onClick={() => setRescheduling(true)}>
                {scheduled('reschedule')}
              </button>
              <button className={buttonClass} disabled={busy} onClick={() => void mutate('scheduled.sendNow')}>
                {scheduled('sendNow')}
              </button>
            </>
          )}
          {(editable || (recovery && accountAvailable)) && (
            <button className={buttonClass} disabled={busy} onClick={() => void mutate('scheduled.cancel')}>
              {scheduled(recovery ? 'restoreDraft' : 'cancelToDraft')}
            </button>
          )}
          {(sent || recovery || item.status === 'uncertain') && (
            <button className={buttonClass} disabled={busy} onClick={() => void mutate('scheduled.dismiss')}>
              {scheduled(sent ? 'dismiss' : 'discardMessage')}
            </button>
          )}
        </div>
        {error && (
          <p role="alert" className="mt-2 break-words text-xs text-rose-500">
            {error}
          </p>
        )}
      </div>
      <div className="relative min-h-0 flex-1 overflow-hidden">
        {message && (
          <HtmlMessageView
            key={item.id}
            scrollKey={`scheduled:${item.id}`}
            title={message.subject || t('threads.noSubject')}
            html={message.html ?? undefined}
            text={message.body}
            viewMode={message.html ? 'html' : 'plain'}
            header={
              <div className="max-w-[760px] px-5 pt-5 select-text">
                <h1 className="break-words text-xl font-semibold leading-snug text-primary">
                  {message.subject || t('threads.noSubject')}
                </h1>
                <dl className="mt-2 grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-xs">
                  {(
                    [
                      [scheduled('from'), message.from || accountLabel(item.account, accounts)],
                      [scheduled('to'), message.to],
                      ['Cc', message.cc],
                      ['Bcc', message.bcc],
                    ] as const
                  )
                    .filter(([, value]) => value)
                    .map(([label, value]) => (
                      <div key={label} className="contents">
                        <dt className="text-secondary">{label}</dt>
                        <dd className="min-w-0 break-words text-primary">{value}</dd>
                      </div>
                    ))}
                </dl>
                {message.attachments.length > 0 && (
                  <ul aria-label={scheduled('attachments')} className="mt-3 flex flex-wrap gap-1.5">
                    {message.attachments.map((file, index) => (
                      <li
                        key={`${file.filename}-${index}`}
                        className="flex max-w-full items-center gap-1.5 rounded-lg bg-secondary/10 px-2 py-1 text-xs text-primary"
                      >
                        <Paperclip size={12} className="shrink-0 text-secondary" aria-hidden="true" />
                        <span className="truncate">{file.filename}</span>
                        <span className="shrink-0 text-secondary">{formatSize(file.size)}</span>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            }
          />
        )}
      </div>
      {rescheduling && (
        <SendTimeDialog
          sendAt={item.send_at}
          onClose={() => setRescheduling(false)}
          onConfirm={(time) => {
            setRescheduling(false)
            void mutate('scheduled.reschedule', time)
          }}
        />
      )}
    </div>
  )
}

function formatSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`
}
