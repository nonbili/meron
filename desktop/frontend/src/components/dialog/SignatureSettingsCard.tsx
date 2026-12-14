import { useEffect, useRef, useState } from 'react'
import { ChevronRight, CodeXml, PenLine, Plus, Trash2 } from 'lucide-react'
import { EditorContent, useEditor } from '@tiptap/react'
import { StarterKit } from '@tiptap/starter-kit'
import { ComposerTextStyle } from '../../lib/composerTextStyle'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { settings$ } from '../../states/settings'
import { accounts$, setAccountSignature } from '../../states/accounts'
import {
  accountSignaturePayload,
  accountSignatures,
  savedSignatureHtml,
  unsupportedSignatureMarkup,
  type AccountSignatureDraft,
} from '../../lib/signature'
import type { Account, AccountSignature, NamedSignature } from '../../types'
import { showUndoToast } from '../../states/ui'
import { TextInput } from '../field/Field'
import { signatureOptionLabel } from '../composer/SignatureToggle'
import { ComposerToolbar, ToolbarButton } from '../composer/ComposerToolbar'
import { ResizableImage } from '../composer/composerImage'
import { ComposerLink } from '../composer/composerLink'
import { extractClipboardImages } from '../composer/composerHelpers'
import { SelectRow, SettingRow, SettingsGroup } from './AccountSettingsRows'

// Keystrokes shouldn't each cost a DB write (app-wide) or a bridge round trip
// (per account), so edits settle before they persist.
const SAVE_DEBOUNCE_MS = 600

/**
 * The rich-text editor behind both signature cards.
 *
 * Seeded once, from the `value` it mounts with: a save echoing back through
 * state must not yank the caret. Switching to another account remounts it (the
 * caller keys it by account id), and every save it reports carries the `owner`
 * it mounted with — the parent has already re-rendered for the new account by
 * the time this one's pending edit is flushed on unmount, so the text can only
 * be filed correctly if the editor says whose it is.
 */
