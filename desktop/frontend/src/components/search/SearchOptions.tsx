import { useEffect, useRef, useState } from 'react'
import type { ReactNode, RefObject } from 'react'
import { createPortal } from 'react-dom'
import { BookmarkPlus, ChevronDown, Columns3, SlidersHorizontal } from 'lucide-react'
import type { BuiltSearch } from '../../generated/protocol'
import { invoke } from '../../lib/bridge'
import { isUnifiedStarredColumn } from '../../lib/kanbanData'
import { useTranslation } from '../../lib/i18n'
import { useEscapeKey } from '../../lib/useEscapeKey'
import { clsx } from '../../lib/utils'
import { kanbanColumnKey, type KanbanColumn } from '../../states/kanban'
import type { SearchScope } from '../../states/ui'
import { Button } from '../button/Button'
import { RecipientInput } from '../composer/RecipientInput'
import { Checkbox } from '../field/Checkbox'
import { DateInput } from '../field/DateInput'
import { PICKER_POPUP_ATTRIBUTE } from '../field/TimeInput'
import { targetWithin } from '../menu/useDismissOnOutside'
import { ColumnAvatar, useColumnLabel } from '../kanban/ColumnLabel'
import { EMPTY_FIELDS, fieldsEmpty, type SearchFields } from './searchFields'
import { TagInput } from './TagInput'

/** A board's part of the form: which column to search, and saving the search as a column. */
export type BoardSearchOptions = {
  /** `'all'` or a column key. */
  scope: string
  /** The columns a search can be scoped to. */
  columns: KanbanColumn[]
  onSave: (query: string, column: KanbanColumn) => void
}

export type SearchOptionsProps = {
  query: string
  /** `scope` is set on a board: the column picked under "Search in". */
  onSearch: (query: string, scope?: string) => void
  /** The search box: the form opens under it, as wide as it. Must be positioned. */
  anchorRef: RefObject<HTMLElement | null>
  board?: BoardSearchOptions
  /** Toggle between searching only the current folder or all folders in the account. */
  folderScope?: {
    value: SearchScope
    onChange: (scope: SearchScope) => void
  }
  /**
   * The form closed while focus was in it. Removing a focused field fires no
   * blur, so the box must take focus back, or anything tracking its focus is
   * left thinking it still has it.
   */
  onDismiss?: () => void
  /** In the title bar: its colors, until the search box around it is focused. */
  compact?: boolean
  /** The submit button's text; "Search" by default. */
  submitLabel?: string
  /** Off a board: save the search the form builds, as a saved search view. */
  onSaveView?: (query: string) => void
}

/**
 * Gmail-style search options: a form for the operators the core understands
 * (`from:`, `to:`, `subject:`, `is:unread`, …). The query text stays the
 * source of truth — opening reads the current query into the form, searching
 * writes the form back as query text — so typed operators and the form never
 * disagree.
 */
