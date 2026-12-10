import { useState } from 'react'
import { X, Rss, Trash2, Copy, Check } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { feedInboxName } from '../../lib/threadActions'
import { clsx } from '../../lib/utils'
import { Dialog } from './Dialog'
import { copyText } from '../../lib/native'
import { removeFeed, renameFeed, setFeedFolder } from '../../states/feeds'
import { mail$ } from '../../states/mail'
import { showToast, ui$ } from '../../states/ui'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { SelectInput, TextInput } from '../field/Field'

export function FeedEditDialog() {
  const { t } = useTranslation()
  const feed = useValue(ui$.editFeed)
  const [confirming, setConfirming] = useState(false)
  const [deleting, setDeleting] = useState(false)
  const [copied, setCopied] = useState(false)
  // The dialog is mounted per feed, so the feed's listed name seeds the field.
  const listed = feed?.title ?? feed?.name ?? ''
  const [name, setName] = useState(listed)
  const [saving, setSaving] = useState(false)
  const filed = feed?.folder ?? ''
  const [folder, setFolder] = useState(filed)
  // The account's folders to pick from, its Inbox ("Feed") first: no folder.
  const accountId = feed?.threadId.slice(0, Math.max(0, feed.threadId.indexOf('#rss#'))) ?? ''
  const accountFolders = useValue(mail$.foldersByAccount[accountId]) ?? []
  const inboxName = feedInboxName(accountFolders.find((row) => row.role === 'inbox'))
  const folderNames = accountFolders.filter((row) => row.role === 'folder').map((row) => row.name)
  // A folder the list has not loaded yet still shows as the one it is in.
  if (filed && !folderNames.includes(filed)) folderNames.unshift(filed)

  const onClose = () => {
    if (deleting || saving) return
    ui$.editFeed.set(null)
  }

  if (!feed) return null

  const onCopy = async () => {
    if (!feed.url) return
    await copyText(feed.url)
    setCopied(true)
    setTimeout(() => setCopied(false), 1500)
  }

  const renamed = name.trim() !== listed.trim()
  const refiled = folder !== filed
  // One save for both: the folder first, quietly, then the name, whose own
  // toast says it is saved.
  const onSave = async () => {
    if (saving || (!renamed && !refiled)) return
    setSaving(true)
    try {
      if (refiled) {
        await setFeedFolder(feed.threadId, folder, { quiet: true })
        // Saved: should the rename fail, the dialog stays open on the folder
        // the feed is in now.
        ui$.editFeed.set({ ...feed, folder })
      }
      // Renaming closes the dialog once it is saved, and keeps it open (and
      // the typed name) when it fails.
      if (renamed) {
        await renameFeed(feed.threadId, name.trim())
      } else {
        ui$.editFeed.set(null)
        showToast(t('feeds.toast.folderChanged'))
      }
    } catch (error) {
      showToast(error instanceof Error ? error.message : t('feeds.toast.failedToChangeFolder'), 'error')
    } finally {
      setSaving(false)
    }
  }

  const onDelete = async () => {
    if (deleting) return
    if (!confirming) {
      setConfirming(true)
      return
    }
    setDeleting(true)
    await removeFeed(feed.threadId)
    setDeleting(false)
  }

  return (
    <Dialog
      onClose={onClose}
      dismissible={!deleting && !saving}
      closeOnBackdrop={false}
      aria-label={feed.name}
      className="max-w-md p-6 flex flex-col gap-5"
    >
      {/* Header */}
      <div className="flex items-start justify-between gap-4">
        <div className="flex items-center gap-3 min-w-0">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-2xl bg-accent/10 text-accent">
            <Rss size={17} />
          </div>
          <div className="min-w-0">
            <h2 className="text-[0.9375rem] font-bold tracking-tight leading-tight truncate">{feed.name}</h2>
            <p className="text-[0.65625rem] text-secondary mt-1 font-medium truncate">
              {feed.url || t('feeds.manageSubscription')}
            </p>
          </div>
        </div>
        <IconButton icon={X} iconSize={15} label={t('buttons.close')} size="sm" onClick={onClose} />
      </div>

      {/* Name in the list */}
      <div className="flex flex-col gap-2">
        <label className="text-[0.6875rem] font-semibold text-secondary px-1">{t('feeds.name')}</label>
        <div className="flex items-center gap-2">
          <TextInput
            fieldSize="lg"
            surface="hover"
            value={name}
            onChange={(event) => setName(event.target.value)}
            onKeyDown={(event) => {
              // Enter that confirms an IME conversion is not a submit.
              if (event.nativeEvent.isComposing || event.keyCode === 229) return
              if (event.key === 'Enter') void onSave()
            }}
            disabled={saving}
            className="flex-1"
          />
        </div>
        <p className="text-[0.65625rem] text-secondary px-1 leading-relaxed font-medium">{t('feeds.nameHint')}</p>
      </div>

      {/* Folder */}
      <div className="flex flex-col gap-2">
        <label className="text-[0.6875rem] font-semibold text-secondary px-1">{t('feeds.folder')}</label>
        <SelectInput
          fieldSize="lg"
          surface="hover"
          value={folder}
          onChange={(event) => setFolder(event.target.value)}
          disabled={saving}
        >
          <option value="">{inboxName}</option>
          {folderNames.map((name) => (
            <option key={name} value={name}>
              {name}
            </option>
          ))}
        </SelectInput>
      </div>

      {/* Feed URL */}
      {feed.url && (
        <div className="flex flex-col gap-2">
          <label className="text-[0.6875rem] font-semibold text-secondary px-1">{t('feeds.url')}</label>
          <div className="flex items-center gap-2 rounded-xl bg-hover px-3 py-2">
            <span className="flex-1 min-w-0 truncate text-[0.6875rem] font-medium text-primary">{feed.url}</span>
            <button
              onClick={onCopy}
              className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg hover:bg-active text-secondary transition-colors cursor-pointer"
              title={copied ? t('common.copied') : t('feeds.copyUrl')}
            >
              {copied ? <Check size={14} className="text-emerald-500" /> : <Copy size={14} />}
            </button>
          </div>
        </div>
      )}

      {/* Footer: deleting is there, but quiet; saving leads. */}
      <div className="flex items-center justify-between gap-2 select-none">
        <button
          onClick={onDelete}
          disabled={deleting || saving}
          title={t('feeds.deleteHint')}
          className={clsx(
            'flex items-center gap-1.5 rounded-lg px-2 py-1.5 text-xs font-semibold transition-colors cursor-pointer disabled:opacity-50',
            confirming ? 'bg-rose-500/10 text-rose-500' : 'text-secondary hover:text-rose-500',
          )}
        >
          <Trash2 size={13} />
          <span>{confirming ? t('feeds.actions.confirmDelete') : t('feeds.actions.deleteFeed')}</span>
        </button>
        <div className="flex items-center gap-2">
          <Button variant="ghost" onClick={onClose} disabled={deleting || saving}>
            {t('buttons.cancel')}
          </Button>
          <Button onClick={onSave} disabled={saving || deleting || (!renamed && !refiled)}>
            {t('buttons.save')}
          </Button>
        </div>
      </div>
    </Dialog>
  )
}