function SignatureEditor({
  owner,
  value,
  onChange,
}: {
  owner: string
  value: string
  onChange: (html: string, owner: string) => void
}) {
  const { t } = useTranslation()
  const spellCheck = useValue(settings$.spellCheck)
  const saveTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const onChangeRef = useRef(onChange)
  onChangeRef.current = onChange

  // Captured at mount: this editor edits this subject's signature for its whole
  // life, whatever the parent has moved on to.
  const ownerRef = useRef(owner).current

  // Image files pasted or dropped in go in as data URLs: the composer's media
  // files are scratch copies, and a signature outlives any one draft. The
  // composer turns them into inline attachments when the mail is sent.
  //
  // `at` is where they go; without one they replace the selection, as any
  // paste does. All are read before any is inserted, so they land together
  // and in order rather than each at wherever the previous one left the caret.
  const insertImageFiles = async (files: File[], at?: number) => {
    const sources = await Promise.all(files.map(readAsDataUrl))
    if (!editor || editor.isDestroyed) return
    const images = sources.map((src, i) => ({ type: 'image', attrs: { src, alt: files[i].name } }))
    const chain = editor.chain().focus()
    if (at === undefined) chain.insertContent(images).run()
    // Reading is quick, but the document may still have changed under it.
    else chain.insertContentAt(Math.min(at, editor.state.doc.content.size), images).run()
  }

  const editor = useEditor({
    // The same image node as the composer's, so a signature with a logo or an
    // animated GIF lands in a draft exactly as it was written here.
    extensions: [
      StarterKit.configure({ link: false }),
      ComposerTextStyle,
      ComposerLink.configure({ openOnClick: false }),
      ResizableImage.configure({ allowBase64: true }),
    ],
    content: value,
    editorProps: {
      attributes: {
        class: 'tiptap-body focus:outline-none min-h-[110px] px-3.5 py-2.5 text-[0.8125rem] leading-relaxed',
        spellcheck: String(spellCheck),
      },
      handlePaste: (_view, event) => {
        // An image copied from a page comes with markup pointing at where it is
        // hosted; keeping that link beats embedding a copy of the file.
        if (/<img[\s>]/i.test(event.clipboardData?.getData('text/html') ?? '')) return false
        const files = extractClipboardImages(event.clipboardData)
        if (files.length === 0) return false
        event.preventDefault()
        void insertImageFiles(files)
        return true
      },
      handleDrop: (view, event, _slice, moved) => {
        if (moved || !event.dataTransfer) return false
        const files = extractClipboardImages(event.dataTransfer)
        if (files.length === 0) return false
        event.preventDefault()
        // Where the files were dropped, not the caret: that may be a selection
        // somewhere else entirely, which inserting there would overwrite.
        const at = view.posAtCoords({ left: event.clientX, top: event.clientY })?.pos
        if (at === undefined) return true
        void insertImageFiles(files, at)
        return true
      },
    },
    onUpdate: ({ editor }) => {
      clearTimeout(saveTimer.current)
      const html = savedSignatureHtml(editor.getHTML())
      saveTimer.current = setTimeout(() => onChangeRef.current(html, ownerRef), SAVE_DEBOUNCE_MS)
    },
  })

  // Flush a pending edit rather than dropping it when the editor unmounts (the
  // settings dialog closing, another account selected, the mode switched away
  // from Custom).
  useEffect(() => {
    return () => {
      if (!saveTimer.current) return
      clearTimeout(saveTimer.current)
      onChangeRef.current(savedSignatureHtml(editor?.getHTML() ?? ''), ownerRef)
    }
  }, [editor, ownerRef])

  useEffect(() => {
    editor?.view.dom.setAttribute('spellcheck', String(spellCheck))
  }, [editor, spellCheck])

  // The HTML being edited as source, or null while editing rich text. What the
  // textarea holds is the user's own text, left as typed; the editor is kept in
  // step behind it and is what gets saved, so a signature goes out exactly as a
  // composer will render it, whichever way it was written.
  //
  // Those can differ — the editor has no tables or arbitrary inline styles — so
  // the editor stays on screen under the source as a preview of what is saved,
  // with what is being dropped named above it.
  const [source, setSource] = useState<string | null>(null)
  const editingSource = source !== null
  const unsupported = source && editor ? unsupportedSignatureMarkup(source, editor.schema) : []

  // Read-only while previewing, so the only way to change the signature is the
  // source. No update event: nothing has changed that needs saving.
  useEffect(() => {
    editor?.setEditable(!editingSource, false)
  }, [editor, editingSource])

  const toggleSource = () => {
    if (!editor) return
    if (source !== null) {
      setSource(null)
      editor.commands.focus()
      return
    }
    setSource(savedSignatureHtml(editor.getHTML()))
  }

  const editSource = (html: string) => {
    setSource(html)
    editor?.commands.setContent(html)
  }

  if (!editor) return null

  const sourceToggle = (
    <ToolbarButton active={source !== null} onClick={toggleSource} title={t('settings.signature.editHtml')}>
      <CodeXml size={15} />
    </ToolbarButton>
  )

  // The group no longer clips (the Markdown help reaches past it), so a toolbar
  // at the top of the card rounds its own corners.
  return (
    <div className="first:[&>:first-child]:rounded-t-2xl">
      {source === null ? (
        <ComposerToolbar editor={editor} trailing={sourceToggle} />
      ) : (
        <div className="flex shrink-0 items-center justify-end border-b border-border bg-header px-3 py-1.5 select-none">
          {sourceToggle}
        </div>
      )}
      {source !== null && (
        <textarea
          aria-label={t('settings.signature.label')}
          value={source}
          onChange={(event) => editSource(event.target.value)}
          spellCheck={false}
          autoFocus
          className="block min-h-[110px] w-full resize-y bg-transparent px-3.5 py-2.5 font-mono text-[0.75rem] leading-relaxed text-primary focus:outline-none"
        />
      )}
      {source !== null && unsupported.length > 0 && (
        <p className="border-t border-border px-3.5 py-2 text-[0.6875rem] leading-relaxed text-amber-700/90 dark:text-amber-300/90">
          {t('settings.signature.unsupportedHtml', { markup: unsupported.join(', ') })}
        </p>
      )}
      {source !== null && (
        <p className="border-t border-border px-3.5 pt-2 text-[0.6875rem] text-secondary">
          {t('settings.signature.htmlPreview')}
        </p>
      )}
      <EditorContent editor={editor} aria-label={t('settings.signature.label')} />
    </div>
  )
}

function readAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(reader.result as string)
    reader.onerror = () => reject(reader.error)
    reader.readAsDataURL(file)
  })
}

/**
 * The app-wide signature. Inserted into new messages, forwards and replies
 * opened in the full composer, for every account that doesn't override it.
 */
export function SignatureSettingsSection() {
  const { t } = useTranslation()
  const signature = useValue(settings$.signature)

  return (
    <SettingsGroup title={t('settings.sections.signature')} overflowVisible>
      <SignatureEditor owner="app" value={signature} onChange={(html) => settings$.signature.set(html)} />
      <p className="px-3.5 py-2 text-[0.6875rem] text-secondary">{t('settings.signature.hint')}</p>
    </SettingsGroup>
  )
}

/** Separates the account from the signature in an editor's owner. */
const OWNER_SEPARATOR = '\u0000'

function signatureDraft(account: Account): AccountSignatureDraft {
  const { signatures, defaultId } = accountSignatures(account.signature)
  return { mode: account.signature?.mode ?? 'global', signatures, defaultId }
}

