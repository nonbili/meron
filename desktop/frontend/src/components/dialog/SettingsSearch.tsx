import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type RefObject } from 'react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { loadSyncedCalendars } from '../../states/calendar'
import { settings$ } from '../../states/settings'
import { openSettingsAt } from '../../states/ui'
import { filterCommands } from '../palette/paletteCommands'
import { PAGE_LABEL_KEYS, useSettingEntries, type FoundSetting } from '../palette/settingEntries'
import type { SettingsPage } from '../palette/settingsIndex'
import { TextInput } from '../field/Field'

const optionId = (index: number) => `settings-result-${index}`

/** The settings `query` finds, one of them chosen with the arrow keys. */
export function useSettingsSearch(query: string) {
  const { t } = useTranslation()
  // By id: more may be found above it once something is asked.
  const [chosen, setChosen] = useState('')
  const entries = useSettingEntries()
  const searching = query.trim() !== ''
  const found = useMemo(() => {
    if (!searching) return []
    const named = entries.map((entry) => {
      // A page's name finds what is on it, as its heading would say.
      const pageKey = PAGE_LABEL_KEYS[entry.page as SettingsPage]
      return pageKey ? { ...entry, keywords: `${t(pageKey)} ${entry.keywords}` } : entry
    })
    return filterCommands(named, query)
  }, [searching, query, entries, t])
  useEffect(() => setChosen(''), [query])
  // Some settings are only there with a synced calendar, which nothing may have
  // asked for yet.
  const calendarEnabled = useValue(settings$.calendarEnabled)
  useEffect(() => {
    if (searching && calendarEnabled) void loadSyncedCalendars()
  }, [searching, calendarEnabled])
  const index = Math.max(
    0,
    found.findIndex((setting) => setting.id === chosen),
  )
  return { searching, found, index, setIndex: (to: number) => setChosen(found[to].id) }
}

type Search = ReturnType<typeof useSettingsSearch>

const open = (setting: FoundSetting) => openSettingsAt(setting.page, setting.row)

export function SettingsSearchField({
  inputRef,
  query,
  onQuery,
  search: { searching, found, index, setIndex },
}: {
  inputRef: RefObject<HTMLInputElement | null>
  query: string
  onQuery: (query: string) => void
  search: Search
}) {
  const { t } = useTranslation()
  const onKeyDown = (event: KeyboardEvent) => {
    // Enter and the arrows belong to the input method while it composes; WebKit
    // reports that as keyCode 229.
    if (event.nativeEvent.isComposing || event.keyCode === 229 || found.length === 0) return
    // With a modifier they are shortcuts, or edit the text.
    if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return
    if (event.key === 'ArrowDown') setIndex((index + 1) % found.length)
    else if (event.key === 'ArrowUp') setIndex((index - 1 + found.length) % found.length)
    else if (event.key === 'Enter') open(found[index])
    else return
    event.preventDefault()
    event.stopPropagation()
  }
  return (
    <TextInput
      ref={inputRef}
      type="search"
      role="combobox"
      aria-expanded={searching}
      aria-controls="settings-results"
      aria-activedescendant={found.length > 0 ? optionId(index) : undefined}
      aria-label={t('kanban.actions.search')}
      placeholder={t('kanban.actions.search')}
      value={query}
      onChange={(event) => onQuery(event.target.value)}
      onKeyDown={onKeyDown}
      className="w-full"
    />
  )
}

export function SettingsSearchResults({ search: { found, index, setIndex } }: { search: Search }) {
  const { t } = useTranslation()
  const chosen = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    chosen.current?.scrollIntoView?.({ block: 'nearest' })
  }, [index, found])
  return (
    <>
      <div id="settings-results" role="listbox" aria-label={t('settings.label')} className="flex flex-col gap-1">
        {found.map((setting, i) => (
          <button
            key={setting.id}
            id={optionId(i)}
            ref={i === index ? chosen : undefined}
            type="button"
            role="option"
            aria-selected={i === index}
            tabIndex={-1}
            title={setting.label}
            onClick={() => {
              setIndex(i)
              open(setting)
            }}
            className={`flex min-h-9 shrink-0 flex-col justify-center rounded-xl px-3 py-1.5 text-left transition-colors cursor-pointer ${
              i === index ? 'bg-accent/10 text-accent' : 'text-primary hover:bg-hover/80'
            }`}
          >
            <span className="w-full truncate text-xs font-semibold">{setting.title}</span>
            {setting.place && <span className="w-full truncate text-[0.65625rem] text-secondary">{setting.place}</span>}
          </button>
        ))}
      </div>
      {found.length === 0 && (
        <p role="status" className="px-3 py-1 text-[0.65625rem] font-medium text-secondary">
          {t('chats.noResults')}
        </p>
      )}
    </>
  )
}
