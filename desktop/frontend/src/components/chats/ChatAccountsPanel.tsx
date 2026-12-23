import { useValue } from '@legendapp/state/react'
import { LogOut, Plus } from 'lucide-react'
import { useState } from 'react'
import type { ChatAccount } from '../../generated/protocol'
import { errorMessage } from '../../lib/errors'
import { addChatAccount, chats$, signOutOfChat } from '../../states/chats'
import { confirmAction, showToast } from '../../states/ui'
import { Avatar } from '../avatar/Avatar'
import { Button } from '../button/Button'
import { serviceName, useChatLabels } from './labels'

/** Settings: the chat accounts, adding one, and signing out. */
export function ChatAccountsPanel() {
  const label = useChatLabels()
  const accounts = useValue(chats$.accounts)
  const services = useValue(chats$.services)
  const [leaving, setLeaving] = useState('')

  const signOut = async (account: ChatAccount) => {
    const service = serviceName(account.service)
    const confirmed = await confirmAction({
      title: label('signOut'),
      message: label('confirmSignOut', { name: account.name, service }),
      confirmLabel: label('signOut'),
      tone: 'danger',
    })
    if (!confirmed) return
    setLeaving(account.id)
    try {
      await signOutOfChat(account.id, false)
    } catch (error) {
      // Leaving a session open there is for the user to decide.
      const anyway = await confirmAction({
        title: label('signOut'),
        message: label('signOutFailed', { service, error: errorMessage(error, '') }),
        confirmLabel: label('removeAnyway'),
        tone: 'danger',
      })
      if (anyway)
        await signOutOfChat(account.id, true).catch((failure) => showToast(errorMessage(failure, ''), 'error'))
    } finally {
      setLeaving('')
    }
  }

  return (
    <div className="flex flex-col gap-4">
      <h3 className="text-sm font-bold">{label('accounts')}</h3>
      {accounts.length === 0 && <p className="text-xs text-secondary">{label('noAccounts')}</p>}
      {accounts.length > 0 && (
        <ul className="divide-rows-border/40 rounded-xl border border-border/60">
          {accounts.map((account) => (
            <li key={account.id} className="flex items-center gap-3 px-4 py-3">
              <Avatar name={account.name} size={32} />
              <div className="min-w-0 flex-1">
                <p className="truncate text-[0.8125rem] font-semibold">{account.name}</p>
                <p className="text-xs text-secondary">{serviceName(account.service)}</p>
                {account.problem && (
                  <p className="text-xs break-words text-rose-500">
                    {account.signed_out ? label('signedOut') : account.problem}
                  </p>
                )}
              </div>
              {account.signed_out && services.includes(account.service) && (
                <Button size="sm" variant="secondary" onClick={() => addChatAccount(account.service)}>
                  {label('signInAgain')}
                </Button>
              )}
              <Button
                size="sm"
                variant="danger"
                leftIcon={LogOut}
                disabled={leaving === account.id}
                onClick={() => void signOut(account)}
              >
                {label('signOut')}
              </Button>
            </li>
          ))}
        </ul>
      )}
      <div className="flex flex-wrap gap-2">
        {services.map((service) => (
          <Button key={service} variant="secondary" leftIcon={Plus} onClick={() => addChatAccount(service)}>
            {label('addAccount', { service: serviceName(service) })}
          </Button>
        ))}
      </div>
    </div>
  )
}
