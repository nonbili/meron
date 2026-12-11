import { CalendarClock, ChevronDown, Paperclip, Image as ImageIcon, RefreshCw, Send, Type } from 'lucide-react'
import { useRef, useState } from 'react'
import { useTranslation } from '../../lib/i18n'
import { sendShortcutLabel } from '../../states/settings'
import { IconButton } from '../button/IconButton'
import type { RecipientKeys } from '../../lib/crypto'
import { EncryptToggle } from '../crypto/EncryptToggle'
import { SignToggle } from '../crypto/SignToggle'
import type { SignatureSwitch } from '../../lib/signature'
import { SignatureToggle, type SignatureChoices } from './SignatureToggle'
import { useScheduledTranslation } from '../scheduled/labels'
import { sendPresets } from '../scheduled/presets'
import { MenuItem } from '../menu/MenuItem'
import { MenuSurface } from '../menu/MenuSurface'
import { HoverTips } from '../tooltip/HoverTips'
import { useDismissOnOutside } from '../menu/useDismissOnOutside'

type SaveStatus = 'idle' | 'saving' | 'saved' | 'error'

// One cloud for both save states, so only the mark inside it changes when a
// save finishes: lucide's cloud-upload, with its arrow swapped for a check
// mark of the same footprint (lucide's own cloud-check sits 2px lower).
// Nudged down 1px: centred by its box, the cloud read high next to the
// lowercase of "Discard" (measured on Linux, 2x).
function CloudStatusIcon({ saved, size }: { saved: boolean; size: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="translate-y-px"
    >
      <path d="M4 14.899A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.5 8.242" />
      {saved ? (
        <path d="m8.5 17 2.5 2.5 5-5.5" />
      ) : (
        <g className="animate-pulse">
          <path d="M12 13v8" />
          <path d="m8 17 4-4 4 4" />
        </g>
      )}
    </svg>
  )
}

