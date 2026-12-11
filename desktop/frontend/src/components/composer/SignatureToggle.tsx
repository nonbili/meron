import { useRef, useState } from 'react'
import { Check, PenLine, PenOff } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { APP_SIGNATURE_KEY, signatureToText, type SignatureOption, type SignatureSwitch } from '../../lib/signature'
import { MenuSurface } from '../menu/MenuSurface'
import { useDismissOnOutside } from '../menu/useDismissOnOutside'
import { menuItemClass } from '../menu/menuStyles'

/** The signatures a message can pick from, when there is more than one way to sign it. */
export type SignatureChoices = {
  options: SignatureOption[]
  /** The option the message carries, or null for none. */
  selected: string | null
  /** Pick an option, or null to send no signature. */
  onSelect: (key: string | null) => void
}

/** How a signature option is named in the composer and in settings. */
export function signatureOptionLabel(
  option: Pick<SignatureOption, 'key' | 'name' | 'index'>,
  t: ReturnType<typeof useTranslation>['t'],
): string {
  if (option.name) return option.name
  if (option.key === APP_SIGNATURE_KEY) return t('composer.signature.appSignature')
  return t('composer.signature.untitled', { n: option.index + 1 })
}

/**
 * The signature switch of the quick reply and the full composer: shows whether
 * the account's signature goes out with this message (the tooltip holds the
 * signature itself) and turns it on or off for this message only. Disabled
 * when the body's signature is not one the app can take out — edited, or a
 * reopened draft's that isn't the account's current one.
 *
 * An account with several signatures gets a menu instead: which of them this
 * message goes out with, or none.
 *
 * Not lucide's `Signature` icon: CryptoBadge uses it for OpenPGP-signed mail,
 * and beside the lock it would read as "this message is signed with my key".
 */
export function SignatureToggle({
  state,
  signature,
  onChange,
  choices,
  size = 'sm',
}: {
  state: SignatureSwitch
  /** The account's signature as plain text, for the tooltip. */
  signature: string
  onChange: (on: boolean) => void
  choices?: SignatureChoices
  size?: 'sm' | 'md'
}) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const ref = useRef<HTMLDivElement>(null)
  useDismissOnOutside(
    open,
    (target) => Boolean(ref.current?.contains(target as Node)),
    () => setOpen(false),
  )
  const on = state === 'on'
  const selected = on ? choices?.options.find((option) => option.key === choices.selected) : undefined
  const label =
    state === 'unmanaged'
      ? t('composer.signature.unmanaged')
      : choices
        ? selected
          ? t('composer.signature.chosen', {
              name: signatureOptionLabel(selected, t),
            })
          : on
            ? t('composer.signature.on')
            : t('composer.signature.choose')
        : on
          ? t('composer.signature.on')
          : t('composer.signature.off')
  // The lock's box beside it (EncryptToggle), at either size.
  const box = size === 'md' ? 'h-8 w-8 rounded-xl' : 'h-7 w-7 rounded-lg'
  const iconSize = 15
  // On looks like the lock when it's on (EncryptToggle); off and not switchable
  // take the grey of the attachment and full-editor buttons beside it.
  const tone = on ? 'text-accent bg-accent/10' : 'text-secondary enabled:hover:bg-active enabled:hover:text-primary'
  const className = `flex ${box} shrink-0 items-center justify-center transition-colors enabled:cursor-pointer disabled:opacity-50 ${tone}`
  const icon = on ? <PenLine size={iconSize} strokeWidth={2.4} /> : <PenOff size={iconSize} />

  if (!choices) {
    return (
      <button
        type="button"
        role="switch"
        aria-checked={on}
        aria-label={label}
        aria-description={signature || undefined}
        title={signature ? `${label}\n\n${signature}` : label}
        disabled={state === 'unmanaged'}
        onClick={() => onChange(!on)}
        className={className}
      >
        {icon}
      </button>
    )
  }

  const pick = (key: string | null) => {
    setOpen(false)
    choices.onSelect(key)
  }
  const item = (key: string | null, text: string, checked: boolean, preview?: string) => (
    <button
      key={key ?? ''}
      type="button"
      role="menuitemradio"
      aria-checked={checked}
      title={preview || undefined}
      onClick={() => pick(key)}
      className={menuItemClass}
    >
      <span className="flex w-4 shrink-0 justify-center">{checked && <Check size={14} />}</span>
      <span className="min-w-0 flex-1 truncate">{text}</span>
    </button>
  )
  return (
    <div ref={ref} className="relative shrink-0">
      <button
        type="button"
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-description={on ? signature || undefined : undefined}
        title={on && signature ? `${label}\n\n${signature}` : label}
        disabled={state === 'unmanaged'}
        onClick={() => setOpen(!open)}
        className={className}
      >
        {icon}
      </button>
      {open && (
        <MenuSurface
          role="menu"
          aria-label={t('composer.signature.menu')}
          className="absolute bottom-full left-0 z-50 mb-1 flex max-h-80 w-56 flex-col overflow-y-auto p-1.5"
        >
          {item(null, t('composer.signature.none'), !on)}
          {choices.options.map((option) =>
            item(
              option.key,
              signatureOptionLabel(option, t),
              on && option.key === choices.selected,
              signatureToText(option.html),
            ),
          )}
        </MenuSurface>
      )}
    </div>
  )
}