export function SearchOptions({
  query,
  onSearch,
  anchorRef,
  board,
  folderScope,
  onDismiss,
  compact = false,
  submitLabel,
  onSaveView,
}: SearchOptionsProps) {
  const { t } = useTranslation()
  const [fields, setFields] = useState<SearchFields | null>(null)
  const [scope, setScope] = useState('all')
  const form = useRef<HTMLFormElement>(null)
  const open = fields !== null
  const close = () => {
    const focused = !!document.activeElement?.closest('[data-search-options]')
    setFields(null)
    if (focused) onDismiss?.()
  }

  useEffect(() => {
    if (!open) return
    const handleClickOutside = (event: MouseEvent) => {
      // The form is portaled into the anchor, so this covers it too. The path,
      // not `contains`: a pressed autocomplete suggestion is already removed
      // from the DOM by the time the press reaches the document.
      const anchor = anchorRef.current
      // A date's picker renders outside it.
      if (targetWithin(event.target, `[${PICKER_POPUP_ATTRIBUTE}]`)) return
      if (!anchor || !event.composedPath().includes(anchor)) close()
    }
    document.addEventListener('mousedown', handleClickOutside)
    return () => document.removeEventListener('mousedown', handleClickOutside)
  }, [open])

  useEscapeKey(close, open)

  const toggle = async () => {
    if (open) {
      close()
      return
    }
    const parsed = await invoke<SearchFields>('search.parse', { query }).catch(() => null)
    setScope(board?.scope ?? 'all')
    setFields({
      ...EMPTY_FIELDS,
      ...parsed,
      words: parsed ? parsed.words : query,
    })
  }

  // Null when the core couldn't build it: the form then stays open with the
  // user's edits, rather than reading the failure as an empty search.
  const build = async () => {
    if (!fields) return null
    const built = await invoke<BuiltSearch>('search.build', {
      fields,
    }).catch(() => null)
    return built?.query ?? null
  }

  const submit = async () => {
    const built = await build()
    if (built === null) return
    onSearch(built, board ? scope : undefined)
    close()
  }

  const scopedColumn = board?.columns.find((column) => kanbanColumnKey(column) === scope)
  const save = async () => {
    if (!board || !scopedColumn || !form.current?.reportValidity()) return
    const built = await build()
    if (!built) return
    board.onSave(built, scopedColumn)
    close()
  }

  const saveView = async () => {
    if (!onSaveView || !form.current?.reportValidity()) return
    const built = await build()
    if (!built) return
    close()
    onSaveView(built)
  }

  // Nothing to save until some field is filled in.
  const empty = !fields || fieldsEmpty(fields)

  const set = <K extends keyof SearchFields>(key: K, value: SearchFields[K]) =>
    setFields((current) => (current ? { ...current, [key]: value } : current))

  // Suggest the scoped column's correspondents, or every account's when unscoped.
  const contactsAccount = scopedColumn && scopedColumn.accountId !== 'unified' ? scopedColumn.accountId : ''
  const address = (key: 'from' | 'to', label: string, autoFocus = false) => (
    <Row label={label}>
      <RecipientInput
        bare
        autoFocus={autoFocus}
        value={fields?.[key] ?? ''}
        onChange={(value) => set(key, value)}
        accountId={contactsAccount}
        className={clsx(inputClass, 'w-full')}
      />
    </Row>
  )

  const text = (key: 'subject' | 'words', label: string) => (
    <Row label={label}>
      <input value={fields?.[key] ?? ''} onChange={(event) => set(key, event.target.value)} className={inputClass} />
    </Row>
  )

  const date = (key: 'after' | 'before', label: string) => (
    <Row label={label}>
      <DateInput unstyled value={fields?.[key] ?? ''} onChange={(value) => set(key, value)} className={inputClass} />
    </Row>
  )

  const anchor = anchorRef.current
  return (
    <>
      <button
        type="button"
        onClick={() => void toggle()}
        className={clsx(
          'flex shrink-0 cursor-pointer items-center transition-colors',
          open
            ? 'text-accent'
            : compact
              ? 'text-sidenav-ink/60 hover:text-sidenav-ink group-focus-within:text-secondary group-focus-within:hover:text-primary'
              : 'text-secondary hover:text-primary',
        )}
        aria-label={t('search.options')}
        aria-expanded={open}
        title={t('search.options')}
      >
        <SlidersHorizontal size={14} />
      </button>
      {fields &&
        anchor &&
        createPortal(
          // data-no-drag: in the title bar, a press inside the form must not move the window.
          // Focusable, so a press between its fields keeps focus inside the box.
          <Form
            ref={form}
            data-search-options
            data-no-drag
            tabIndex={-1}
            onSubmit={(event) => {
              event.preventDefault()
              // React bubbles through the portal: a form this sits in is not submitted.
              event.stopPropagation()
              void submit()
            }}
            className="absolute top-full left-0 z-50 mt-1.5 flex w-full min-w-96 flex-col gap-2 rounded-2xl border border-border bg-chats p-4 outline-none shadow-xl shadow-black/10 dark:shadow-black/35"
          >
            {board && (
              <Row label={t('search.searchIn')} menu>
                <ScopeSelect value={scope} onChange={setScope} columns={board.columns} />
              </Row>
            )}
            {folderScope && !(scopedColumn && isUnifiedStarredColumn(scopedColumn)) && (
              <Row label={board ? t('search.scope.label') : t('search.searchIn')} menu>
                <FolderScopeToggle value={folderScope.value} onChange={folderScope.onChange} />
              </Row>
            )}
            {address('from', t('composer.fields.from'), true)}
            {address('to', t('composer.fields.to'))}
            {text('subject', t('composer.fields.subject'))}
            <Row label={t('tags.title')} menu>
              <TagInput value={fields.tags} onChange={(value) => set('tags', value)} />
            </Row>
            {text('words', t('search.hasWords'))}
            {/* Side by side where they fit, to keep the form wider than it is tall. */}
            <div className="flex flex-wrap gap-x-3 gap-y-2">
              <div className="min-w-56 flex-1">{date('after', t('search.after'))}</div>
              <div className="min-w-56 flex-1">{date('before', t('search.before'))}</div>
            </div>
            <div className="flex items-center gap-5 pt-1 text-xs text-primary">
              <label className="flex cursor-pointer items-center gap-2 select-none">
                <Checkbox checked={fields.unread} onChange={(event) => set('unread', event.target.checked)} />
                {t('filters.unread')}
              </label>
              <label className="flex cursor-pointer items-center gap-2 select-none">
                <Checkbox checked={fields.starred} onChange={(event) => set('starred', event.target.checked)} />
                {t('filters.starred')}
              </label>
              <label className="flex cursor-pointer items-center gap-2 select-none">
                <Checkbox
                  checked={fields.has_attachment}
                  onChange={(event) => set('has_attachment', event.target.checked)}
                />
                {t('filters.hasAttachment')}
              </label>
            </div>
            <div className="flex items-center justify-between gap-2 pt-1">
              {/* A saved search narrowed by the board search isn't saved again (see saveKanbanSearchColumn). */}
              {board && !scopedColumn?.query ? (
                // A saved search lives in one folder, so it needs a column picked above.
                // The reason it's disabled goes on a wrapper: a disabled button gets
                // no hover, so its own title may never show.
                <span
                  title={
                    !scopedColumn
                      ? t('kanban.actions.saveSearchNeedsColumn')
                      : empty
                        ? t('kanban.actions.saveSearchNeedsFields')
                        : undefined
                  }
                >
                  <Button
                    variant="ghost"
                    size="sm"
                    leftIcon={BookmarkPlus}
                    disabled={empty || !scopedColumn}
                    onClick={() => void save()}
                  >
                    {t('kanban.actions.saveSearchAsColumn')}
                  </Button>
                </span>
              ) : onSaveView && !board ? (
                <span title={empty ? t('kanban.actions.saveSearchNeedsFields') : undefined}>
                  <Button
                    variant="ghost"
                    size="sm"
                    leftIcon={BookmarkPlus}
                    disabled={empty}
                    onClick={() => void saveView()}
                  >
                    {t('views.saveSearch')}
                  </Button>
                </span>
              ) : (
                <span />
              )}
              <Button type="submit" size="sm">
                {submitLabel ?? t('kanban.actions.search')}
              </Button>
            </div>
          </Form>,
          anchor,
        )}
    </>
  )
}

