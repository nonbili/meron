import { useValue } from '@legendapp/state/react'
import { useEffect, useState } from 'react'
import type { Chat, ChatList } from '../../generated/protocol'
import { invoke } from '../../lib/bridge'
import { mediaUrl } from '../../lib/composerMedia'
import { errorMessage } from '../../lib/errors'
import { chatKey, chats$, isPaused, isWaiting, type Forwarding } from '../../states/chats'
import { showToast } from '../../states/ui'
import { Avatar } from '../avatar/Avatar'
import { TextInput } from '../field/Field'
import { titleOf } from './ChatsList'
import { Problem, Shell } from './Shell'
import { serviceName, useChatLabels } from './labels'

/** Pick the chat that a message goes on to. */
export function ForwardDialog({ forwarding }: { forwarding: Forwarding }) {
  const label = useChatLabels()
  const { account_id, message } = forwarding
  const [typed, setTyped] = useState('')
  const [found, setFound] = useState<Chat[] | null>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const accounts = useValue(chats$.accounts)
  const isOpen = () => chats$.forwarding.peek() === forwarding
  const close = () => isOpen() && chats$.forwarding.set(null)

  useEffect(() => {
    // The list on screen may be of the archived ones alone.
    const read = (archived: boolean) => invoke<ChatList>('chat.list', { archived })
    Promise.all([read(false), read(true)]).then(
      ([current, archived]) => setFound([...current.chats, ...archived.chats]),
      (failure) => setError(errorMessage(failure, '')),
    )
  }, [])

  const words = typed.trim().toLowerCase()
  const chats = found
    ?.filter(
      (chat) =>
        chat.can_send &&
        (chat.can_send_files || !message.media.length) &&
        !isWaiting(chat) &&
        !isPaused(chat.account_id),
    )
    .map((chat) => ({ chat, title: titleOf(label, chat) }))
    .filter(({ title }) => title.toLowerCase().includes(words))

  const forward = async (chat: Chat, title: string) => {
    setBusy(true)
    setError('')
    try {
      await invoke('chat.forward', {
        account_id,
        message_id: message.id,
        to_account_id: chat.account_id,
        to_chat_id: chat.id,
      })
      showToast(label('forwardedTo', { name: title }))
      close()
    } catch (failure) {
      // Closed while a file was fetched, say.
      if (!isOpen()) return showToast(errorMessage(failure, ''), 'error')
      setError(errorMessage(failure, ''))
      setBusy(false)
    }
  }

  return (
    <Shell title={label('forwardTo')} onClose={close}>
      <TextInput
        type="search"
        value={typed}
        aria-label={label('searchForward')}
        placeholder={label('searchForward')}
        onChange={(event) => setTyped(event.target.value)}
      />
      <Problem>{error}</Problem>
      {((!chats && !error) || busy) && (
        <p role="status" className="text-xs text-secondary">
          {label('loadingMore')}
        </p>
      )}
      {chats && (
        <ul aria-label={label('forwardTo')} className="-mx-3 flex max-h-[50vh] flex-col overflow-y-auto">
          {chats.map(({ chat, title }) => {
            const account = accounts.find(({ id }) => id === chat.account_id)
            return (
              <li key={chatKey(chat)}>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void forward(chat, title)}
                  className="flex w-full items-center gap-2.5 rounded-lg px-3 py-1.5 text-left enabled:cursor-pointer enabled:hover:bg-hover focus-visible:outline-2 focus-visible:outline-accent/50 disabled:opacity-60"
                >
                  <Avatar name={title} src={chat.avatar ? mediaUrl(chat.avatar) : undefined} size={28} />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-sm">{title}</span>
                    {accounts.length > 1 && account && (
                      <span className="block truncate text-[0.6875rem] text-secondary">
                        {`${account.name} (${serviceName(account.service)})`}
                      </span>
                    )}
                  </span>
                </button>
              </li>
            )
          })}
        </ul>
      )}
      {chats && !chats.length && <p className="text-xs text-secondary">{label('noResults')}</p>}
    </Shell>
  )
}
