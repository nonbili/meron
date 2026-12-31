import { afterEach, beforeEach, expect, it } from 'bun:test'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { settings$ } from '../../states/settings'
import { ThreadActionsMenu } from '../threads/ThreadActionsMenu'
import { MoveColumnItem } from './MoveColumnMenu'

const inbox = { accountId: 'acc1', folderId: 'INBOX' }

const openMenu = () => {
  const view = render(
    <ThreadActionsMenu
      filterMode="all"
      onFilterChange={() => {}}
      hasUnread={false}
      onMarkAllRead={() => {}}
      onRemove={() => {}}
      moveItem={(close) => <MoveColumnItem boardId="b1" column={inbox} close={close} />}
    />,
  )
  fireEvent.click(view.getByTitle('Thread actions'))
  return view
}

beforeEach(() => {
  settings$.kanbanBoards.set([
    { id: 'b1', name: 'Mail', columns: [inbox] },
    { id: 'b2', name: 'Work', columns: [] },
    { id: 'b3', name: 'Home', columns: [inbox] },
  ])
})
afterEach(() => {
  cleanup()
  settings$.kanbanBoards.set([])
})

it('moves the column to the board picked from the flyout, and closes the menu', async () => {
  const view = openMenu()
  fireEvent.click(view.getByText('Move to...'))
  const work = await waitFor(() => view.getByText('Work'))
  expect(view.getByText('Home').closest('button')?.disabled).toBe(true)
  // The flyout is outside the menu's own element, and a press there keeps it open.
  fireEvent.pointerDown(work)
  fireEvent.click(view.getByText('Work'))
  expect(settings$.kanbanBoards.get().map((board) => board.columns)).toEqual([[], [inbox], [inbox]])
  expect(view.queryByText('Move to...')).toBeNull()
})

it('has nowhere to move a column of the only board', () => {
  settings$.kanbanBoards.set([{ id: 'b1', name: 'Mail', columns: [inbox] }])
  const view = openMenu()
  expect(view.getByText('Remove column')).toBeTruthy()
  expect(view.queryByText('Move to...')).toBeNull()
})
