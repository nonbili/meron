import { useState } from 'react'
import { CheckCheck, Rows3, Search, Settings2, Trash2, Users } from 'lucide-react'
import { closestCenter, DndContext, KeyboardSensor, PointerSensor, useSensor, useSensors } from '@dnd-kit/core'
import { restrictToVerticalAxis } from '@dnd-kit/modifiers'
import {
  SortableContext,
  sortableKeyboardCoordinates,
  useSortable,
  verticalListSortingStrategy,
} from '@dnd-kit/sortable'
import { CSS } from '@dnd-kit/utilities'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { Avatar } from '../avatar/Avatar'
import { isPeopleView, isSavedSearch, viewAccountId, viewUnread, type CustomView } from '../../lib/customViews'
import { moveCustomView, removeCustomView } from '../../states/customViews'
import { openMailAccount } from '../../states/kanban'
import { chatsUnread } from '../../states/chats'
import { mail$ } from '../../states/mail'
import { people$ } from '../../states/people'
import { markViewRead } from '../../states/mailFlags'
import { settings$ } from '../../states/settings'
import { confirmAction } from '../../states/ui'
import { CustomViewDialog } from './CustomViewDialog'
import { RailContextMenu, RailMenuItem } from './RailContextMenu'
import { railIndicator, railTileShape } from './SortableRailItems'
import { UnreadCountBadge } from './UnreadCountBadge'

const POINTER_OPTIONS = { activationConstraint: { distance: 8 } }
const KEYBOARD_OPTIONS = { coordinateGetter: sortableKeyboardCoordinates }

function ViewTile({
  view,
  active,
  shortcut,
  onMenu,
}: {
  view: CustomView
  active: boolean
  shortcut?: string
  onMenu: (x: number, y: number) => void
}) {
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: view.id })
  const unread = useValue(() =>
    settings$.showUnreadAccountBadge.get()
      ? (isPeopleView(view)
          ? (people$.unread[viewAccountId(view.id)].get() ?? 0)
          : viewUnread(view, mail$.foldersByAccount.get())) + (isSavedSearch(view) ? 0 : chatsUnread(view.folders))
      : 0,
  )
  return (
    <div
      ref={setNodeRef}
      style={{
        transform: CSS.Translate.toString(transform),
        transition: isDragging ? 'none' : transition,
        opacity: isDragging ? 0.5 : undefined,
      }}
      {...attributes}
      {...listeners}
      aria-label={view.name}
      onClick={() => openMailAccount(viewAccountId(view.id))}
      onContextMenu={(event) => {
        event.preventDefault()
        event.stopPropagation()
        onMenu(event.clientX, event.clientY)
      }}
      className="group relative flex w-full cursor-pointer justify-center"
      title={view.name + (view.query ? `\n${view.query}` : '') + (shortcut ? ` (${shortcut})` : '')}
    >
      {railIndicator(active)}
      <div className="relative">
        {view.avatarUrl ? (
          <div
            data-tooltip-anchor
            className={`flex h-10 w-10 items-center justify-center overflow-hidden ${railTileShape(active)} ${
              active ? '' : 'opacity-75 group-hover:opacity-100'
            }`}
          >
            <Avatar name={view.name} src={view.avatarUrl} size={40} className="!rounded-none pointer-events-none" />
          </div>
        ) : (
          <div
            data-tooltip-anchor
            className={`flex h-10 w-10 items-center justify-center ${railTileShape(active)} ${
              active
                ? 'bg-accent text-accent-label'
                : 'bg-sidenav-ink/10 text-sidenav-ink/60 group-hover:bg-sidenav-ink/20 group-hover:text-sidenav-ink'
            }`}
          >
            {isSavedSearch(view) ? (
              <Search size={18} />
            ) : isPeopleView(view) ? (
              <Users size={19} />
            ) : (
              <Rows3 size={19} />
            )}
          </div>
        )}
        <UnreadCountBadge count={unread} />
      </div>
    </div>
  )
}

/** The rail's custom views, in the user's order, with their menu. */
export function CustomViewRail({
  activeAccount,
  shortcut,
}: {
  /** The account on screen, '' while something else (a board, the calendar) is. */
  activeAccount: string
  shortcut: (id: string) => string | undefined
}) {
  const { t } = useTranslation()
  const views = useValue(settings$.customViews)
  const [menu, setMenu] = useState<{ view: CustomView; x: number; y: number } | null>(null)
  const [editing, setEditing] = useState<CustomView | null>(null)
  const sensors = useSensors(useSensor(PointerSensor, POINTER_OPTIONS), useSensor(KeyboardSensor, KEYBOARD_OPTIONS))

  async function confirmRemove(view: CustomView) {
    const confirmed = await confirmAction({
      title: t('views.deleteTitle'),
      message: t('views.deleteMessage', { name: view.name }),
      confirmLabel: t('buttons.delete'),
      tone: 'danger',
    })
    if (confirmed) removeCustomView(view.id)
  }

  return (
    <div className="flex w-full flex-col items-center gap-3">
      <DndContext
        sensors={sensors}
        collisionDetection={closestCenter}
        modifiers={[restrictToVerticalAxis]}
        onDragEnd={({ active, over }) => {
          if (!over || active.id === over.id) return
          const index = (id: unknown) => views.findIndex((view) => view.id === id)
          moveCustomView(index(active.id), index(over.id))
        }}
      >
        <SortableContext items={views.map((view) => view.id)} strategy={verticalListSortingStrategy}>
          {views.map((view) => (
            <ViewTile
              key={view.id}
              view={view}
              active={activeAccount === viewAccountId(view.id)}
              shortcut={shortcut(view.id)}
              onMenu={(x, y) => setMenu({ view, x, y })}
            />
          ))}
        </SortableContext>
      </DndContext>
      {menu && (
        <RailContextMenu x={menu.x} y={menu.y} onClose={() => setMenu(null)}>
          {/* A saved search marks only the matches it shows, from its own list. One
          that lists people leaves out much of the mail in its folders. */}
          {!isSavedSearch(menu.view) && !isPeopleView(menu.view) && (
            <RailMenuItem
              icon={<CheckCheck size={13} className="text-secondary" />}
              label={t('threads.actions.markAllAsRead')}
              onClick={() => {
                setMenu(null)
                void markViewRead(viewAccountId(menu.view.id))
              }}
            />
          )}
          <RailMenuItem
            icon={<Settings2 size={13} className="text-secondary" />}
            label={t('views.edit')}
            onClick={() => {
              setMenu(null)
              setEditing(menu.view)
            }}
          />
          <div className="my-1 border-t border-border" />
          <RailMenuItem
            icon={<Trash2 size={13} />}
            label={t('views.delete')}
            danger
            onClick={() => {
              setMenu(null)
              void confirmRemove(menu.view)
            }}
          />
        </RailContextMenu>
      )}
      {editing && <CustomViewDialog view={editing} onClose={() => setEditing(null)} />}
    </div>
  )
}
