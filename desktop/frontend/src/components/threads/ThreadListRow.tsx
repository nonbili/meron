import { memo, type DragEvent, type MouseEvent, type RefObject } from 'react'
import type { Account, Message } from '../../types'
import { offscreenRowClass } from '../../lib/offscreenRow'
import { ThreadListItem } from './ThreadListItem'

/** What the list does for its rows. The object stays the same between renders,
 * so that new handlers don't redraw every row. */
export type ThreadRowActions = {
  select: (thread: Message, event: MouseEvent<HTMLButtonElement>) => void
  keep: (thread: Message) => void
  openMenu: (thread: Message, event: MouseEvent) => void
  startDrag: (thread: Message, event: DragEvent<HTMLDivElement>) => void
}

// Memoized: a click, a read mark or a sync redraws the rows it changes, not all
// of a list that grows as older mail is read. A changed thread is a new object.
export const ThreadListRow = memo(function ThreadListRow({
  thread,
  actions,
  selectedRef,
  active,
  badgeAccount,
  folderLabel,
  menuOpen,
  draggable,
  bulkSelectable,
  bulkSelected,
}: {
  thread: Message
  actions: ThreadRowActions
  /** Holds the row while it is the active one. */
  selectedRef: RefObject<HTMLDivElement | null>
  active: boolean
  badgeAccount?: Account
  folderLabel?: string
  menuOpen: boolean
  draggable: boolean
  bulkSelectable: boolean
  bulkSelected: boolean
  /** Today, as the row's date is written by it: a new day redraws the rows. */
  today: string
}) {
  return (
    <ThreadListItem
      thread={thread}
      className={`border-b border-border/40 ${offscreenRowClass}`}
      active={active}
      badgeAccount={badgeAccount}
      folderLabel={folderLabel}
      contextMenuOpen={menuOpen}
      rootRef={active ? selectedRef : undefined}
      draggable={draggable}
      onDragStart={(event) => actions.startDrag(thread, event)}
      bulkSelectable={bulkSelectable}
      bulkSelected={bulkSelected}
      onSelect={(event) => actions.select(thread, event)}
      onKeep={() => actions.keep(thread)}
      onContextMenu={(event) => actions.openMenu(thread, event)}
    />
  )
})
