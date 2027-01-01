import { useEffect, useMemo, useRef, useState } from 'react'
import { Camera, Mail, Rows3, Search, Users, X } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { writeBoardAvatarFile } from '../../lib/boardMedia'
import { useTranslation } from '../../lib/i18n'
import { pickImageFile } from '../../lib/nativeFilePicker'
import { readFileData } from '../../lib/readFileData'
import { editedInclude, viewAccountId, type CustomView } from '../../lib/customViews'
import { buildFolderTree } from '../../lib/folderTree'
import { isRssAccount } from '../../lib/threadActions'
import { accounts$, isLocalAccountId } from '../../states/accounts'
import { folderGone, saveCustomView } from '../../states/customViews'
import { kanbanColumnKey, openMailAccount } from '../../states/kanban'
import { mail$ } from '../../states/mail'
import { ensureAccountFolders } from '../../states/mailFolders'
import { showToast, ui$ } from '../../states/ui'
import { Avatar } from '../avatar/Avatar'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { Segmented, ToggleRow } from '../dialog/AccountSettingsRows'
import { AvatarCropDialog } from '../dialog/AvatarCropDialog'
import { Dialog } from '../dialog/Dialog'
import { RemoveImageBadge } from '../dialog/RemoveImageBadge'
import { TextInput } from '../field/Field'
import { Form } from '../field/Form'
import { useChatSourceGroups } from '../chats/useChatSourceGroups'
import { AccountSection } from '../kanban/AccountSection'
import { SearchOptions } from '../search/SearchOptions'

/** The view's picture: its image, or the icon the rail shows without one;
 *  picking one crops it as a board's. */
