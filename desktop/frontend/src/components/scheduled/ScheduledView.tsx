import { useValue } from '@legendapp/state/react'
import {
  AlertCircle,
  ArrowLeft,
  CheckCircle2,
  Clock,
  FileText,
  MoreHorizontal,
  Paperclip,
  Send,
  Trash2,
  X,
} from 'lucide-react'
import { useEffect, useId, useRef, useState } from 'react'
import type { CSSProperties, PointerEventHandler } from 'react'
import { invoke } from '../../lib/bridge'
import { formatSendTime } from '../../lib/date'
import { useTranslation } from '../../lib/i18n'
import { accountLabel } from '../../lib/kanbanData'
import { useNarrowWindow } from '../../lib/useNarrowWindow'
import { clsx } from '../../lib/utils'
import { accounts$ } from '../../states/accounts'
import { settings$ } from '../../states/settings'
import {
  needsAttention,
  pollScheduled,
  scheduledView$,
  type ScheduledContent,
  type ScheduledMessage,
} from '../../states/scheduled'
import { confirmAction, showToast, ui$ } from '../../states/ui'
import { AccountAvatar } from '../avatar/AccountAvatar'
import { Avatar } from '../avatar/Avatar'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { AddressRow } from '../chat/AddressList'
import { parseAddressList } from '../chat/messageHelpers'
import { EmptyState } from '../empty-state/EmptyState'
import { MenuItem } from '../menu/MenuItem'
import { MenuSurface } from '../menu/MenuSurface'
import { useDismissOnOutside } from '../menu/useDismissOnOutside'
import { HtmlMessageView } from '../chat/HtmlMessageView'
import { useScheduledTranslation } from './labels'
import { SendTimeDialog } from './SendTimeDialog'

/** When a message goes out, as "Today, 16:30" or "Tomorrow, 09:00". */
function useSendTime() {
  const { t } = useTranslation()
  const scheduled = useScheduledTranslation()
  const labels = { today: t('calendar.today'), tomorrow: scheduled('tomorrow') }
  return (epochSeconds: number, compact = false) => formatSendTime(epochSeconds, labels, compact)
}

