import { useEffect, useMemo, useRef, useState } from 'react'
import { Search, X } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { viewAccountId, type CustomView } from '../../lib/customViews'
import { buildFolderTree } from '../../lib/folderTree'
import { isRssAccount } from '../../lib/threadActions'
import { accounts$, isLocalAccountId } from '../../states/accounts'
import { folderGone, saveCustomView } from '../../states/customViews'
import { kanbanColumnKey, openMailAccount } from '../../states/kanban'
import { mail$ } from '../../states/mail'
import { ensureAccountFolders } from '../../states/mailFolders'
import { showToast, ui$ } from '../../states/ui'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { Dialog } from '../dialog/Dialog'
import { TextInput } from '../field/Field'
import { Form } from '../field/Form'
import { AccountSection } from '../kanban/AccountSection'
import { SearchOptions } from '../search/SearchOptions'

/** Create a custom view, or edit `view`: its name, the folders it lists and,
 *  for a saved search, the query their mail must match. `initial` fills in a
 *  new one, as saving a search does. */
export function CustomViewDialog({
  view,
  initial,
  onClose,
}: {
  view?: CustomView
  initial?: Partial<Omit<CustomView, 'id'>>
  onClose: () => void
}) {
  const { t } = useTranslation()
  const accounts = useValue(accounts$)
  const foldersByAccount = useValue(mail$.foldersByAccount)
  // Kept across a failed save, so trying again doesn't add a second view.
  const [id] = useState(() => view?.id ?? globalThis.crypto.randomUUID())
  const [saving, setSaving] = useState(false)
  const [name, setName] = useState(view?.name ?? initial?.name ?? t('views.defaultName'))
  const [query, setQuery] = useState(view?.query ?? initial?.query ?? '')
  const queryRef = useRef<HTMLDivElement | null>(null)
  const queryInputRef = useRef<HTMLInputElement | null>(null)
  const [selected, setSelected] = useState(
    () => new Set((view?.folders ?? initial?.folders ?? []).map(kanbanColumnKey)),
  )

  useEffect(() => {
    // A fresh list: saving drops folders it does not have (folderGone).
    for (const account of accounts) void ensureAccountFolders(account.id, { forceRefresh: true })
  }, [accounts])

  const groups = useMemo(
    () =>
      accounts
        .filter((account) => !isRssAccount(account, account.id))
        .map((account) => {
          const folders = foldersByAccount[account.id] ?? []
          return {
            accountId: account.id,
            label: account.display_name || account.email,
            avatarUrl: account.avatar_url,
            isRSS: false,
            folders,
            tree: buildFolderTree(folders),
          }
        }),
    [accounts, foldersByAccount],
  )

  function toggle(keys: string[], next: boolean) {
    setSelected((current) => {
      const updated = new Set(current)
      for (const key of keys) {
        if (next) updated.add(key)
        else updated.delete(key)
      }
      return updated
    })
  }

  async function save() {
    if (!name.trim() || selected.size === 0 || saving) return
    // Folders already in the view stay even if their account's list has not
    // loaded, or the account has not reached this device yet. One deleted on the
    // server goes: it has no row here to untick. Local folders can be another
    // desktop's, so those stay.
    const candidates = [
      ...(view?.folders ?? []).filter((folder) => isLocalAccountId(folder.accountId) || !folderGone(folder)),
      ...groups.flatMap(({ accountId, folders }) => folders.map((folder) => ({ accountId, folderId: folder.id }))),
    ]
    const picked = new Map(candidates.map((folder) => [kanbanColumnKey(folder), folder]))
    const folders = [...picked].filter(([key]) => selected.has(key)).map(([, folder]) => folder)
    setSaving(true)
    try {
      await saveCustomView({ id, name, folders, query })
    } catch (error) {
      showToast(error instanceof Error ? error.message : String(error), 'error')
      setSaving(false)
      return
    }
    onClose()
    // An edited view on screen reloads by itself (useAppEffects).
    if (!view) {
      // A search on screen would narrow a new saved search, often to nothing:
      // it is the one just saved, or one the view now stands in for.
      if (query.trim()) ui$.query.set('')
      openMailAccount(viewAccountId(id))
    }
  }

  const title = view ? t('views.edit') : t('views.add')
  return (
    <Dialog
      onClose={onClose}
      aria-label={title}
      backdropClassName="z-[100] dark:bg-black/40 backdrop-blur-none"
      // Not clipped: the search options form can reach past a short dialog.
      className="max-w-md rounded-2xl"
    >
      <Form
        className="flex max-h-[80vh] flex-col"
        onSubmit={(event) => {
          event.preventDefault()
          void save()
        }}
      >
        <div className="flex shrink-0 items-center justify-between border-b border-border px-4 py-3">
          <h2 className="text-sm font-bold text-primary">{title}</h2>
          <IconButton icon={X} label={t('buttons.close')} size="sm" radius="lg" onClick={onClose} />
        </div>
        <div className="shrink-0 px-4 pt-3">
          <TextInput
            autoFocus
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder={t('views.name')}
            aria-label={t('views.name')}
            fieldSize="md"
            surface="app"
            className="w-full font-semibold"
          />
          <div ref={queryRef} className="relative mt-2 flex items-center gap-1">
            <Search size={14} className="pointer-events-none absolute left-2.5 text-secondary" />
            <TextInput
              ref={queryInputRef}
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder={t('views.queryPlaceholder')}
              aria-label={t('views.query')}
              fieldSize="md"
              surface="app"
              className="w-full pl-8"
            />
            <SearchOptions
              query={query}
              anchorRef={queryRef}
              onSearch={setQuery}
              onDismiss={() => queryInputRef.current?.focus()}
              submitLabel={t('buttons.done')}
            />
          </div>
          <p className="pt-3 text-[0.6875rem] font-medium text-secondary">
            {t(query.trim() ? 'views.searchFoldersHint' : 'views.foldersHint')}
          </p>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto p-2">
          {groups.map((group) => (
            <AccountSection key={group.accountId} group={group} selected={selected} onToggle={toggle} />
          ))}
        </div>
        <div className="flex shrink-0 items-center justify-end gap-2 border-t border-border px-4 py-3">
          <Button variant="ghost" size="sm" onClick={onClose}>
            {t('buttons.cancel')}
          </Button>
          <Button variant="primary" size="sm" type="submit" disabled={!name.trim() || selected.size === 0 || saving}>
            {t('buttons.done')}
          </Button>
        </div>
      </Form>
    </Dialog>
  )
}