// The composer's bottom action bar: attach/inline-image buttons, the rich/plain
// toggle, autosave status and the Discard/Send buttons.
export function ComposerFooter({
  rich,
  sending,
  saveStatus,
  saveError,
  canSend,
  encryption,
  signing,
  signature,
  onPickFiles,
  onPickInlineImages,
  onToggleRich,
  onDiscard,
  onSubmit,
  onSchedule,
}: {
  rich: boolean
  sending: boolean
  saveStatus: SaveStatus
  saveError?: string
  canSend: boolean
  /** The end-to-end encryption toggle, when the account can encrypt. */
  encryption?: {
    keys: RecipientKeys | null
    on: boolean
    sensitive?: 'reply' | 'forward'
    /** The body holds decrypted text (an unfolded quote): locked on. */
    bodyIsDecrypted?: boolean
    /** A draft saved encrypted came back: guarded, switched off only on purpose. */
    encryptedDraft?: boolean
    /** Switched off by the user before (in the quick reply). */
    offByUser?: boolean
    hasRecipients?: boolean
    onChange: (on: boolean, byUser?: boolean) => void
  }
  /** The OpenPGP sign switch, when the account's key is in use. */
  signing?: {
    on: boolean
    encrypted: boolean
    onChange: (on: boolean) => void
  }
  /** The signature switch, when the account sends a signature (or the body still holds one). */
  signature?: {
    state: SignatureSwitch
    /** The account's signature as plain text, for the tooltip. */
    text: string
    onChange: (on: boolean) => void
    /** Which signature to send, for an account with a choice of them. */
    choices?: SignatureChoices
  }
  onPickFiles: () => void
  onPickInlineImages: () => void
  onToggleRich: () => void
  onDiscard: () => void
  onSubmit: () => void
  /** Send later: at `time` (epoch seconds) for a preset, or with no time to pick one. */
  onSchedule?: (time?: number) => void
}) {
  const { t } = useTranslation()
  const draftAutosaveFailed = t('composer.status.draftAutosaveFailed')
  const sendTone = !canSend
    ? 'cursor-not-allowed bg-hover text-secondary/70 shadow-none'
    : 'bg-accent text-accent-label shadow-md shadow-accent/15 hover:bg-accent-hover hover:text-accent-hover-label hover:shadow-lg hover:shadow-accent/20 active:scale-98 cursor-pointer'
  const saved = saveStatus === 'saved'
  const saveStatusLabel = saved
    ? t('composer.status.savedToServer')
    : saveStatus === 'saving'
      ? t('composer.status.savingDraft')
      : ''

  return (
    <HoverTips className="shrink-0 border-t border-border/60 bg-chat select-none">
      {/* A save error gets a row of its own: beside the buttons, a narrow pane
          truncated it before the part that says what to do. */}
      {saveStatus === 'error' && (
        <p
          className="line-clamp-2 break-words px-4 pt-2 text-[0.6875rem] font-medium text-rose-500 select-text"
          title={saveError || draftAutosaveFailed}
        >
          {saveError || draftAutosaveFailed}
        </p>
      )}
      {/* Both groups wrap, so a narrow pane moves Send to its own line
          instead of clipping it. */}
      <div className="flex flex-wrap items-center justify-between gap-2 px-4 py-2.5">
        <div className="flex flex-wrap items-center gap-1">
          <IconButton
            icon={Paperclip}
            iconSize={16}
            label={t('composer.actions.attachFiles')}
            radius="xl"
            size="md"
            onClick={onPickFiles}
          />
          {rich && (
            <IconButton
              icon={ImageIcon}
              iconSize={16}
              label={t('composer.actions.insertInlineImage')}
              radius="xl"
              size="md"
              onClick={onPickInlineImages}
            />
          )}
          {encryption && (
            <EncryptToggle
              size="md"
              keys={encryption.keys}
              on={encryption.on}
              sensitive={encryption.sensitive}
              bodyIsDecrypted={encryption.bodyIsDecrypted}
              encryptedDraft={encryption.encryptedDraft}
              offByUser={encryption.offByUser}
              hasRecipients={encryption.hasRecipients}
              onChange={encryption.onChange}
            />
          )}
          {signing && (
            <SignToggle size="md" on={signing.on} encrypted={signing.encrypted} onChange={signing.onChange} />
          )}
          {signature && (
            <SignatureToggle
              size="md"
              state={signature.state}
              signature={signature.text}
              onChange={signature.onChange}
              choices={signature.choices}
            />
          )}
          <button
            onClick={onToggleRich}
            className={`flex h-8 items-center gap-1.5 whitespace-nowrap rounded-xl px-2.5 text-[0.6875rem] font-semibold transition-colors cursor-pointer ${
              rich ? 'bg-accent/10 text-accent' : 'text-secondary hover:bg-hover'
            }`}
            title={rich ? t('composer.actions.switchToPlainText') : t('composer.actions.switchToRichText')}
          >
            <Type size={15} />
            {rich ? t('composer.modes.richText') : t('composer.modes.plainText')}
          </button>
        </div>
        <div className="ml-auto flex items-center gap-3">
          {/* Saving and saved are icons, not words: spelled out, the status
            wrapped onto three lines whenever the composer sat in a narrow pane. */}
          {/* Always mounted, with only its text changing: screen readers announce
            changes inside a live region, not a region that appears already filled. */}
          <span role="status" className="sr-only">
            {saveStatusLabel}
          </span>
          {saveStatusLabel && (
            <span
              title={saveStatusLabel}
              className={`flex shrink-0 items-center ${saved ? 'text-emerald-500' : 'text-secondary'}`}
            >
              <CloudStatusIcon saved={saved} size={16} />
            </span>
          )}
          <button
            onClick={onDiscard}
            disabled={sending}
            className="shrink-0 whitespace-nowrap rounded-xl px-4 py-2 text-xs font-semibold text-secondary transition-colors hover:bg-hover cursor-pointer disabled:opacity-50"
          >
            {t('buttons.discard')}
          </button>
          <div className="flex shrink-0 items-stretch">
            <button
              onClick={onSubmit}
              disabled={!canSend}
              title={t('composer.actions.sendWithShortcut', {
                shortcut: sendShortcutLabel('mod_enter'),
              })}
              className={`flex items-center justify-center gap-1.5 py-2 pl-5 text-xs font-bold transition-all ${
                onSchedule ? 'rounded-l-xl pr-4' : 'rounded-xl pr-5'
              } ${sendTone}`}
            >
              {sending ? <RefreshCw size={12} className="animate-spin" /> : <Send size={12} />}
              <span>{t('buttons.send')}</span>
            </button>
            {onSchedule && <SendLaterMenu disabled={!canSend} tone={sendTone} onSchedule={onSchedule} />}
          </div>
        </div>
      </div>
    </HoverTips>
  )
}