/** A recipient list as a row names it: the first person, then how many more. */
function recipientOf(to: string) {
  const people = parseAddressList(to)
  const first = people[0]
  if (!first) return { name: to, email: '', more: 0 }
  return { name: first.name || first.email, email: first.email, more: people.length - 1 }
}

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
  const showAvatar = useValue(settings$.showThreadAvatars)
  const sendTime = useSendTime()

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
      {loadError && !items && (
        <div role="alert" className="contents">
          <EmptyState icon={AlertCircle} title={loadError} />
        </div>
      )}
      {!items && !loadError && (
        <div role="status" className="contents">
          <EmptyState icon={Clock} title={scheduled('loading')} />
        </div>
      )}
      {items?.length === 0 && <EmptyState icon={Clock} title={scheduled('empty')} />}
      {loadError && items && (
        <p role="alert" className="px-4 py-2 text-xs text-rose-500">
          {loadError}
        </p>
      )}
      {!!items?.length && (
        <ul className="min-h-0 flex-1 overflow-y-auto">
          {items.map((item) => {
            const active = item.id === selected
            const attention = needsAttention(item)
            const recipient = recipientOf(item.to)
            // The badge tells accounts apart, so one alone needs none.
            const account =
              accounts.length > 1 ? accounts.find((candidate) => candidate.id === item.account) : undefined
            return (
              <li key={item.id} className="border-b border-border/40">
                <button
                  type="button"
                  aria-current={active ? 'true' : undefined}
                  onClick={() => scheduledView$.selected.set(item.id)}
                  title={[item.subject || t('threads.noSubject'), account && accountLabel(account.id, accounts)]
                    .filter(Boolean)
                    .join('\n')}
                  className={clsx(
                    'flex w-full items-center gap-2.5 px-3 py-2.5 text-left text-primary transition-colors duration-150 select-none',
                    'focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent/50',
                    active ? 'bg-accent/[0.13] dark:bg-accent/20' : 'hover:bg-hover',
                  )}
                >
                  {showAvatar && (
                    <div className="relative shrink-0">
                      <Avatar name={recipient.name} email={recipient.email || undefined} />
                      {account && (
                        <div className="absolute -bottom-1 -left-1 overflow-hidden rounded-full ring-2 ring-chats">
                          <AccountAvatar
                            accountId={account.id}
                            name={account.display_name || account.email}
                            src={account.avatar_url}
                            size={16}
                          />
                        </div>
                      )}
                    </div>
                  )}
                  <div className="flex min-w-0 flex-1 flex-col justify-center gap-1">
                    <div className="flex min-w-0 items-center gap-2">
                      {/* Without the avatar to badge, the account is marked inline before the recipient. */}
                      {!showAvatar && account && (
                        <AccountAvatar
                          accountId={account.id}
                          name={account.display_name || account.email}
                          src={account.avatar_url}
                          size={14}
                          className="-mr-1 shrink-0"
                        />
                      )}
                      <span className="min-w-0 truncate text-[0.8125rem] font-semibold">
                        {recipient.name}
                        {recipient.more > 0 && (
                          <span className="ml-1 font-normal text-secondary/80">+{recipient.more}</span>
                        )}
                      </span>
                      <span
                        className={clsx(
                          'ml-auto flex shrink-0 items-center gap-1 text-[0.6875rem]',
                          attention ? 'font-medium text-rose-500' : 'text-secondary/80',
                        )}
                      >
                        {attention ? (
                          <AlertCircle size={11} aria-hidden="true" />
                        ) : (
                          <Clock size={11} aria-hidden="true" />
                        )}
                        {item.status === 'queued' && !item.retry_at
                          ? sendTime(item.send_at, true)
                          : scheduled(statusOf(item))}
                      </span>
                    </div>
                    <p className="truncate text-[0.75rem] leading-snug text-primary/85 dark:text-secondary">
                      {item.subject || t('threads.noSubject')}
                    </p>
                    {/* The badge shows which account sends; its name is in the tooltip, and here for screen readers. */}
                    {account && <span className="sr-only">{accountLabel(account.id, accounts)}</span>}
                  </div>
                </button>
              </li>
            )
          })}
        </ul>
      )}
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
  const sendTime = useSendTime()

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
  // The likely next step is the one filled button, a second sits beside it
  // plainly, and the ways to take the message out of the queue wait in the
  // menu, away from a stray click.
  const primary = editable
    ? { label: scheduled('reschedule'), run: () => setRescheduling(true) }
    : recovery && accountAvailable
      ? { label: scheduled('restoreDraft'), run: () => void mutate('scheduled.cancel') }
      : sent
        ? { label: scheduled('dismiss'), run: () => void mutate('scheduled.dismiss') }
        : undefined
  const canDiscard = !sent && (recovery || item.status === 'uncertain')
  const StatusIcon = sent ? CheckCircle2 : attention ? AlertCircle : Clock

  return (
    <div
      className={clsx(
        'relative flex min-w-0 flex-1 flex-col overflow-hidden bg-chat',
        narrow && !selected && 'max-[768px]:hidden',
      )}
    >
      {narrow && (
        <div className="flex h-12 shrink-0 items-center px-2">
          <IconButton
            icon={ArrowLeft}
            label={scheduled('back')}
            size="md"
            radius="lg"
            onClick={() => scheduledView$.selected.set('')}
          />
        </div>
      )}
      {/* When the message goes out, or what stopped it, and what can still be
        done: the card that stands in for a conversation's action bar. Quiet
        while the message simply waits; red only once it waits on the user. */}
      <div className={clsx('shrink-0 max-w-[760px] px-5', narrow ? 'pt-1' : 'pt-5')}>
        <div
          className={clsx(
            'rounded-2xl border p-4',
            attention ? 'border-rose-500/25 bg-rose-500/10' : 'border-border/60 bg-chats shadow-sm',
          )}
        >
          <div className="flex items-center gap-3">
            <span
              className={clsx(
                'flex h-9 w-9 shrink-0 items-center justify-center rounded-full',
                attention ? 'bg-rose-500/15 text-rose-600 dark:text-rose-400' : 'bg-accent/10 text-accent',
              )}
            >
              <StatusIcon size={18} aria-hidden="true" />
            </span>
            <div className="min-w-0 flex-1">
              <p className="text-[0.6875rem] text-secondary">{scheduled(statusOf(item))}</p>
              <p
                className={clsx(
                  'text-sm font-semibold',
                  attention ? 'text-rose-700 dark:text-rose-300' : 'text-primary',
                )}
              >
                {sendTime(item.send_at)}
              </p>
            </div>
            {(editable || canDiscard) && (
              <ScheduledActionsMenu
                // Each message starts with its own menu closed, so no action carries over to another.
                key={item.id}
                disabled={busy}
                onCancel={editable ? () => void mutate('scheduled.cancel') : undefined}
                onDiscard={canDiscard ? () => void mutate('scheduled.dismiss') : undefined}
              />
            )}
          </div>
          {(item.status === 'unsaved' || item.detail || (!accountAvailable && item.status !== 'orphaned')) && (
            <div className="mt-2 space-y-0.5 pl-12 text-xs text-secondary">
              {item.status === 'unsaved' && <p>{scheduled('unsavedHint')}</p>}
              {item.detail && <p className="whitespace-pre-line break-words">{item.detail}</p>}
              {!accountAvailable && item.status !== 'orphaned' && <p>{scheduled('orphaned')}</p>}
            </div>
          )}
          {error && (
            <p role="alert" className="mt-2 break-words pl-12 text-xs text-rose-500">
              {error}
            </p>
          )}
          {primary && (
            <div className="mt-3 flex flex-wrap items-center gap-2 pl-12">
              <Button size="sm" disabled={busy} onClick={primary.run}>
                {primary.label}
              </Button>
              {editable && (
                <Button
                  size="sm"
                  variant="ghost"
                  leftIcon={Send}
                  disabled={busy}
                  onClick={() => void mutate('scheduled.sendNow')}
                >
                  {scheduled('sendNow')}
                </Button>
              )}
            </div>
          )}
        </div>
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
              <div className="max-w-[760px] px-5 pt-5">
                <h1 className="select-text break-words text-xl font-semibold leading-snug text-primary">
                  {message.subject || t('threads.noSubject')}
                </h1>
                <div className="mt-3 space-y-1.5 border-b border-border/60 pb-3">
                  <AddressRow
                    label={t('composer.fields.from')}
                    rawList={message.from || accountLabel(item.account, accounts)}
                  />
                  <AddressRow label={t('composer.fields.to')} rawList={message.to} />
                  <AddressRow label={t('composer.fields.cc')} rawList={message.cc} />
                  <AddressRow label={t('composer.fields.bcc')} rawList={message.bcc} />
                </div>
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

/** Taking the message out of the queue: back to Drafts, or gone for good. */
function ScheduledActionsMenu({
  disabled,
  onCancel,
  onDiscard,
}: {
  disabled: boolean
  onCancel?: () => void
  onDiscard?: () => void
}) {
  const scheduled = useScheduledTranslation()
  const [open, setOpen] = useState(false)
  const container = useRef<HTMLDivElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const label = scheduled('moreActions')
  // A disclosure rather than an ARIA menu: its buttons follow the trigger in
  // tab order, with no arrow-key roving to live up to.
  const menuId = useId()
  useDismissOnOutside(
    open,
    (target) => container.current?.contains(target as Node) ?? false,
    () => {
      if (container.current?.contains(document.activeElement)) trigger.current?.focus()
      setOpen(false)
    },
  )
  const choose = (action: () => void) => {
    trigger.current?.focus()
    setOpen(false)
    action()
  }
  return (
    <div ref={container} className="relative shrink-0 self-start">
      <IconButton
        ref={trigger}
        label={label}
        icon={MoreHorizontal}
        size="sm"
        active={open}
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        disabled={disabled}
        onClick={() => setOpen(!open)}
      />
      {open && (
        <MenuSurface
          id={menuId}
          role="group"
          aria-label={label}
          className="absolute end-0 top-full z-50 mt-1 min-w-52 p-1"
        >
          {onCancel && (
            <MenuItem
              icon={<FileText size={14} />}
              label={scheduled('cancelToDraft')}
              onClick={() => choose(onCancel)}
            />
          )}
          {onDiscard && (
            <MenuItem
              danger
              icon={<Trash2 size={14} />}
              label={scheduled('discardMessage')}
              onClick={() => choose(onDiscard)}
            />
          )}
        </MenuSurface>
      )}
    </div>
  )
}

function formatSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`
}
