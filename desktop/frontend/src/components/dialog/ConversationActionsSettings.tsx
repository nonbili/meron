import { useLayoutEffect, useRef } from 'react'
import { DndContext, closestCenter } from '@dnd-kit/core'
import { restrictToVerticalAxis } from '@dnd-kit/modifiers'
import { SortableContext, arrayMove, useSortable, verticalListSortingStrategy } from '@dnd-kit/sortable'
import { CSS } from '@dnd-kit/utilities'
import { GripVertical } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import {
  CONVERSATION_FOOTER_ACTIONS,
  CONVERSATION_TOOLBAR_ACTIONS,
  DEFAULT_CONVERSATION_FOOTER_ACTIONS,
  DEFAULT_CONVERSATION_TOOLBAR,
  settings$,
} from '../../states/settings'
import type { ConversationFooterAction, ConversationToolbarAction } from '../../states/settings'
import { CONVERSATION_ACTION_META } from '../chat/conversationActions'
import { useTaskDragSensors } from '../tasks/taskDrag'
import { SettingsGroup, Switch } from './AccountSettingsRows'

type ActionId = ConversationToolbarAction | ConversationFooterAction

// Which thread actions the toolbar at the top of a conversation shows, and in
// what order.
export function ConversationToolbarSettings() {
  const { t } = useTranslation()
  return (
    <ActionList
      title={t('settings.appearance.conversationToolbar')}
      hint={t('settings.appearance.conversationToolbarHint')}
      all={CONVERSATION_TOOLBAR_ACTIONS}
      defaults={DEFAULT_CONVERSATION_TOOLBAR}
      chosen={useValue(settings$.conversationToolbar)}
      onChange={(actions) => settings$.conversationToolbar.set(actions)}
    />
  )
}

// The same for the buttons at the bottom, where the conversation-footer setting
// puts buttons there.
export function ConversationFooterSettings() {
  const { t } = useTranslation()
  return (
    <ActionList
      title={t('settings.appearance.conversationFooterButtons')}
      hint={t('settings.appearance.conversationFooterButtonsHint')}
      all={CONVERSATION_FOOTER_ACTIONS}
      defaults={DEFAULT_CONVERSATION_FOOTER_ACTIONS}
      chosen={useValue(settings$.conversationFooterActions)}
      onChange={(actions) => settings$.conversationFooterActions.set(actions)}
    />
  )
}

// The chosen actions come first, in their order, dragged by their handles; the
// rest follow in the app's own order, and a switch adds one to the end.
function ActionList<Id extends ActionId>({
  title,
  hint,
  all,
  defaults,
  chosen,
  onChange,
}: {
  title: string
  hint: string
  all: readonly Id[]
  defaults: Id[]
  chosen: Id[]
  onChange: (actions: Id[]) => void
}) {
  const { t } = useTranslation()
  const sensors = useTaskDragSensors()
  const others = all.filter((id) => !chosen.includes(id))
  const isDefault = chosen.length === defaults.length && chosen.every((id, at) => id === defaults[at])

  const move = (from: number, to: number) => {
    if (from < 0 || to < 0 || from >= chosen.length || to >= chosen.length || from === to) return
    onChange(arrayMove(chosen, from, to))
  }
  const toggle = (id: Id) => onChange(chosen.includes(id) ? chosen.filter((item) => item !== id) : [...chosen, id])

  return (
    <SettingsGroup title={title}>
      <div className="flex min-h-11 items-center gap-3 px-3.5 py-2">
        <p data-setting-title={title} className="min-w-0 flex-1 text-[0.6875rem] text-secondary">
          {hint}
        </p>
        {!isDefault && (
          <button
            type="button"
            onClick={() => onChange([...defaults])}
            className="shrink-0 cursor-pointer rounded-xl bg-hover px-2.5 py-1.5 text-[0.625rem] font-bold text-secondary transition-colors hover:bg-active hover:text-primary"
          >
            {t('common.resetToDefault')}
          </button>
        )}
      </div>
      <DndContext
        sensors={sensors}
        collisionDetection={closestCenter}
        modifiers={[restrictToVerticalAxis]}
        onDragEnd={({ active, over }) => {
          if (!over) return
          move(chosen.indexOf(active.id as Id), chosen.indexOf(over.id as Id))
        }}
      >
        <SortableContext items={chosen} strategy={verticalListSortingStrategy}>
          {chosen.map((id, at) => (
            <ActionRow key={id} id={id} at={at} pinned onMove={(to) => move(at, to)} onToggle={() => toggle(id)} />
          ))}
        </SortableContext>
      </DndContext>
      {others.map((id) => (
        <ActionRow key={id} id={id} at={-1} pinned={false} onToggle={() => toggle(id)} />
      ))}
    </SettingsGroup>
  )
}

// One action: its handle while pinned (the arrow keys move it too, as in the
// rules list, rather than dnd-kit's keyboard sensor, which would take Escape
// from the dialog), its icon and name, and the switch that pins it.
function ActionRow({
  id,
  at,
  pinned,
  onMove,
  onToggle,
}: {
  id: ActionId
  at: number
  pinned: boolean
  onMove?: (to: number) => void
  onToggle: () => void
}) {
  const { t } = useTranslation()
  const { listeners, setNodeRef, setActivatorNodeRef, transform, transition, isDragging } = useSortable({
    id,
    disabled: !pinned,
  })
  const handle = useRef<HTMLButtonElement | null>(null)
  const keepFocus = useRef(false)
  // Moving a row in the DOM can drop the focus it holds.
  useLayoutEffect(() => {
    if (keepFocus.current) handle.current?.focus()
    keepFocus.current = false
  }, [at])

  const meta = CONVERSATION_ACTION_META[id]
  const label = t(meta.labelKey)
  return (
    <div
      ref={pinned ? setNodeRef : undefined}
      style={
        pinned
          ? { transform: CSS.Translate.toString(transform), transition: isDragging ? 'none' : transition }
          : undefined
      }
      className={`flex min-h-11 items-center gap-2.5 px-3.5 py-2 ${isDragging ? 'relative z-10 bg-raised' : ''}`}
    >
      {pinned ? (
        <button
          ref={(node) => {
            handle.current = node
            setActivatorNodeRef(node)
          }}
          type="button"
          title={t('common.dragToReorder')}
          aria-label={t('common.dragToReorder')}
          aria-keyshortcuts="ArrowUp ArrowDown"
          className="-ml-1.5 flex h-6 w-4 shrink-0 cursor-grab touch-none items-center justify-center rounded text-secondary hover:text-primary active:cursor-grabbing"
          {...listeners}
          onKeyDown={(event) => {
            if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return
            event.preventDefault()
            keepFocus.current = true
            onMove?.(at + (event.key === 'ArrowUp' ? -1 : 1))
          }}
        >
          <GripVertical size={13} />
        </button>
      ) : (
        // Lines the unpinned rows up with the pinned ones' handles.
        <span className="-ml-1.5 w-4 shrink-0" />
      )}
      <meta.icon size={15} className="shrink-0 text-secondary" />
      <span className="min-w-0 flex-1 truncate text-xs text-primary">{label}</span>
      <Switch checked={pinned} onChange={onToggle} label={label} />
    </div>
  )
}