function ViewImage({
  id,
  name,
  avatarUrl,
  savedSearch,
  people,
  onChange,
}: {
  id: string
  name: string
  avatarUrl: string
  savedSearch: boolean
  people: boolean
  onChange: (url: string) => void
}) {
  const { t } = useTranslation()
  const [pendingFile, setPendingFile] = useState<File | null>(null)
  const [busy, setBusy] = useState(false)

  async function pick() {
    try {
      setPendingFile(await pickImageFile(t('views.chooseImage')))
    } catch (error) {
      showToast(error instanceof Error ? error.message : t('views.imageFailed'), 'error')
    }
  }

  async function saveCropped(file: File) {
    setBusy(true)
    try {
      const data = await readFileData(file)
      onChange(await writeBoardAvatarFile(id, { name: file.name, mime: file.type, data }))
      setPendingFile(null)
    } catch (error) {
      showToast(error instanceof Error ? error.message : t('views.imageFailed'), 'error')
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="group relative shrink-0">
      <button
        type="button"
        title={t('views.changeImage')}
        aria-label={t('views.changeImage')}
        disabled={busy}
        onClick={() => void pick()}
        className="relative block h-9 w-9 cursor-pointer overflow-hidden rounded-xl disabled:cursor-default"
      >
        {avatarUrl ? (
          <Avatar name={name} src={avatarUrl} size={36} className="!rounded-none" />
        ) : (
          <span className="flex h-full w-full items-center justify-center bg-accent/10 text-accent">
            {savedSearch ? <Search size={16} /> : people ? <Users size={17} /> : <Rows3 size={17} />}
          </span>
        )}
        <span className="absolute inset-0 flex items-center justify-center bg-black/45 opacity-0 transition-opacity group-hover:opacity-100">
          <Camera size={14} className="text-white" />
        </span>
      </button>
      {avatarUrl && <RemoveImageBadge label={t('views.removeImage')} disabled={busy} onRemove={() => onChange('')} />}
      {pendingFile && (
        // Portaled, but React still bubbles its keys to the view's form, whose
        // Ctrl+Enter would save the view mid-crop.
        <div className="contents" onKeyDown={(event) => event.stopPropagation()}>
          <AvatarCropDialog
            file={pendingFile}
            busy={busy}
            layer="z-[110]"
            onCancel={() => setPendingFile(null)}
            onSave={saveCropped}
          />
        </div>
      )}
    </div>
  )
}

/** Create a custom view, or edit `view`: its name, its image, the folders it
 *  lists and, for a saved search, the query their mail must match. `initial`
 *  fills in a new one, as saving a search does. */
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
  const grouping = view?.groupBy ?? ''
  const grouped = grouping === 'person' || grouping === 'personAccount'
  // A saved search lists the mail that matches, not people.
  const [people, setPeople] = useState(grouped && !view?.query?.trim())
  const [apart, setApart] = useState(grouping === 'personAccount')
  const [automated, setAutomated] = useState(!!view?.include?.includes('automated'))
  const [newsletters, setNewsletters] = useState(!!view?.include?.includes('newsletters'))
  // Kept while people are listed, for changing one's mind.
  const search = people ? '' : query.trim()
  const [avatarUrl, setAvatarUrl] = useState(view?.avatarUrl ?? '')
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

  const chatSources = useChatSourceGroups(true)
  const chatGroups = useMemo(
    () => chatSources.map((group) => ({ ...group, tree: buildFolderTree(group.folders) })),
    [chatSources],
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
      ...[...groups, ...chatGroups].flatMap(({ accountId, folders }) =>
        folders.map((folder) => ({ accountId, folderId: folder.id })),
      ),
    ]
    const picked = new Map(candidates.map((folder) => [kanbanColumnKey(folder), folder]))
    const folders = [...picked].filter(([key]) => selected.has(key)).map(([, folder]) => folder)
    // One this version doesn't know stays.
    const groupBy = people ? (apart ? 'personAccount' : 'person') : grouped ? '' : grouping
    const include = editedInclude(view?.include, { automated, newsletters })
    setSaving(true)
    try {
      await saveCustomView({ id, name, folders, query: search, groupBy, include, avatarUrl })
    } catch (error) {
      showToast(error instanceof Error ? error.message : String(error), 'error')
      setSaving(false)
      return
    }
    onClose()
    // An edited view on screen reloads by itself (useAppEffects).
    if (!view) {
      // A search on screen would narrow a new saved search, often to nothing:
      // it is the one just saved, or one the view now stands in for. Nor
      // does one it was made from say anything of people.
      if (people || query.trim() || initial?.query) ui$.query.set('')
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
          <div className="flex items-center gap-2">
            <ViewImage
              id={id}
              name={name}
              avatarUrl={avatarUrl}
              savedSearch={!!search}
              people={people}
              onChange={setAvatarUrl}
            />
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
          </div>
          <div className="mt-3">
            <Segmented
              fill
              label={t('views.lists')}
              value={people ? 'people' : 'messages'}
              options={[
                { value: 'messages', label: t('settings.sections.messages'), icon: <Mail size={13} /> },
                {
                  value: 'people',
                  label: t('views.people'),
                  icon: <Users size={13} />,
                  title: t('views.peopleHint'),
                },
              ]}
              onChange={(value) => setPeople(value === 'people')}
            />
          </div>
          {!people && (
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
          )}
        </div>
        {/* The options scroll with the folders, to leave those room in a low window. */}
        <div className="mt-1 min-h-0 flex-1 overflow-y-auto p-2 pt-0">
          {people && (
            <div className="-mx-1.5">
              {(apart || groups.filter(({ accountId }) => !isLocalAccountId(accountId)).length > 1) && (
                <ToggleRow
                  title={t('views.separateAccounts')}
                  hint={t('views.separateAccountsHint')}
                  checked={apart}
                  onChange={() => setApart(!apart)}
                />
              )}
              <ToggleRow
                title={t('views.includeAutomated')}
                hint={t('views.includeAutomatedHint')}
                checked={automated}
                onChange={() => setAutomated(!automated)}
              />
              <ToggleRow
                title={t('views.includeNewsletters')}
                hint={t('views.includeNewslettersHint')}
                checked={newsletters}
                onChange={() => setNewsletters(!newsletters)}
              />
            </div>
          )}
          <p className="px-2 pb-2 pt-2 text-[0.6875rem] font-medium text-secondary">
            {t(search ? 'views.searchFoldersHint' : people ? 'views.peopleFoldersHint' : 'views.foldersHint')}
          </p>
          {/* A saved search is one of mail. */}
          {[...groups, ...(search ? [] : chatGroups)].map((group) => (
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