/** The signature a new message starts with, as the select names it. */
const SIGNATURE_VALUE_PREFIX = 'sig:'

function newSignatureId(): string {
  return crypto.randomUUID()
}

/**
 * Per-account signatures: any number of named ones, and what new messages and
 * replies start with — one of them, the app-wide signature, or none. The
 * composer offers the others. A signature's text is kept whatever the account
 * starts with, so flipping away and back doesn't lose it.
 */
export function AccountSignatureCard({ account }: { account: Account }) {
  const { t } = useTranslation()
  const [state, setState] = useState(() => signatureDraft(account))
  // The signature whose editor is open.
  const [editing, setEditing] = useState<string | undefined>(() => {
    const seeded = signatureDraft(account)
    return seeded.defaultId ?? seeded.signatures[0]?.id
  })
  // Re-seed during the render that brings a new account in, not in an effect:
  // an effect leaves one render where this card still holds the previous
  // account's text, which a save landing in that window would write to the
  // account now selected.
  const [seededFor, setSeededFor] = useState(account.id)
  const stateRef = useRef(state)
  if (seededFor !== account.id) {
    const seeded = signatureDraft(account)
    setSeededFor(account.id)
    setState(seeded)
    stateRef.current = seeded
    setEditing(seeded.defaultId ?? seeded.signatures[0]?.id)
  }
  const accountRef = useRef(account.id)
  accountRef.current = account.id
  // Signatures deleted while their undo is still on offer, by owner (account
  // and signature id): an edit the editor flushes after the delete lands here,
  // so undoing brings the signature back as it was last typed.
  const deleted = useRef(new Map<string, { signature: NamedSignature; index: number }>())

  const save = async (next: AccountSignatureDraft) => {
    stateRef.current = next
    setState(next)
    const owner = account.id
    const stored = await setAccountSignature(owner, accountSignaturePayload(next))
    // A rejected write is rolled back in accounts state; this card holds its own
    // copy, so without this it would keep showing a choice that never persisted.
    if (stored || owner !== accountRef.current) return
    const current = accounts$.peek().find((acc) => acc.id === owner)
    if (current) {
      const seeded = signatureDraft(current)
      stateRef.current = seeded
      setState(seeded)
    }
  }

  // Text flushed by an editor is filed against the account and signature that
  // editor was opened for: the parent may have moved on to another account by
  // the time it arrives (the editor flushes on unmount), so that account's
  // stored signatures are patched instead of this card's.
  const saveEditorHtml = (html: string, owner: string) => {
    const [accountId, signatureId] = owner.split(OWNER_SEPARATOR)
    const patch = (draft: AccountSignatureDraft): AccountSignatureDraft => ({
      ...draft,
      signatures: draft.signatures.map((sig) => (sig.id === signatureId ? { ...sig, html } : sig)),
    })
    const target =
      accountId === accountRef.current
        ? stateRef.current
        : (() => {
            const past = accounts$.peek().find((acc) => acc.id === accountId)
            return past ? signatureDraft(past) : undefined
          })()
    if (!target) return
    if (!target.signatures.some((sig) => sig.id === signatureId)) {
      // Deleted while its edit was settling: kept for an undo.
      const removed = deleted.current.get(owner)
      if (removed) removed.signature = { ...removed.signature, html }
      return
    }
    if (accountId === accountRef.current) void save(patch(target))
    else void setAccountSignature(accountId, accountSignaturePayload(patch(target)))
  }

  const { mode, signatures, defaultId } = state
  const label = (sig: NamedSignature, index: number) => signatureOptionLabel({ key: sig.id, name: sig.name, index }, t)

  const add = () => {
    const current = stateRef.current
    const id = newSignatureId()
    const name = t('composer.signature.untitled', {
      n: current.signatures.length + 1,
    })
    const signatures = [...current.signatures, { id, name, html: '' }]
    // The first signature an account gets is what it starts with.
    const first = current.signatures.length === 0 && current.mode !== 'none'
    void save(first ? { mode: 'custom', signatures, defaultId: id } : { ...current, signatures })
    setEditing(id)
  }

  const remove = (id: string) => {
    const before = stateRef.current
    const index = before.signatures.findIndex((sig) => sig.id === id)
    if (index < 0) return
    const signatures = before.signatures.filter((sig) => sig.id !== id)
    let next: AccountSignatureDraft = { ...before, signatures }
    if (before.defaultId === id) {
      // The account started with this one: the next takes its place, and an
      // account left without any sends none rather than the app's.
      const fallback = signatures[0]?.id
      next = fallback
        ? { ...next, defaultId: fallback }
        : { mode: before.mode === 'custom' ? 'none' : before.mode, signatures }
    }
    const owner = account.id
    const key = `${owner}${OWNER_SEPARATOR}${id}`
    deleted.current.set(key, { signature: before.signatures[index], index })
    void save(next)
    if (editing === id) setEditing(next.defaultId ?? signatures[0]?.id)
    showUndoToast(t('settings.signature.deleted', { name: label(before.signatures[index], index) }), () => {
      const removed = deleted.current.get(key)
      if (!removed) return
      deleted.current.delete(key)
      // Only the deleted signature comes back, into the list as it is now:
      // edits made since the delete stay. What the account starts with goes
      // back too, unless it has been changed since.
      const restore = (current: AccountSignatureDraft): AccountSignatureDraft => {
        if (current.signatures.some((sig) => sig.id === id)) return current
        const list = [...current.signatures]
        list.splice(Math.min(removed.index, list.length), 0, removed.signature)
        const untouched = current.mode === next.mode && current.defaultId === next.defaultId
        return before.defaultId === id && untouched
          ? { mode: before.mode, signatures: list, defaultId: id }
          : { ...current, signatures: list }
      }
      if (accountRef.current !== owner) {
        const stored = accounts$.peek().find((acc) => acc.id === owner)
        if (stored) void setAccountSignature(owner, accountSignaturePayload(restore(signatureDraft(stored))))
        return
      }
      void save(restore(stateRef.current))
      setEditing(id)
    })
  }

  const rename = (id: string, name: string) => {
    const current = stateRef.current
    void save({
      ...current,
      signatures: current.signatures.map((sig) => (sig.id === id ? { ...sig, name } : sig)),
    })
  }

  // A custom account with nothing to send (a blank signature saved by an older
  // build) sends none, so that is what it shows.
  const startValue = mode === 'custom' ? (defaultId ? `${SIGNATURE_VALUE_PREFIX}${defaultId}` : 'none') : mode
  const startWith = (value: string) => {
    const current = stateRef.current
    if (value.startsWith(SIGNATURE_VALUE_PREFIX)) {
      void save({
        ...current,
        mode: 'custom',
        defaultId: value.slice(SIGNATURE_VALUE_PREFIX.length),
      })
    } else {
      void save({ ...current, mode: value as AccountSignature['mode'] })
    }
  }

  return (
    <SettingsGroup title={t('settings.sections.signature')} overflowVisible>
      <SelectRow
        icon={<PenLine size={15} />}
        title={t('settings.signature.startWith')}
        hint={t('settings.signature.startWithHint')}
        value={startValue}
        options={[
          { value: 'global', label: t('settings.signature.modeGlobal') },
          { value: 'none', label: t('settings.signature.modeNone') },
          ...signatures.map((sig, index) => ({
            value: `${SIGNATURE_VALUE_PREFIX}${sig.id}`,
            label: label(sig, index),
          })),
        ]}
        onChange={startWith}
      />
      <SettingRow
        title={t('settings.signature.accountSignatures')}
        hint={t('settings.signature.accountSignaturesHint')}
        control={
          <button
            type="button"
            onClick={add}
            className="flex items-center gap-1 text-xs font-semibold text-accent hover:underline cursor-pointer"
          >
            <Plus size={12} /> {t('settings.signature.add')}
          </button>
        }
      />
      {signatures.map((sig, index) => {
        const open = editing === sig.id
        return (
          <div key={sig.id}>
            <div className="flex items-center gap-2 px-3.5 py-2">
              <button
                type="button"
                onClick={() => setEditing(open ? undefined : sig.id)}
                aria-expanded={open}
                aria-label={t('settings.signature.edit', {
                  name: label(sig, index),
                })}
                className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-secondary transition-colors hover:bg-active cursor-pointer"
              >
                <ChevronRight size={13} className={open ? 'rotate-90 transition-transform' : 'transition-transform'} />
              </button>
              <TextInput
                type="text"
                value={sig.name}
                placeholder={label({ ...sig, name: '' }, index)}
                aria-label={t('settings.signature.name')}
                maxLength={200}
                onChange={(event) => rename(sig.id, event.target.value)}
                className="min-w-0 flex-1 font-semibold"
              />
              {mode === 'custom' && defaultId === sig.id && (
                <span className="shrink-0 text-[0.6875rem] text-secondary">{t('settings.signature.default')}</span>
              )}
              <button
                type="button"
                onClick={() => remove(sig.id)}
                className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-secondary transition-colors hover:bg-active cursor-pointer"
                aria-label={t('settings.signature.delete', {
                  name: label(sig, index),
                })}
              >
                <Trash2 size={13} />
              </button>
            </div>
            {open && (
              <SignatureEditor
                key={`${account.id}${OWNER_SEPARATOR}${sig.id}`}
                owner={`${account.id}${OWNER_SEPARATOR}${sig.id}`}
                value={sig.html}
                onChange={saveEditorHtml}
              />
            )}
          </div>
        )
      })}
    </SettingsGroup>
  )
}
