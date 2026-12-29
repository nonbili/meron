import { useMemo, useState } from 'react'
import { CheckCheck, Copy, Users } from 'lucide-react'
import { openContact } from '../../states/contacts'
import { useTranslation } from '../../lib/i18n'
import { copyText } from '../../lib/native'

import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { MenuItem } from '../menu/MenuItem'
import { useMenuKeys } from '../menu/useMenuKeys'
import { parseAddressList, type AddressItem } from './messageHelpers'

/** The menu of an address and what is behind it, drawn outside the panel they belong to. */
export const ADDRESS_MENU = '[data-address-menu], .address-menu-backdrop'

/** One address: a click copies it without its name, a right click offers the rest. */
export function AddressPill({
  name,
  original,
  email,
  showContactAction = true,
}: AddressItem & { showContactAction?: boolean }) {
  const { t } = useTranslation()
  const [copied, setCopied] = useState(false)
  const [menu, setMenu] = useState<{ x: number; y: number; keyboard: true } | null>(null)
  const { trigger, items, onKeyDown, giveBack } = useMenuKeys(menu)
  // A feed's sender has no address to copy alone.
  const hasAddress = email.includes('@')
  const address = hasAddress ? email : original
  const copyLabel = t(hasAddress ? 'chat.copyEmailAddress' : 'chat.copyFullAddress')
  const canOpenContact = showContactAction && hasAddress

  const open = (x: number, y: number) => setMenu({ x, y, keyboard: true })
  const close = () => {
    giveBack()
    setMenu(null)
  }

  const copy = (text: string) => {
    copyText(text).catch(() => undefined)
    setCopied(true)
    setTimeout(() => setCopied(false), 2000)
  }

  return (
    <span
      className="inline-flex max-w-full items-center gap-0.5"
      onContextMenu={(event) => {
        event.preventDefault()
        event.stopPropagation()
        // The menu key may come without a place.
        const { left, bottom } = event.currentTarget.getBoundingClientRect()
        const placed = event.clientX !== 0 || event.clientY !== 0
        open(placed ? event.clientX : left, placed ? event.clientY : bottom)
      }}
    >
      <button
        ref={trigger}
        type="button"
        aria-keyshortcuts="ArrowDown"
        // Not every keyboard has a menu key.
        onKeyDown={(event) => {
          if (event.key !== 'ArrowDown') return
          event.preventDefault()
          event.stopPropagation()
          const { left, bottom } = event.currentTarget.getBoundingClientRect()
          open(left, bottom)
        }}
        onClick={(event) => {
          event.stopPropagation()
          copy(address)
        }}
        className="group relative inline-flex max-w-[180px] min-w-0 items-center gap-1 rounded-md border border-accent/10 bg-accent/5 px-2 py-1 text-[0.625rem] font-normal text-primary outline-none transition-all duration-150 hover:border-accent/25 hover:bg-accent/10 active:scale-[0.98] dark:bg-accent/15 dark:hover:bg-accent/25 cursor-pointer select-none"
        aria-label={copyLabel}
        title={`${copyLabel}\n${original}`}
      >
        <span className="min-w-0 truncate font-semibold">{name}</span>

        <span className="opacity-0 group-hover:opacity-75 transition-opacity duration-150 shrink-0 text-accent">
          {copied ? <CheckCheck size={10} className="text-emerald-500" /> : <Copy size={10} />}
        </span>
      </button>
      {canOpenContact && (
        <button
          type="button"
          title={t('contacts.open')}
          aria-label={t('contacts.open')}
          className="rounded p-1 text-secondary hover:bg-accent/10 hover:text-accent cursor-pointer"
          onClick={(event) => {
            event.stopPropagation()
            openContact({ name, addr: email })
          }}
        >
          <Users size={12} />
        </button>
      )}
      {menu && (
        <FloatingContextMenu
          x={menu.x}
          y={menu.y}
          onClose={close}
          overlay
          dataAttribute="data-address-menu"
          overlayClassName="address-menu-backdrop fixed inset-0 z-[80]"
          className="fixed z-[81] min-w-[180px] bg-header shadow-xl"
          // Portals bubble through the React tree, to a clickable header.
          onClick={(event) => event.stopPropagation()}
          onContextMenu={(event) => {
            event.preventDefault()
            event.stopPropagation()
          }}
        >
          <div
            ref={items}
            onKeyDown={(event) => {
              // From the pill, Tab goes on to what follows it.
              if (event.key === 'Tab') close()
              onKeyDown(event)
              // Not for the conversations behind it.
              if (event.key.startsWith('Arrow')) event.stopPropagation()
            }}
          >
            <MenuItem
              icon={<Copy size={13} className="text-accent" />}
              label={copyLabel}
              onClick={() => {
                copy(address)
                close()
              }}
            />
            {hasAddress && name !== address && (
              <MenuItem
                icon={<Copy size={13} className="text-accent" />}
                label={t('chat.copyFullAddress')}
                onClick={() => {
                  copy(original)
                  close()
                }}
              />
            )}
            {canOpenContact && (
              <MenuItem
                icon={<Users size={13} className="text-accent" />}
                label={t('contacts.open')}
                onClick={() => {
                  close()
                  openContact({ name, addr: email })
                }}
              />
            )}
          </div>
        </FloatingContextMenu>
      )}
    </span>
  )
}

export function AddressRow({
  label,
  rawList,
  showContactAction = true,
}: {
  label: string
  rawList: string
  showContactAction?: boolean
}) {
  const { t } = useTranslation()
  const items = useMemo(() => parseAddressList(rawList), [rawList])
  const [expanded, setExpanded] = useState(false)

  if (items.length === 0) return null

  const threshold = 6
  const showMore = items.length > threshold
  const visibleItems = expanded || !showMore ? items : items.slice(0, threshold)

  return (
    <div className="grid grid-cols-[56px_minmax(0,1fr)] items-start gap-2 text-[0.65625rem]">
      <span className="mt-1.5 shrink-0 whitespace-nowrap text-[0.5625rem] font-semibold uppercase tracking-wider text-secondary/70">
        {label}:
      </span>
      <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1">
        {visibleItems.map((item, idx) => (
          <AddressPill key={idx} {...item} showContactAction={showContactAction} />
        ))}
        {showMore && (
          <button
            type="button"
            onClick={() => setExpanded(!expanded)}
            className="inline-flex min-w-0 items-center justify-center rounded-md bg-accent/10 px-2 py-1 text-[0.5625rem] font-bold text-accent outline-none transition-colors duration-150 hover:bg-accent/20 dark:bg-accent/25 dark:hover:bg-accent/35 cursor-pointer select-none"
          >
            {expanded ? t('common.showLess') : t('common.moreCount', { count: items.length - threshold })}
          </button>
        )}
      </div>
    </div>
  )
}