/**
 * The arrow half of the Send button: send later at a preset time, or pick one.
 * Opens upward, as the footer sits at the bottom of the composer.
 */
function SendLaterMenu({
  disabled,
  tone,
  onSchedule,
}: {
  disabled: boolean
  tone: string
  onSchedule: (time?: number) => void
}) {
  const scheduled = useScheduledTranslation()
  const [open, setOpen] = useState(false)
  const container = useRef<HTMLDivElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const menu = useRef<HTMLDivElement>(null)
  const close = () => {
    if (container.current?.contains(document.activeElement)) trigger.current?.focus()
    setOpen(false)
  }
  useDismissOnOutside(open, (target) => container.current?.contains(target as Node) ?? false, close)
  const choose = (time?: number) => {
    close()
    onSchedule(time)
  }
  const format = new Intl.DateTimeFormat(undefined, {
    weekday: 'short',
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
  })
  // Arrow keys walk the items, wrapping, as in any menu.
  const moveFocus = (step: number) => {
    const items = [...(menu.current?.querySelectorAll<HTMLButtonElement>('button') ?? [])]
    const index = items.indexOf(document.activeElement as HTMLButtonElement)
    items[(index + step + items.length) % items.length]?.focus()
  }
  return (
    <div ref={container} className="relative flex">
      <button
        ref={trigger}
        type="button"
        disabled={disabled}
        aria-label={scheduled('sendOptions')}
        title={scheduled('sendLater')}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        onKeyDown={(event) => {
          if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
            event.preventDefault()
            setOpen(true)
            requestAnimationFrame(() => moveFocus(event.key === 'ArrowDown' ? 1 : -1))
          }
        }}
        className={`flex items-center rounded-r-xl border-l border-accent-label/25 px-2 transition-all ${tone}`}
      >
        <ChevronDown size={14} />
      </button>
      {open && (
        <MenuSurface
          ref={menu}
          role="menu"
          aria-label={scheduled('sendLater')}
          className="absolute end-0 bottom-full z-50 mb-1 min-w-64 p-1"
          onKeyDown={(event) => {
            if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
              event.preventDefault()
              moveFocus(event.key === 'ArrowDown' ? 1 : -1)
            }
          }}
        >
          <div className="px-2.5 pt-1.5 pb-1 text-[0.6875rem] font-semibold text-secondary">
            {scheduled('sendLater')}
          </div>
          {sendPresets().map((preset) => (
            <MenuItem
              key={preset.key}
              label={scheduled(preset.key)}
              trailing={<span className="shrink-0 text-secondary">{format.format(preset.at)}</span>}
              onClick={() => choose(Math.floor(preset.at.getTime() / 1000))}
            />
          ))}
          <MenuItem icon={<CalendarClock size={14} />} label={scheduled('pickTime')} onClick={() => choose()} />
        </MenuSurface>
      )}
    </div>
  )
}
