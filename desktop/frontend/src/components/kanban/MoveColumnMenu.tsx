import { useEffect, useRef, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import { ChevronRight, Columns3, FolderInput } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { kanbanColumnKey, moveKanbanColumnToBoard, type KanbanColumn } from '../../states/kanban'
import { settings$ } from '../../states/settings'
import { showToast } from '../../states/ui'
import { IconButton } from '../button/IconButton'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { MenuItem } from '../menu/MenuItem'
import { flyoutClass, useFlyoutPosition } from '../threads/ThreadMoveCopyItems'

const FLYOUT_WIDTH = 230
// Long enough to cross the gap to the flyout, whose edge the row doesn't touch.
const CLOSE_DELAY_MS = 200

type Props = { boardId: string; column: KanbanColumn }

function useOtherBoards(boardId: string) {
  return useValue(settings$.kanbanBoards).filter((board) => board.id !== boardId)
}

/** The other boards to move a column to. One that has it already can't be picked. */
function BoardRows({ boardId, column, close }: Props & { close: () => void }) {
  const { t } = useTranslation()
  const entry = kanbanColumnKey(column)
  return useOtherBoards(boardId).map((board) => {
    const taken = board.columns.some((item) => kanbanColumnKey(item) === entry)
    const name = board.name || t('kanban.board.defaultName')
    return (
      <MenuItem
        key={board.id}
        className="disabled:cursor-not-allowed disabled:opacity-50"
        disabled={taken}
        icon={<Columns3 size={13} className="shrink-0 text-secondary" />}
        label={
          <span className="min-w-0 truncate" title={taken ? t('kanban.columns.alreadyThere') : name}>
            {name}
          </span>
        }
        onClick={() => {
          close()
          if (moveKanbanColumnToBoard(boardId, column, board.id)) showToast(t('common.movedTo', { place: name }))
        }}
      />
    )
  })
}

/** The "Move to" row of a column's menu, with the other boards in a flyout.
 *  Nothing while there is only one board. */
export function MoveColumnItem({ boardId, column, close }: Props & { close: () => void }) {
  const { t } = useTranslation()
  const boards = useOtherBoards(boardId)
  const [open, setOpen] = useState(false)
  const anchorRef = useRef<HTMLDivElement | null>(null)
  const position = useFlyoutPosition(open, anchorRef, FLYOUT_WIDTH)
  const closing = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  useEffect(() => () => clearTimeout(closing.current), [])
  if (boards.length === 0) return null

  return (
    <div
      ref={anchorRef}
      onMouseEnter={() => {
        clearTimeout(closing.current)
        setOpen(true)
      }}
      onMouseLeave={() => {
        closing.current = setTimeout(() => setOpen(false), CLOSE_DELAY_MS)
      }}
    >
      <MenuItem
        icon={<FolderInput size={13} className="shrink-0 text-secondary" />}
        label={t('threads.actions.moveTo')}
        submenuOpen={open}
        trailing={<ChevronRight size={13} className="text-secondary" />}
        onClick={() => setOpen(true)}
      />
      {open && position && (
        <FloatingContextMenu
          x={position.x}
          y={position.y}
          className={`${flyoutClass} w-[230px]`}
          dataAttribute="data-thread-context-menu"
        >
          <BoardRows boardId={boardId} column={column} close={close} />
        </FloatingContextMenu>
      )}
    </div>
  )
}

/** The same as a button, for a column of chats, which has no menu. */
export function MoveColumnButton({ boardId, column }: Props) {
  const { t } = useTranslation()
  const boards = useOtherBoards(boardId)
  const anchorRef = useRef<HTMLDivElement | null>(null)
  const [at, setAt] = useState<{ x: number; y: number } | null>(null)
  if (boards.length === 0) return null

  return (
    <div ref={anchorRef}>
      <IconButton
        icon={FolderInput}
        iconSize={14}
        label={t('threads.actions.moveTo')}
        size="sm"
        radius="lg"
        onClick={() => {
          const rect = anchorRef.current?.getBoundingClientRect()
          if (rect) setAt({ x: rect.left, y: rect.bottom + 4 })
        }}
      />
      {at && (
        <FloatingContextMenu
          x={at.x}
          y={at.y}
          onClose={() => setAt(null)}
          overlay
          className="fixed z-50 max-h-[calc(100vh-1rem)] w-[230px] overflow-y-auto"
        >
          <BoardRows boardId={boardId} column={column} close={() => setAt(null)} />
        </FloatingContextMenu>
      )}
    </div>
  )
}
