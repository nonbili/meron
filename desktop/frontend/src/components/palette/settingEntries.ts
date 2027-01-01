import { useEffect, useMemo } from 'react'
import { useValue } from '@legendapp/state/react'
import { servedByGateway } from '../../lib/gateway'
import { gatewayPushSupported } from '../../lib/gatewayNotifications'
import { useTranslation } from '../../lib/i18n'
import { accountsLocked, accounts$ } from '../../states/accounts'
import { chats$ } from '../../states/chats'
import { settings$ } from '../../states/settings'
import type { Account } from '../../types'
import { serviceName } from '../chats/labels'
import {
  ACCOUNT_SETTINGS_INDEX,
  BOARD_SETTINGS_INDEX,
  CHAT_SETTINGS_INDEX,
  SETTINGS_INDEX,
  accountKind,
  type SettingsPage,
} from './settingsIndex'

/** What the Settings dialog calls each of its pages. */
export const PAGE_LABEL_KEYS: Record<SettingsPage, string> = {
  general: 'settings.sections.general',
  messages: 'settings.sections.messages',
  composer: 'settings.sections.composer',
  rules: 'rules.title',
  sync: 'sync.title',
  profiles: 'profiles.title',
  mcp: 'mcp.title',
  encryption: 'crypto.peers.nav',
  calendars: 'settings.calendars.nav',
}

/** One setting, or an account's or board's whole page, to find and open. */
export type FoundSetting = {
  id: string
  /** Its name, after its account's or board's (`Work › Signature`). */
  label: string
  keywords: string
  /** Its own name alone. */
  title: string
  /** Where it is: its page, account or board. Empty when that is its name. */
  place: string
  /** What to give openSettingsAt. */
  page: string
  row: string
}

/** Every setting the Settings dialog has now, app-wide ones first, so
 *  "signature" finds the global one and then where each account overrides it. */
export function settingEntries(t: (key: string) => string): FoundSetting[] {
  const list: FoundSetting[] = []
  const locked = accountsLocked()
  for (const entry of SETTINGS_INDEX) {
    if (entry.available && !entry.available()) continue
    if (locked && entry.page === 'sync') continue
    const title = t(entry.titleKey)
    const place = t(PAGE_LABEL_KEYS[entry.page])
    list.push({
      id: entry.titleKey,
      label: title,
      keywords: entry.keywords ?? '',
      title,
      place: place === title ? '' : place,
      page: entry.page,
      row: title,
    })
  }
  const accounts = accounts$.get()
  // Only a mailbox's address is one the user knows; the others have made-up ones.
  const fallback = { mail: '', rss: t('accounts.rssFeeds'), local: t('accounts.local.name') }
  const nameOf = (account: Account) => account.display_name || fallback[accountKind(account)] || account.email
  for (const account of accounts) {
    const name = nameOf(account)
    // Two of one name are told apart by their addresses.
    const kind = accountKind(account)
    const address = kind === 'mail' && account.email !== name ? account.email : ''
    const shared = accounts.some((other) => other.id !== account.id && nameOf(other) === name)
    const whose = shared && address ? `${name} (${address})` : name
    const words = `account ${account.email} ${account.display_name ?? ''}`
    list.push({
      id: `account.${account.id}`,
      label: name,
      keywords: words,
      title: name,
      place: address,
      page: account.id,
      row: '',
    })
    for (const entry of ACCOUNT_SETTINGS_INDEX) {
      if (!entry.kinds.includes(kind) || (entry.available && !entry.available(account))) continue
      const title = t(entry.titleKey)
      list.push({
        id: `account.${account.id}.${entry.titleKey}`,
        label: `${whose} › ${title}`,
        keywords: `${words} ${entry.keywords ?? ''}`,
        title,
        place: whose,
        page: account.id,
        row: title,
      })
    }
  }
  for (const account of chats$.accounts.get()) {
    const service = serviceName(account.service)
    list.push({
      id: `chat.${account.id}`,
      label: `${account.name} (${service})`,
      keywords: `chats account ${service}`,
      title: account.name,
      place: service,
      page: account.id,
      row: '',
    })
    for (const entry of CHAT_SETTINGS_INDEX) {
      const title = t(entry.titleKey)
      list.push({
        id: `chat.${account.id}.${entry.titleKey}`,
        label: `${account.name} (${service}) › ${title}`,
        keywords: `chats account ${entry.keywords ?? ''}`,
        title,
        place: `${account.name} (${service})`,
        page: account.id,
        row: title,
      })
    }
  }
  for (const board of settings$.kanbanBoards.get()) {
    list.push({
      id: `board.${board.id}`,
      label: board.name,
      keywords: 'kanban board',
      title: board.name,
      place: t('settings.sections.kanbanBoards'),
      page: board.id,
      row: '',
    })
    for (const entry of BOARD_SETTINGS_INDEX) {
      const title = t(entry.titleKey)
      list.push({
        id: `board.${board.id}.${entry.titleKey}`,
        label: `${board.name} › ${title}`,
        keywords: `kanban board ${entry.keywords ?? ''}`,
        title,
        place: board.name,
        page: board.id,
        row: title,
      })
    }
  }
  return list
}

/** The same in a component, following the state that decides which there are.
 *  Kept as text, so the list stays the same object until one really changes. */
export function useSettingEntries(): FoundSetting[] {
  const { t } = useTranslation()
  // Whether the gateway offers pushes is known once it is asked.
  useEffect(() => {
    if (servedByGateway()) void gatewayPushSupported()
  }, [])
  const listed = useValue(() => JSON.stringify(settingEntries(t)))
  return useMemo(() => JSON.parse(listed) as FoundSetting[], [listed])
}
