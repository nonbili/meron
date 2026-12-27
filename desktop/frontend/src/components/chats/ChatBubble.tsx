import { clockOptions, dateLocale } from '../../lib/dateLocale'
import {
  AlertCircle,
  Check,
  CheckCheck,
  Clock,
  Copy,
  Download,
  ExternalLink,
  Forward,
  Link2,
  MessagesSquare,
  Pencil,
  Plus,
  Reply,
  Trash2,
} from 'lucide-react'
import { useState } from 'react'
import type { Chat, ChatMessage, ChatQuote } from '../../generated/protocol'
import { useTranslation } from '../../lib/i18n'
import { mediaUrl } from '../../lib/composerMedia'
import { copyText, openExternal } from '../../lib/native'
import { clsx } from '../../lib/utils'
import { chatCommand, chats$ } from '../../states/chats'
import { REACTION_EMOJI } from '../../states/reactions'
import { confirmAction } from '../../states/ui'
import { EmojiPicker } from '../chat/EmojiPicker'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { MenuItem } from '../menu/MenuItem'
import { Avatar } from '../avatar/Avatar'
import { ChatLinkCard } from './ChatLinkCard'
import { ChatMedia, isPlayable, saveChatMedia } from './ChatMedia'
import { ChatText, SAFE_LINK } from './ChatText'
import { canWriteTo, kindText, noticeText, serviceName, useChatLabels } from './labels'

export const messageText = (message: ChatMessage) => message.runs.map((run) => run.text).join('')

/** The same without what spoilers hide, for where they can't be uncovered. */
export const maskedText = (message: ChatMessage) =>
  message.runs.map(({ text, styles }) => (styles.includes('spoiler') ? text.replace(/\S/gu, '▒') : text)).join('')

const time = (ms: number) => new Date(ms).toLocaleTimeString(dateLocale(), clockOptions())

function StateMark({ message }: { message: ChatMessage }) {
  const label = useChatLabels()
  if (!message.outgoing) return null
  const [Icon, text] =
    message.state === 'pending'
      ? ([Clock, 'pending'] as const)
      : message.state === 'failed' || message.state === 'uncertain'
        ? ([AlertCircle, message.state] as const)
        : message.seen
          ? ([CheckCheck, 'seen'] as const)
          : ([Check, 'sent'] as const)
  return <Icon size={12} role="img" aria-label={label(text)} className={message.seen ? 'text-accent' : undefined} />
}

