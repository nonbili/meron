import { Columns3, FolderOpen, Info, Plus, RefreshCw, Rows3, Settings, SquareChevronRight } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { openEmlFile } from '../../lib/eml'
import { showToast } from '../../states/ui'
import { syncMail } from '../../states/mail'
import { openCommandPalette, ui$ } from '../../states/ui'
import { mailboxesAddable } from '../../states/accounts'
import { formatShortcut, isMac, type ShortcutId } from '../../lib/shortcuts'
import { MenuItem } from '../menu/MenuItem'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'

/** The chord a menu row triggers, so the keystroke is learnable from the menu. */
function Hint({ id }: { id: ShortcutId }) {
  const parts = formatShortcut(id)
  if (!parts.length) return null
  return <kbd className="shrink-0 text-[0.625rem] font-normal text-secondary/60">{parts.join(isMac ? '' : '+')}</kbd>
}

/**
 * Popover with common app actions. Shared by the desktop side navigation 3-dot menu and
 * the narrow-window thread-list header. `placement` flips the panel above
 * ("up") or below ("down") the anchor.
 */
export function QuickSettingsMenu({
  anchor,
  onAddView,
  onAddKanbanBoard,
  onClose,
}: {
  anchor: { x: number; y: number; placement: 'up' | 'down' }
  onAddView?: () => void
  onAddKanbanBoard?: () => void
  onClose: () => void
}) {
  const { t } = useTranslation()
  const busy = useValue(ui$.busy)
  const addable = useValue(mailboxesAddable)

  return (
    <FloatingContextMenu
      x={anchor.x}
      y={anchor.placement === 'up' ? anchor.y - 4 : anchor.y + 4}
      placement={anchor.placement}
      onClose={onClose}
      overlay
      className="fixed z-50 max-h-[calc(100dvh-16px)] w-60 overflow-y-auto rounded-lg p-2"
      onContextMenu={(e) => {
        e.preventDefault()
        e.stopPropagation()
      }}
    >
      <MenuItem
        icon={<SquareChevronRight size={13} className="text-secondary" />}
        label={t('palette.label')}
        trailing={<Hint id="palette.open" />}
        onClick={() => {
          onClose()
          openCommandPalette()
        }}
      />
      <MenuItem
        icon={<FolderOpen size={13} className="text-secondary" />}
        label={t('eml.open')}
        trailing={<Hint id="eml.open" />}
        onClick={() => {
          onClose()
          void openEmlFile().catch((error) => showToast(String(error), 'error'))
        }}
      />
      {addable && (
        <MenuItem
          icon={<Plus size={13} className="text-secondary" />}
          label={t('accounts.actions.addAccount')}
          onClick={() => {
            ui$.setupOpen.set(true)
            onClose()
          }}
        />
      )}
      {onAddView && (
        <MenuItem
          icon={<Rows3 size={13} className="text-secondary" />}
          label={t('views.add')}
          onClick={() => {
            onAddView()
            onClose()
          }}
        />
      )}
      {onAddKanbanBoard && (
        <MenuItem
          icon={<Columns3 size={13} className="text-secondary" />}
          label={t('kanban.actions.addBoard')}
          onClick={() => {
            onAddKanbanBoard()
            onClose()
          }}
        />
      )}
      <MenuItem
        icon={<RefreshCw size={13} className={busy ? 'animate-spin text-accent' : 'text-secondary'} />}
        label={busy ? t('threads.actions.syncing') : t('threads.actions.syncMailbox')}
        trailing={<Hint id="mail.sync" />}
        onClick={() => syncMail()}
      />
      <MenuItem
        icon={<Settings size={13} className="text-secondary" />}
        label={t('settings.label')}
        trailing={<Hint id="settings.open" />}
        onClick={() => {
          ui$.settingsOpen.set(true)
          onClose()
        }}
      />
      <MenuItem
        icon={<Info size={13} className="text-secondary" />}
        label={t('about.title')}
        onClick={() => {
          ui$.aboutOpen.set(true)
          onClose()
        }}
      />
    </FloatingContextMenu>
  )
}
