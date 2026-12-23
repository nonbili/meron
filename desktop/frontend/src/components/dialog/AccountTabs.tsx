import type { KeyboardEvent } from 'react'
import { Mail, MessageCircle, Rss } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { useChatLabels } from '../chats/labels'
import type { AccountTab } from './providerIcons'

const ICONS = { mail: Mail, chat: MessageCircle, rss: Rss }

/** The kinds of account the add-account dialog offers. */
export function AccountTabs({
  tabs,
  active,
  onSelect,
}: {
  tabs: AccountTab[]
  active: AccountTab
  onSelect: (tab: AccountTab) => void
}) {
  const { t } = useTranslation()
  const chatLabel = useChatLabels()
  const labels = { mail: t('accounts.setup.mailTab'), chat: chatLabel('tab'), rss: t('accounts.setup.rssTab') }
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key]
    if (!step) return
    event.preventDefault()
    const next = (tabs.indexOf(active) + step + tabs.length) % tabs.length
    onSelect(tabs[next])
    event.currentTarget.querySelectorAll<HTMLElement>('[role=tab]')[next]?.focus()
  }
  return (
    <div
      role="tablist"
      aria-labelledby="account-dialog-title"
      onKeyDown={onKeyDown}
      className="flex shrink-0 gap-1 border-b border-border/70 px-5"
    >
      {tabs.map((tab) => {
        const Icon = ICONS[tab]
        const selected = tab === active
        return (
          <button
            key={tab}
            type="button"
            role="tab"
            id={`account-tab-${tab}`}
            aria-selected={selected}
            aria-controls="account-tab-panel"
            tabIndex={selected ? 0 : -1}
            onClick={() => onSelect(tab)}
            className={`-mb-px flex cursor-pointer items-center gap-2 border-b-2 px-3 py-2.5 text-[0.8125rem] font-semibold transition-colors ${
              selected ? 'border-accent text-primary' : 'border-transparent text-secondary hover:text-primary'
            }`}
          >
            <Icon size={15} />
            {labels[tab]}
          </button>
        )
      })}
    </div>
  )
}
