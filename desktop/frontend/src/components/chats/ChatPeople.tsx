import { useValue } from '@legendapp/state/react'
import { Users } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import type { Chat, ChatMember, ChatMembers } from '../../generated/protocol'
import { invoke } from '../../lib/bridge'
import { mediaUrl } from '../../lib/composerMedia'
import { errorMessage } from '../../lib/errors'
import { useTranslation } from '../../lib/i18n'
import { chats$, writeToPerson, type Person } from '../../states/chats'
import { Avatar } from '../avatar/Avatar'
import { Button } from '../button/Button'
import { TextInput } from '../field/Field'
import { Problem, Shell } from './Shell'
import { canWriteTo, useChatLabels } from './labels'

const TYPING_MS = 250

const accountOf = (accountId: string) => chats$.accounts.get().find((account) => account.id === accountId)

/** Somebody that was mentioned, wrote or is in a chat, and a way to write to them. */
export function PersonDialog({ person }: { person: Person }) {
  const label = useChatLabels()
  const account = useValue(() => accountOf(person.account_id))
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const close = () => chats$.person.set(null)
  const name = person.name || label('unknown')
  const write = async () => {
    setBusy(true)
    setError('')
    try {
      await writeToPerson(person)
      close()
    } catch (failure) {
      setError(errorMessage(failure, ''))
      setBusy(false)
    }
  }
  return (
    <Shell title={name} onClose={close}>
      <div className="flex items-center gap-3">
        <Avatar name={name} src={person.avatar ? mediaUrl(person.avatar) : undefined} size={44} />
        <p className="min-w-0 flex-1 text-xs break-words text-secondary select-text">{person.handle || person.name}</p>
      </div>
      <Problem>{error}</Problem>
      {account && !account.paused && account.can_join && canWriteTo(account.service, person.actor) && (
        <Button disabled={busy} onClick={() => void write()}>
          {label('messagePerson')}
        </Button>
      )}
    </Shell>
  )
}

/** Who is in a chat, for the details pane. */
export function MembersPanel({ chat }: { chat: Chat }) {
  const { t } = useTranslation()
  const label = useChatLabels()
  const [typed, setTyped] = useState('')
  const [found, setFound] = useState<ChatMembers | null>(null)
  const [error, setError] = useState('')
  /** Everybody, once the service has said who that is. */
  const all = useRef<ChatMember[] | null>(null)
  const words = typed.trim().toLowerCase()

  useEffect(() => {
    if (all.current) return
    let gone = false
    const ask = async () => {
      try {
        const answer = await invoke<ChatMembers>('chat.members', {
          account_id: chat.account_id,
          chat_id: chat.id,
          typed: words,
          all: true,
        })
        if (gone) return
        if (answer.complete && !words) all.current = answer.members
        setFound(answer)
        setError('')
      } catch (failure) {
        if (!gone) setError(errorMessage(failure, ''))
      }
    }
    const timer = setTimeout(() => void ask(), words ? TYPING_MS : 0)
    return () => {
      gone = true
      clearTimeout(timer)
    }
  }, [chat.account_id, chat.id, words])

  const members = (all.current ?? found?.members)?.filter(
    ({ name, handle }) => !words || `${name}\n${handle}`.toLowerCase().includes(words),
  )
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2 pt-3">
      <h3 className="flex items-center gap-2 px-5 text-[0.6875rem] font-bold uppercase tracking-wide text-secondary">
        <Users size={15} aria-hidden="true" />
        {label('members')}
      </h3>
      <div className="px-3">
        <TextInput
          type="search"
          surface="hover"
          value={typed}
          aria-label={label('searchMembers')}
          placeholder={label('searchMembers')}
          onChange={(event) => setTyped(event.target.value)}
          className="w-full"
        />
      </div>
      <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto px-3 pb-3">
        <Problem>{error}</Problem>
        {!members && !error && (
          <p role="status" className="px-2 text-xs text-secondary">
            {label('loadingMore')}
          </p>
        )}
        {members && (
          <ul aria-label={label('members')} className="flex flex-col gap-0.5">
            {members.map((member) => {
              const name = member.name || label('unknown')
              return (
                <li key={member.actor}>
                  <button
                    type="button"
                    disabled={member.is_self}
                    onClick={() =>
                      chats$.person.set({
                        account_id: chat.account_id,
                        actor: member.actor,
                        name: member.name,
                        handle: member.handle,
                        avatar: member.avatar,
                      })
                    }
                    className="flex w-full items-center gap-3 rounded-xl p-2 text-left enabled:cursor-pointer enabled:hover:bg-hover focus-visible:outline-2 focus-visible:outline-accent/50"
                  >
                    <Avatar name={name} src={member.avatar ? mediaUrl(member.avatar) : undefined} size={36} />
                    <span className="min-w-0 flex-1">
                      <span className="flex items-center gap-1.5 text-xs font-semibold text-primary">
                        <span className="truncate">{name}</span>
                        {member.is_self && (
                          <span className="shrink-0 rounded-full bg-accent/15 px-1.5 py-px text-[0.5625rem] font-bold uppercase tracking-wide text-accent">
                            {t('chat.you')}
                          </span>
                        )}
                      </span>
                      {member.handle && member.handle !== member.name && (
                        <span className="block truncate text-[0.6875rem] text-secondary">{member.handle}</span>
                      )}
                    </span>
                  </button>
                </li>
              )
            })}
          </ul>
        )}
        {members && !members.length && <p className="px-2 text-xs text-secondary">{label('noResults')}</p>}
        {found && !found.complete && !words && <p className="px-2 text-xs text-secondary">{label('membersPartial')}</p>}
      </div>
    </div>
  )
}