export const inputClass =
  'min-w-0 flex-1 rounded-lg bg-app px-2 py-1.5 text-xs text-primary outline-none ring-1 ring-border focus:ring-accent'

/**
 * A labelled field. `menu` is for a control holding its own buttons: a
 * `<label>` would forward a click on one of them to the first, reopening a
 * menu the click just closed.
 */
export function Row({ label, menu = false, children }: { label: string; menu?: boolean; children: ReactNode }) {
  const Wrapper = menu ? 'div' : 'label'
  return (
    <Wrapper className="flex items-center gap-3">
      <span className="w-24 shrink-0 text-xs text-secondary">{label}</span>
      {children}
    </Wrapper>
  )
}

function FolderScopeToggle({ value, onChange }: { value: SearchScope; onChange: (scope: SearchScope) => void }) {
  const { t } = useTranslation()
  const options: { value: SearchScope; label: string }[] = [
    { value: 'folder', label: t('search.scope.folder') },
    { value: 'all', label: t('search.scope.all') },
  ]
  return (
    <div
      role="radiogroup"
      aria-label={t('search.scope.label')}
      className="flex min-w-0 flex-1 rounded-lg bg-app p-0.5 ring-1 ring-border"
    >
      {options.map((option) => {
        const active = value === option.value
        return (
          <button
            key={option.value}
            type="button"
            role="radio"
            aria-checked={active}
            onClick={() => onChange(option.value)}
            className={clsx(
              'flex-1 cursor-pointer rounded-md px-2 py-1 text-center text-xs font-medium transition-colors select-none',
              active ? 'bg-accent/15 text-accent' : 'text-secondary hover:text-primary',
            )}
          >
            {option.label}
          </button>
        )
      })}
    </div>
  )
}

