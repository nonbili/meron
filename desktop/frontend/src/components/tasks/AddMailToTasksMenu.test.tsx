import { afterEach, beforeEach, expect, it } from 'bun:test'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { AddMailToTasksMenu } from './AddMailToTasksMenu'
import { ui$ } from '../../states/ui'
import { remindOfMail, tasks$ } from '../../states/tasks'
import { ReminderTimeDialog } from './TaskOrReminderItems'

let lists: { id: string; title: string; provider?: string }[]
let creates: Record<string, unknown>[]
let updates: Record<string, unknown>[]
let threadTasks: Record<string, unknown>[]
let closed: boolean
beforeEach(() => {
  lists = [
    { id: 'first', title: 'First list' },
    { id: 'second', title: 'Second list' },
  ]
  creates = []
  updates = []
  threadTasks = []
  tasks$.reminderFor.set(null)
  closed = false
  ui$.activeTaskList.set('first')
  ui$.tasksPanelOpen.set(false)
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: Record<string, unknown>) => {
          if (command === 'tasks.lists') return { lists, default_list_id: 'first' }
          if (command === 'tasks.forThread') return { tasks: threadTasks }
          if (command === 'tasks.create') creates.push(payload)
          if (command === 'tasks.update') updates.push(payload)
          return {}
        },
      },
    },
  }
})
afterEach(cleanup)

function menu() {
  return render(
    <AddMailToTasksMenu
      title="Follow up"
      account="account"
      threadId="thread"
      onAdded={() => {
        closed = true
      }}
    />,
  )
}

it('waits for a list choice and sends the explicit destination', async () => {
  const view = menu()
  const add = view.getByRole('button', { name: 'Add task or reminder' }) as HTMLButtonElement
  await waitFor(() => expect(add.disabled).toBe(false))
  fireEvent.click(add)
  expect(creates).toHaveLength(0)
  fireEvent.click(view.getByRole('button', { name: 'Second list' }))
  await waitFor(() => expect(creates).toHaveLength(1))
  expect(creates[0]).toMatchObject({ list_id: 'second', account: 'account', thread_id: 'thread' })
  expect(closed).toBe(true)
})

it('reminds of mail by a task due then, and moves the one it has', async () => {
  const view = menu()
  const add = view.getByRole('button', { name: 'Add task or reminder' }) as HTMLButtonElement
  await waitFor(() => expect(add.disabled).toBe(false))
  fireEvent.click(add)
  fireEvent.click(view.getByRole('button', { name: /^Tomorrow morning/ }))
  await waitFor(() => expect(creates).toHaveLength(1))
  const morning = new Date()
  morning.setDate(morning.getDate() + 1)
  morning.setHours(8, 0, 0, 0)
  const due = { due_at: morning.getTime() / 1000, due_has_time: true }
  expect(creates[0]).toMatchObject({ list_id: 'first', title: 'Follow up', thread_id: 'thread', ...due })
  expect(closed).toBe(true)

  threadTasks = [{ id: 'task', list_id: 'second', done: false }]
  await remindOfMail({ title: 'Follow up', account: 'account', threadId: 'thread' }, due.due_at + 60)
  expect(updates).toEqual([{ task_id: 'task', due_at: due.due_at + 60, due_has_time: true }])
  expect(creates).toHaveLength(1)
})

it('asks for a time of its own in a dialog that outlives the menu', async () => {
  const view = menu()
  const add = view.getByRole('button', { name: 'Add task or reminder' }) as HTMLButtonElement
  await waitFor(() => expect(add.disabled).toBe(false))
  fireEvent.click(add)
  fireEvent.click(view.getByRole('button', { name: 'Pick date and time…' }))
  view.unmount()
  const dialog = render(<ReminderTimeDialog />)
  expect(dialog.getByRole('heading', { name: 'Remind me' })).toBeTruthy()
  fireEvent.click(dialog.getByRole('button', { name: 'Remind me' }))
  await waitFor(() => expect(creates).toHaveLength(1))
  expect(creates[0]).toMatchObject({ thread_id: 'thread', due_has_time: true })
  expect(tasks$.reminderFor.get()).toBeNull()
})

it('does not create a task when dismissed without choosing', async () => {
  const view = menu()
  const add = view.getByRole('button', { name: 'Add task or reminder' }) as HTMLButtonElement
  await waitFor(() => expect(add.disabled).toBe(false))
  fireEvent.click(add)
  view.unmount()
  expect(creates).toHaveLength(0)
})

it('keeps reminders out of Google Tasks, which would drop their time', async () => {
  const mail = { title: 'Follow up', account: 'account', threadId: 'thread' }
  lists = [
    { id: 'first', title: 'My Tasks', provider: 'google' },
    { id: 'second', title: 'Second list' },
  ]
  threadTasks = [{ id: 'task', list_id: 'first', done: false }]
  await remindOfMail(mail, 1_900_000_000)
  expect(creates.map((create) => create.list_id)).toEqual(['second'])
  expect(updates).toEqual([])
})