export function ChatBubble({
  chat,
  service,
  canDownload,
  paused,
  message,
  /** Whether it starts a run of messages from one sender. */
  first,
  highlighted,
  onReply,
  onEdit,
  onQuote,
  onThread,
}: {
  chat: Chat
  service: string
  canDownload: boolean
  /** Whether its account is disconnected for now. */
  paused: boolean
  message: ChatMessage
  first: boolean
  highlighted: boolean
  onReply: () => void
  onEdit: () => void
  onQuote: (quote: ChatQuote) => void
  /** Shows only its thread, unless that is what is shown. */
  onThread?: () => void
}) {
  const { t } = useTranslation()
  const label = useChatLabels()
  const [menu, setMenu] = useState<{ x: number; y: number; link?: string; allEmoji?: boolean } | null>(null)
  const sender = message.outgoing ? label('you') : message.sender_name || label('unknown')
  const ids = { account_id: chat.account_id, message_id: message.id }

  if (message.notice)
    return (
      <p
        data-message={message.id}
        className="mx-auto my-2 max-w-[80%] rounded-xl bg-raised px-3 py-1 text-center text-xs text-secondary"
      >
        {noticeText(label, message.notice, sender)}
      </p>
    )

  const text = messageText(message)
  const showsSender = !message.outgoing && chat.kind === 'group'
  const sent = message.state === 'ok'
  const stuck = message.state === 'failed' || message.state === 'uncertain'
  const inTime = (until: number | null) => until === null || Date.now() < until
  const canDelete = message.outgoing ? chat.can_delete && inTime(message.delete_until) : chat.can_delete_others
  const react = (key: string, added: boolean) => void chatCommand('chat.react', { ...ids, key, added })
  const mine = new Set(message.reactions.filter((reaction) => reaction.mine).map((reaction) => reaction.key))

  const remove = async (forEveryone: boolean) => {
    const confirmed = await confirmAction({
      title: label('confirmDelete'),
      message: maskedText(message).slice(0, 200) || kindText(label, message.media[0]?.kind ?? message.unsupported),
      confirmLabel: label(forEveryone ? 'deleteForEveryone' : 'deleteForMe'),
      tone: 'danger',
    })
    if (confirmed) await chatCommand('chat.delete', { ...ids, for_everyone: forEveryone })
  }

  const item = (icon: typeof Reply, text: string, run: () => void, danger = false) => {
    const Icon = icon
    return (
      <MenuItem
        icon={<Icon size={13} className={danger ? undefined : 'text-secondary'} />}
        label={text}
        danger={danger}
        onClick={() => {
          setMenu(null)
          run()
        }}
      />
    )
  }

  return (
    <div
      data-message={message.id}
      className={clsx(
        'flex flex-col',
        message.outgoing ? 'items-end' : 'items-start',
        first ? 'mt-3' : 'mt-0.5',
        showsSender && 'relative pl-9',
      )}
    >
      {first && showsSender && (
        <>
          <span aria-hidden="true" className="absolute top-0 left-0">
            <Avatar name={sender} src={message.sender_avatar ? mediaUrl(message.sender_avatar) : undefined} size={28} />
          </span>
          <button
            type="button"
            disabled={!canWriteTo(service, message.sender_id)}
            onClick={() =>
              chats$.person.set({
                account_id: chat.account_id,
                actor: message.sender_id,
                name: sender,
                avatar: message.sender_avatar,
              })
            }
            className="mb-0.5 ml-3 cursor-pointer text-[0.6875rem] font-semibold text-secondary hover:text-primary focus-visible:outline-2 focus-visible:outline-accent/50 disabled:pointer-events-none"
          >
            {sender}
          </button>
        </>
      )}
      <article
        aria-label={`${sender}, ${time(message.date)}`}
        tabIndex={0}
        onContextMenu={(event) => {
          event.preventDefault()
          const link = (event.target as Element).closest('a')?.getAttribute('href') ?? undefined
          // From the keyboard there is no pointer to open it at.
          const box = event.currentTarget.getBoundingClientRect()
          setMenu({ x: event.clientX || box.left, y: event.clientY || box.bottom, link })
        }}
        className={clsx(
          'max-w-[min(80%,36rem)] rounded-2xl border px-3 py-1.5 transition-shadow focus-visible:outline-2 focus-visible:outline-accent/50',
          message.outgoing
            ? 'border-border/35 bg-bubble-out text-bubble-out-text shadow-bubble-out'
            : 'border-border/40 bg-bubble-in text-bubble-in-text shadow-bubble-in',
          highlighted && 'ring-2 ring-accent/60',
        )}
      >
        {message.forwarded && (
          <p className="mb-0.5 truncate text-xs text-secondary italic">
            {message.forwarded_from ? label('forwardedFrom', { name: message.forwarded_from }) : label('forwarded')}
          </p>
        )}
        {message.reply_to && (
          <button
            type="button"
            disabled={!message.reply_to.message_id}
            onClick={() => onQuote(message.reply_to!)}
            className="mb-1 block w-full max-w-full min-w-0 cursor-pointer border-l-2 border-accent/60 pl-2 text-left text-xs disabled:cursor-default"
          >
            {message.reply_to.message_id ? (
              <>
                <span className="block truncate font-semibold">
                  {message.reply_to.outgoing ? label('you') : message.reply_to.sender_name || label('unknown')}
                </span>
                <span className="block truncate text-secondary">{message.reply_to.text}</span>
              </>
            ) : (
              <span className="text-secondary italic">{label('goneQuote')}</span>
            )}
          </button>
        )}
        {message.media.map((media, index) => (
          <ChatMedia
            // An edit can put another file in its place. What plays sees to
            // that itself, as it may be playing.
            key={`${index}:${isPlayable(media) ? 'playable' : media.id}:${media.spoiler}`}
            accountId={chat.account_id}
            service={service}
            available={canDownload}
            paused={paused}
            messageId={message.id}
            index={index}
            media={media}
            edited={message.edited}
          />
        ))}
        {message.unsupported && (
          <p className="text-xs text-secondary italic">
            {[kindText(label, message.unsupported), label('unsupported', { service: serviceName(service) })]
              .filter(Boolean)
              .join('. ')}
          </p>
        )}
        {message.state === 'undecryptable' && <p className="text-xs text-secondary italic">{label('undecryptable')}</p>}
        {message.runs.length > 0 && (
          <ChatText
            service={service}
            runs={message.runs}
            onPerson={(actor, name) => chats$.person.set({ account_id: chat.account_id, actor, name })}
          />
        )}
        {message.preview && (
          <ChatLinkCard
            accountId={chat.account_id}
            service={service}
            available={canDownload}
            paused={paused}
            message={message}
            preview={message.preview}
          />
        )}
        <div className="flex items-center justify-end gap-1 text-[0.625rem] text-secondary">
          {message.edited && <span>{label('edited')}</span>}
          <time
            dateTime={new Date(message.date).toISOString()}
            title={new Date(message.date).toLocaleString(dateLocale())}
          >
            {time(message.date)}
          </time>
          <StateMark message={message} />
        </div>
      </article>
      {onThread && (message.in_thread || message.replies > 0) && (
        <button
          type="button"
          onClick={onThread}
          className="mx-3 mt-0.5 flex cursor-pointer items-center gap-1 text-xs font-medium text-accent hover:underline"
        >
          <MessagesSquare size={12} aria-hidden="true" />
          {message.in_thread ? label('inThread') : label('replies', { count: message.replies })}
        </button>
      )}
      {message.reactions.length > 0 && (
        <div className="mt-1 flex flex-wrap gap-1">
          {message.reactions.map((reaction) => (
            <button
              key={reaction.key}
              type="button"
              aria-pressed={reaction.mine}
              aria-label={`${reaction.key} ${reaction.count}`}
              disabled={!chat.can_react}
              onClick={() => react(reaction.key, !reaction.mine)}
              className={clsx(
                'inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-sm leading-5 enabled:cursor-pointer',
                reaction.mine
                  ? 'border-accent/50 bg-accent/15'
                  : 'border-border/40 bg-black/[0.04] dark:bg-white/[0.06]',
              )}
            >
              {reaction.key}
              {reaction.count > 1 && <span className="text-[0.6875rem] text-secondary">{reaction.count}</span>}
            </button>
          ))}
        </div>
      )}
      {stuck && (
        <div className="mt-1 flex max-w-[80%] items-center gap-2 text-xs text-rose-500">
          <span role="alert" className="min-w-0 break-words">
            {label(message.state === 'failed' ? 'failed' : 'uncertain')}
            {message.error && `: ${message.error}`}
          </span>
          {(paused ? (['discard'] as const) : (['resend', 'discard'] as const)).map((command) => (
            <button
              key={command}
              type="button"
              className="shrink-0 cursor-pointer font-semibold underline underline-offset-2"
              onClick={() => void chatCommand(`chat.${command}`, ids)}
            >
              {label(command)}
            </button>
          ))}
        </div>
      )}
      {menu?.allEmoji && (
        <FloatingContextMenu
          x={menu.x}
          y={menu.y}
          onClose={() => setMenu(null)}
          overlay
          className="fixed z-50 max-h-[calc(100vh-1rem)] overflow-y-auto shadow-xl"
        >
          <EmojiPicker
            label={label('react')}
            taken={[...mine]}
            onClose={() => setMenu(null)}
            onPick={(emoji) => react(emoji, true)}
          />
        </FloatingContextMenu>
      )}
      {menu && !menu.allEmoji && (
        <FloatingContextMenu
          x={menu.x}
          y={menu.y}
          onClose={() => setMenu(null)}
          overlay
          className="fixed z-50 min-w-48 shadow-xl"
        >
          {menu.link && SAFE_LINK.test(menu.link) && (
            <div className="mb-1 border-b border-border/40 pb-1">
              {item(ExternalLink, t('chat.actions.openLink'), () => openExternal(menu.link!))}
              {item(Link2, t('chat.actions.copyLinkAddress'), () => void copyText(menu.link!))}
            </div>
          )}
          {chat.can_react && sent && (
            <div role="group" aria-label={label('react')} className="flex gap-1 px-1 pb-1">
              {REACTION_EMOJI.map((emoji) => (
                <button
                  key={emoji}
                  type="button"
                  aria-pressed={mine.has(emoji)}
                  aria-label={`${label('react')} ${emoji}`}
                  onClick={() => {
                    setMenu(null)
                    react(emoji, !mine.has(emoji))
                  }}
                  className={clsx(
                    'flex h-8 w-8 cursor-pointer items-center justify-center rounded-lg text-lg transition-colors',
                    mine.has(emoji) ? 'bg-accent/15' : 'hover:bg-hover',
                  )}
                >
                  {emoji}
                </button>
              ))}
              <button
                type="button"
                title={t('chat.emoji.more')}
                aria-label={t('chat.emoji.more')}
                onClick={() => setMenu({ ...menu, allEmoji: true })}
                className="flex h-8 w-8 cursor-pointer items-center justify-center rounded-lg text-secondary transition-colors hover:bg-hover hover:text-primary"
              >
                <Plus size={16} />
              </button>
            </div>
          )}
          {chat.can_send && chat.can_reply && sent && item(Reply, label('reply'), onReply)}
          {onThread && chat.can_send && sent && item(MessagesSquare, label('replyInThread'), onThread)}
          {message.can_forward &&
            !paused &&
            item(Forward, label('forward'), () => chats$.forwarding.set({ account_id: chat.account_id, message }))}
          {text && item(Copy, label('copy'), () => void copyText(text))}
          {message.media.map(
            (media, index) =>
              (media.file || canDownload) && (
                <div key={index}>
                  {item(
                    Download,
                    label('saveFile'),
                    () => void saveChatMedia(chat.account_id, message.id, index, media),
                  )}
                </div>
              ),
          )}
          {chat.can_edit &&
            message.outgoing &&
            !message.forwarded &&
            inTime(message.edit_until) &&
            sent &&
            text &&
            item(Pencil, label('edit'), onEdit)}
          {sent && chat.can_delete_for_me && item(Trash2, label('deleteForMe'), () => void remove(false), true)}
          {sent && canDelete && item(Trash2, label('deleteForEveryone'), () => void remove(true), true)}
          {stuck && item(Trash2, t('buttons.discard'), () => void chatCommand('chat.discard', ids), true)}
        </FloatingContextMenu>
      )}
    </div>
  )
}