/** "Search in": each column with its account's avatar, since a board can hold the same folder of several accounts. */
function ScopeSelect({
  value,
  onChange,
  columns,
}: {
  value: string
  onChange: (value: string) => void
  columns: KanbanColumn[]
}) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const containerRef = useRef<HTMLDivElement | null>(null)
  const columnLabel = useColumnLabel()

  useEffect(() => {
    if (!open) return
    const handleClickOutside = (event: MouseEvent) => {
      if (!containerRef.current?.contains(event.target as Node)) setOpen(false)
    }
    document.addEventListener('mousedown', handleClickOutside)
    return () => document.removeEventListener('mousedown', handleClickOutside)
  }, [open])

  useEscapeKey(() => setOpen(false), open)

  const selected = value === 'all' ? undefined : columns.find((column) => kanbanColumnKey(column) === value)
  const pick = (key: string) => {
    onChange(key)
    setOpen(false)
  }

  return (
    <div ref={containerRef} className="relative min-w-0 flex-1">
      <button
        type="button"
        onClick={() => setOpen(!open)}
        aria-expanded={open}
        className={clsx(inputClass, 'flex w-full cursor-pointer items-center gap-2 text-left')}
      >
        {selected ? <ColumnAvatar column={selected} size={16} /> : <Columns3 size={14} className="text-secondary" />}
        <ScopeText
          label={selected ? columnLabel(selected) : { folder: t('kanban.searchScope.allColumns'), account: '' }}
        />
        <ChevronDown
          size={12}
          className={clsx('shrink-0 text-secondary transition-transform duration-200', open && 'rotate-180')}
        />
      </button>
      {open && (
        <MenuSurface className="absolute top-full right-0 left-0 z-50 mt-1 max-h-72 overflow-y-auto shadow-xl shadow-black/10 dark:shadow-black/35">
          <ScopeOption selected={value === 'all'} onClick={() => pick('all')}>
            <Columns3 size={14} className="shrink-0 text-secondary" />
            <ScopeText
              label={{
                folder: t('kanban.searchScope.allColumns'),
                account: '',
              }}
            />
          </ScopeOption>
          {columns.map((column) => {
            const key = kanbanColumnKey(column)
            return (
              <ScopeOption key={key} selected={value === key} onClick={() => pick(key)}>
                <ColumnAvatar column={column} size={18} />
                <ScopeText label={columnLabel(column)} />
              </ScopeOption>
            )
          })}
        </MenuSurface>
      )}
    </div>
  )
}

function ScopeOption({ selected, onClick, children }: { selected: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={clsx(
        'flex w-full cursor-pointer items-center gap-2 rounded-lg px-2 py-1.5 text-left text-xs transition-colors select-none',
        selected ? 'bg-accent/10 text-accent' : 'text-primary hover:bg-hover',
      )}
    >
      {children}
    </button>
  )
}

function ScopeText({ label }: { label: { folder: string; account: string } }) {
  return (
    <span className="min-w-0 flex-1 truncate">
      {label.folder}
      {label.account && <span className="text-secondary"> · {label.account}</span>}
    </span>
  )
}
import { MenuSurface } from '../menu/MenuSurface'
import { Form } from '../field/Form'
