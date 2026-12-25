import type { DragEvent, MouseEvent, Ref } from 'react'
import { BellOff, Check, Lock, Rss, Star } from 'lucide-react'
import { TONE_CLASS } from '../../lib/crypto'
import type { Account, Message } from '../../types'
import { Avatar } from '../avatar/Avatar'
import { AccountAvatar } from '../avatar/AccountAvatar'
import { formatThreadDate } from '../../lib/date'
import { clsx } from '../../lib/utils'
import { useTranslation } from '../../lib/i18n'
import { useValue } from '@legendapp/state/react'
import { settings$ } from '../../states/settings'
import { isDraftFolder } from '../../states/mailFolders'
import { AttachmentChips } from './AttachmentChips'
import { TagChips } from './TagChips'

export function ThreadListItem({
  thread,
  active = false,
  badgeAccount,
  folderLabel,
  onSelect,
  onKeep,
  onContextMenu,
  contextMenuOpen = false,
  draggable,
  onDragStart,
  onDragEnd,
  className = '',
  rootRef,
  bulkSelectable = false,
  bulkSelected = false,
}: {
  thread: Message
  active?: boolean
  // The account the thread belongs to, marked (colour bar, else avatar badge)
  // in lists that mix accounts; omitted elsewhere.
  badgeAccount?: Account
  // The thread's folder, chipped beside the date in lists that mix folders
  // (contact history); omitted where the list is already one folder.
  folderLabel?: string
  onSelect: (event: MouseEvent<HTMLButtonElement>) => void
  // Double-click opens the row in its own tab (single click previews it).
  onKeep?: () => void
  onContextMenu?: (event: MouseEvent) => void
  contextMenuOpen?: boolean
  draggable?: boolean
  onDragStart?: (event: DragEvent<HTMLDivElement>) => void
  onDragEnd?: (event: DragEvent<HTMLDivElement>) => void
  className?: string
  rootRef?: Ref<HTMLDivElement>
  bulkSelectable?: boolean
  bulkSelected?: boolean
}) {
  const { t } = useTranslation()
  const threadTitle = thread.subject || '(no subject)'
  // RSS feed rows carry a feed_url (and, once cached, a feed_icon). For those,
  // skip the email-based gravatar/favicon resolution and use the feed's icon.
  const allFeeds = !!thread.all_feeds
  const isRSS = !!thread.feed_url || allFeeds
  const unread = thread.unread
  const hasDraft = !isRSS && (thread.has_draft || isDraftFolder(thread.folder_id, thread.account_id))
  const showAvatar = useValue(settings$.showThreadAvatars)
  // Three-line rows: sender, subject, then the preview on a line of its own.
  const previewLine = useValue(settings$.threadPreviewLine)
  // In lists that mix accounts, a coloured account is marked by a bar along the
  // row's edge; one without a colour falls back to its avatar as a badge.
  const accountColor = badgeAccount?.color || undefined
  const accountBadge = accountColor ? undefined : badgeAccount

  return (
    <div
      ref={rootRef}
      draggable={draggable}
      onDragStart={onDragStart}
      onDragEnd={onDragEnd}
      className={clsx('group relative', draggable && 'cursor-grab active:cursor-grabbing', className)}
    >
      <button
        data-thread-row
        data-active={active || undefined}
        data-bulk-selectable={bulkSelectable || undefined}
        className={clsx(
          // Rows are square and run the list's full width; the lists draw a
          // faint divider under each (not here, so the drag preview has none).
          // Unread is told by weight: semibold against regular, with the
          // preview regular either way. No tint. In dark mode, where weight alone
          // reads weakly, read rows also step down to the muted text colour.
          'relative w-full px-3 py-2.5 text-primary transition-colors duration-150 flex items-center gap-2.5 cursor-pointer select-none text-left',
          // Inset, as a full-width row's own outline would be clipped by the list.
          'focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent/50',
          (bulkSelectable ? bulkSelected : active)
            ? 'bg-accent/[0.13] dark:bg-accent/20'
            : contextMenuOpen
              ? 'bg-hover'
              : 'hover:bg-hover',
        )}
        onClick={onSelect}
        onDoubleClick={onKeep}
        onContextMenu={onContextMenu}
        title={threadTitle}
      >
        {accountColor && (
          <span
            data-account-color
            aria-hidden="true"
            className="absolute left-0.5 top-2 bottom-2 w-[3px] rounded-full"
            style={{ backgroundColor: accountColor }}
          />
        )}
        {bulkSelectable ? (
          <span aria-hidden="true" className="flex h-10 w-10 shrink-0 items-center justify-center">
            <span
              className={clsx(
                'flex h-7 w-7 items-center justify-center rounded-full transition-colors',
                bulkSelected
                  ? 'bg-accent text-accent-label shadow-sm shadow-accent/20'
                  : 'border border-secondary/30 text-secondary/35',
              )}
            >
              <Check size={17} strokeWidth={2.6} />
            </span>
          </span>
        ) : showAvatar ? (
          <div className="relative shrink-0">
            <Avatar
              name={thread.from_name || thread.from_addr}
              email={isRSS ? undefined : thread.from_addr}
              src={isRSS && thread.feed_icon ? `/media/${thread.feed_icon}` : undefined}
              fallback={allFeeds ? <Rss size={18} /> : undefined}
            />
            {accountBadge && (
              <div className="absolute -bottom-1 -left-1 rounded-full ring-2 ring-chats overflow-hidden">
                <AccountAvatar
                  accountId={accountBadge.id}
                  name={accountBadge.display_name || accountBadge.email}
                  src={accountBadge.avatar_url}
                  size={16}
                />
              </div>
            )}
          </div>
        ) : null}

        <div className="flex-1 min-w-0 flex flex-col justify-center gap-1">
          <div className="flex items-center gap-2 min-w-0">
            <div className="flex min-w-0 items-center gap-1">
              {/* Without the sender avatar to badge, an uncoloured account is
                  marked inline before the sender instead. */}
              {!showAvatar && !bulkSelectable && accountBadge && (
                <AccountAvatar
                  accountId={accountBadge.id}
                  name={accountBadge.display_name || accountBadge.email}
                  src={accountBadge.avatar_url}
                  size={14}
                  className="mr-0.5 shrink-0"
                />
              )}
              <span
                className={clsx(
                  'text-[0.8125rem] truncate',
                  unread ? 'font-semibold text-primary' : 'font-normal text-primary/80 dark:text-secondary',
                )}
              >
                {thread.senders && thread.senders.length > 1
                  ? thread.senders
                      .map((sender) => (sender.me ? t('threads.me') : sender.name))
                      .reduce(
                        (label, name, index) =>
                          `${label}${index === 1 && thread.senders_truncated ? ' .. ' : ', '}${name}`,
                      )
                  : thread.from_name || thread.from_addr.split('@')[0]}
                {!thread.senders?.length && !!thread.recipient_overflow && (
                  <span className="ml-1 font-normal text-secondary/80">+{thread.recipient_overflow}</span>
                )}
              </span>
              {/* Gmail-style thread size, muted and only once a thread has a
                  reply. It sits right after the sender rather than in the
                  trailing badge slot so it never competes with the unread
                  count, and outside the truncating span so a long sender
                  ellipsises itself instead of clipping the count. */}
              {(thread.message_count ?? 0) > 1 && (
                <span className="shrink-0 text-[0.75rem] font-normal text-secondary/70">{thread.message_count}</span>
              )}
            </div>
            {folderLabel && (
              <span
                className="ml-auto min-w-0 max-w-24 shrink-0 truncate rounded bg-secondary/10 px-1 text-[0.625rem] font-medium leading-4 text-secondary"
                title={folderLabel}
              >
                {folderLabel}
              </span>
            )}
            <time
              className={clsx(
                'shrink-0 text-[0.6875rem]',
                !folderLabel && 'ml-auto',
                unread ? 'font-medium text-primary' : 'font-normal text-secondary/65 dark:text-secondary/55',
              )}
            >
              {formatThreadDate(thread.date)}
            </time>
          </div>

          <div className="flex items-center gap-1.5 min-w-0">
            {!bulkSelectable && thread.starred && <Star size={11} className="fill-amber-500 text-amber-500 shrink-0" />}
            {thread.muted && <BellOff size={11} className="shrink-0 text-secondary/70" aria-label={t('chats.muted')} />}
            {thread.encrypted && (
              <Lock
                size={11}
                strokeWidth={2.4}
                className={`shrink-0 ${TONE_CLASS[thread.encrypted]}`}
                aria-label={t('crypto.badge.encrypted')}
              />
            )}
            <p
              className={clsx('flex-1 truncate text-[0.75rem] leading-snug', unread ? 'font-semibold' : 'font-normal')}
            >
              {hasDraft && <span className="mr-1 font-normal text-rose-500">{t('chat.draft')}</span>}
              <span className={clsx(unread ? 'text-primary' : 'text-primary/85 dark:text-secondary')}>
                {threadTitle}
              </span>
              {!previewLine && thread.preview && (
                <span
                  className={clsx(
                    'font-normal',
                    unread ? 'text-secondary/90' : 'text-secondary/75 dark:text-secondary/60',
                  )}
                >
                  {' - '}
                  {thread.preview}
                </span>
              )}
            </p>
            {unread && bulkSelectable ? (
              <span className="h-2 w-2 shrink-0 rounded-full bg-accent" />
            ) : unread ? (
              <span className="h-4 min-w-4 px-1 flex items-center justify-center rounded-full bg-unread-bg text-unread-text text-[0.625rem] font-semibold leading-none shrink-0">
                {thread.unread_count ?? 1}
              </span>
            ) : null}
          </div>
          {previewLine && thread.preview && (
            <p
              className={clsx(
                'truncate text-[0.75rem] leading-snug',
                unread ? 'text-secondary/90' : 'text-secondary/75 dark:text-secondary/60',
              )}
            >
              {thread.preview}
            </p>
          )}
          <TagChips tags={thread.tags} />
          {!!thread.files?.length && <AttachmentChips files={thread.files} />}
        </div>
      </button>
    </div>
  )
}
