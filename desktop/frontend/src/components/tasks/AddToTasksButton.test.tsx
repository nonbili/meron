import { afterEach, beforeEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { AddToTasksButton } from './AddToTasksButton'
import { ConversationViewContext } from '../chat/conversationView'
import { thread$ } from '../../states/thread'
import { runToastUndo, ui$ } from '../../states/ui'
import { tasks$, type Task, type TaskList } from '../../states/tasks'

const task = (overrides: Partial<Task> = {}): Task => ({
  id: 'task-1',
  list_id: 'only',
  title: 'Follow up',
  notes: '',
  due_at: 0,
  completed_at: 0,
  done: false,
  account: 'account',
  thread_id: 'thread',
  message_id: '',
  ...overrides,
})

let lists: TaskList[]
let threadTasks: Task[]
let calls: { command: string; payload: any }[]
let handlers: Map<string, () => void>
let lookupFails: boolean
let lookupGate: Promise<void> | null
/** Runs as a task is created. */
let createGate: (() => void) | null
let listsGate: Promise<void> | null

beforeEach(() => {
  lists = [{ id: 'only', title: 'Only list' }]
  threadTasks = []
  lookupFails = false
  lookupGate = null
  createGate = null
  listsGate = null
  calls = []
  handlers = new Map()
  ui$.toast.set('')
  ui$.toastUndo.set(null)
  ui$.toastActionLabel.set('')
  ui$.tasksPanelOpen.set(false)
  ui$.activeTaskList.set('')
  ;(window as any).runtime = {
    EventsOn: (name: string, callback: () => void) => {
      handlers.set(name, callback)
      return () => handlers.delete(name)
    },
  }
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          calls.push({ command, payload })
          if (command === 'tasks.lists') await listsGate
          if (command === 'tasks.lists') return { lists, default_list_id: lists[0]?.id ?? '' }
          if (command === 'tasks.forThread') {
            await lookupGate
            if (lookupFails) throw new Error('core busy')
            return { tasks: threadTasks }
          }
          if (command === 'tasks.create') createGate?.()
          if (command === 'tasks.create') threadTasks = [...threadTasks, task({ id: 'created' })]
          if (command === 'tasks.setDone') {
            threadTasks = threadTasks.map((entry) =>
              entry.id === payload.task_id
                ? { ...entry, done: payload.done, completed_at: payload.done ? 9 : 0 }
                : entry,
            )
          }
          return {}
        },
      },
    },
  }
})
afterEach(() => {
  cleanup()
  delete (window as any).runtime
})

const button = () => render(<AddToTasksButton title="Follow up" account="account" threadId="thread" />)
const count = (command: string) => calls.filter((call) => call.command === command).length

it('is lit while the thread has an open task, and a press completes it with a tick', async () => {
  threadTasks = [task()]
  const view = button()
  const complete = await view.findByRole('button', { name: 'Complete task' })
  expect(complete.getAttribute('aria-pressed')).toBe('true')
  fireEvent.click(complete)
  await waitFor(() => expect(count('tasks.setDone')).toBe(1))
  expect(calls.find((call) => call.command === 'tasks.setDone')?.payload).toEqual({ task_id: 'task-1', done: true })
  await waitFor(() => expect(view.getByTestId('task-done-flash')).toBeTruthy())
  const add = view.getByRole('button', { name: 'Add to Tasks' })
  expect(add.getAttribute('aria-pressed')).toBe('false')
  expect(count('tasks.create')).toBe(0)
  expect(ui$.toast.get()).toBe('')
})

it('opens the same task again, rather than filing a copy, after completing it', async () => {
  threadTasks = [
    task({ id: 'older', done: true, completed_at: 1 }),
    task({ id: 'latest', done: true, completed_at: 5 }),
  ]
  const view = button()
  const add = await view.findByRole('button', { name: 'Add to Tasks' })
  fireEvent.click(add)
  await waitFor(() => expect(count('tasks.setDone')).toBe(1))
  expect(calls.find((call) => call.command === 'tasks.setDone')?.payload).toEqual({ task_id: 'latest', done: false })
  await view.findByRole('button', { name: 'Complete task' })
  expect(count('tasks.create')).toBe(0)
})

it('files a thread with no task, and is lit afterwards', async () => {
  const view = button()
  fireEvent.click(await view.findByRole('button', { name: 'Add to Tasks' }))
  await waitFor(() => expect(count('tasks.create')).toBe(1))
  await view.findByRole('button', { name: 'Complete task' })
})

it('follows a task completed in the panel', async () => {
  threadTasks = [task()]
  const view = button()
  await view.findByRole('button', { name: 'Complete task' })
  threadTasks = [task({ done: true, completed_at: 3 })]
  act(() => handlers.get('tasks.changed')?.())
  await view.findByRole('button', { name: 'Add to Tasks' })
})

it('only points out an open task in a list this device cannot change', async () => {
  lists = [{ id: 'only', title: 'Only list', read_only: true }]
  threadTasks = [task()]
  const view = button()
  fireEvent.click(await view.findByRole('button', { name: 'Complete task' }))
  await waitFor(() => expect(ui$.toast.get()).toBe('Already in Tasks'))
  expect(count('tasks.setDone')).toBe(0)
})

it('stays lit after completing one of two open tasks', async () => {
  threadTasks = [task({ id: 'first' }), task({ id: 'second' })]
  const view = button()
  fireEvent.click(await view.findByRole('button', { name: 'Complete task' }))
  await waitFor(() => expect(count('tasks.setDone')).toBe(1))
  await waitFor(() => expect(view.queryByTestId('task-done-flash')).toBeNull(), { timeout: 2000 })
  expect(view.getByRole('button', { name: 'Complete task' }).getAttribute('aria-pressed')).toBe('true')
})

it('takes down an Undo left by an earlier change in the panel', async () => {
  threadTasks = [task()]
  ui$.toast.set('Task completed')
  ui$.toastPlacement.set('tasks')
  ui$.toastTone.set('success')
  const view = button()
  fireEvent.click(await view.findByRole('button', { name: 'Complete task' }))
  await waitFor(() => expect(count('tasks.setDone')).toBe(1))
  await waitFor(() => expect(ui$.toast.get()).toBe(''))
})

it('files nothing when it cannot tell whether the thread has a task', async () => {
  threadTasks = [task()]
  const view = button()
  const complete = await view.findByRole('button', { name: 'Complete task' })
  lookupFails = true
  fireEvent.click(complete)
  await waitFor(() => expect(count('tasks.forThread')).toBe(2))
  await new Promise((resolve) => setTimeout(resolve, 20))
  expect(count('tasks.create')).toBe(0)
  expect(count('tasks.setDone')).toBe(0)
})

it('files a thread in the selected list, or the default when that one is read-only', async () => {
  lists = [
    { id: 'only', title: 'Default list' },
    { id: 'work', title: 'Work' },
  ]
  ui$.activeTaskList.set('work')
  const view = button()
  fireEvent.click(await view.findByRole('button', { name: 'Add to Tasks' }))
  await waitFor(() => expect(count('tasks.create')).toBe(1))
  expect(calls.find((call) => call.command === 'tasks.create')?.payload.list_id).toBe('work')
  cleanup()

  calls = []
  threadTasks = []
  lists[1].read_only = true
  fireEvent.click(await button().findByRole('button', { name: 'Add to Tasks' }))
  await waitFor(() => expect(count('tasks.create')).toBe(1))
  expect(calls.find((call) => call.command === 'tasks.create')?.payload.list_id).toBe('only')
})

it('files a thread by the time to be reminded of it, from a right-click', async () => {
  const view = button()
  fireEvent.contextMenu(await view.findByRole('button', { name: 'Add to Tasks' }))
  fireEvent.click(await view.findByRole('button', { name: /^Tomorrow morning/ }))
  await waitFor(() => expect(count('tasks.create')).toBe(1))
  expect(calls.find((call) => call.command === 'tasks.create')?.payload).toMatchObject({
    list_id: 'only',
    thread_id: 'thread',
    due_has_time: true,
  })
  await view.findByRole('button', { name: 'Complete task' })
})

it('offers a reminder once filed, which is the same task made due', async () => {
  const view = button()
  fireEvent.click(await view.findByRole('button', { name: 'Add to Tasks' }))
  await view.findByRole('button', { name: 'Complete task' })
  expect(ui$.toastActionLabel.get()).toBe('Remind me')
  act(() => runToastUndo())
  fireEvent.click(await view.findByRole('button', { name: /^Tomorrow morning/ }))
  await waitFor(() => expect(count('tasks.update')).toBe(1))
  expect(calls.find((call) => call.command === 'tasks.update')?.payload).toMatchObject({
    task_id: 'created',
    due_has_time: true,
  })
  expect(count('tasks.create')).toBe(1)
})

it('takes the offer of a reminder down when the task is completed', async () => {
  const view = button()
  fireEvent.click(await view.findByRole('button', { name: 'Add to Tasks' }))
  fireEvent.click(await view.findByRole('button', { name: 'Complete task' }))
  await waitFor(() => expect(count('tasks.setDone')).toBe(1))
  await waitFor(() => expect(ui$.toast.get()).toBe(''))
})

it('moves an open task to another list on this device from a right-click', async () => {
  lists = [
    { id: 'only', title: 'Only list' },
    { id: 'work', title: 'Work' },
    { id: 'synced', title: 'Synced', provider: 'caldav' },
  ]
  threadTasks = [task()]
  const view = button()
  fireEvent.contextMenu(await view.findByRole('button', { name: 'Complete task' }))
  const work = await view.findByRole('button', { name: 'Work' })
  expect(view.queryByRole('button', { name: 'Synced' })).toBeNull()
  fireEvent.click(work)
  await waitFor(() => expect(count('tasks.update')).toBe(1))
  expect(calls.find((call) => call.command === 'tasks.update')?.payload).toEqual({ task_id: 'task-1', list_id: 'work' })
  expect(count('tasks.create')).toBe(0)
})

it('keeps Remind me working while the press that filed the thread finishes', async () => {
  const view = button()
  const add = await view.findByRole('button', { name: 'Add to Tasks' })
  await waitFor(() => expect(count('tasks.forThread')).toBe(1))
  let release = () => {}
  createGate = () => (lookupGate = new Promise((resolve) => (release = resolve)))
  fireEvent.click(add)
  await waitFor(() => expect(ui$.toastActionLabel.get()).toBe('Remind me'))
  await waitFor(() => expect(ui$.toastUndo.peek()).toBeTruthy())
  act(() => runToastUndo())
  release()
  await view.findByRole('button', { name: /^Tomorrow morning/ })
})

it('files nothing once its conversation has closed', async () => {
  const view = button()
  const add = await view.findByRole('button', { name: 'Add to Tasks' })
  await waitFor(() => expect(count('tasks.forThread')).toBe(1))
  let release = () => {}
  lookupGate = new Promise((resolve) => (release = resolve))
  fireEvent.click(add)
  await waitFor(() => expect(count('tasks.forThread')).toBe(2))
  view.unmount()
  release()
  await new Promise((resolve) => setTimeout(resolve, 20))
  expect(count('tasks.create')).toBe(0)
})

it('files no copy of a reminder set while the press was reading the lists', async () => {
  const view = button()
  const add = await view.findByRole('button', { name: 'Add to Tasks' })
  let release = () => {}
  listsGate = new Promise((resolve) => (release = resolve))
  fireEvent.click(add)
  await waitFor(() => expect(count('tasks.lists')).toBe(1))
  threadTasks = [task({ id: 'reminder' })]
  release()
  await waitFor(() => expect(count('tasks.setDone')).toBe(1))
  expect(count('tasks.create')).toBe(0)
})

it('asks only for a time once its conversation is behind another tab', async () => {
  tasks$.reminderFor.set(null)
  const shown = (active: boolean) => (
    <ConversationViewContext value={{ state: thread$, active, scope: 'thread' }}>
      <AddToTasksButton title="Follow up" account="account" threadId="thread" />
    </ConversationViewContext>
  )
  const view = render(shown(true))
  fireEvent.click(await view.findByRole('button', { name: 'Add to Tasks' }))
  await view.findByRole('button', { name: 'Complete task' })
  view.rerender(shown(false))
  act(() => runToastUndo())
  await waitFor(() => expect(tasks$.reminderFor.peek()?.threadId).toBe('thread'))
  expect(view.queryByRole('button', { name: /^Tomorrow morning/ })).toBeNull()
  tasks$.reminderFor.set(null)
})

it('keeps a right-click from also opening the menu of the conversation around it', async () => {
  let outer = 0
  const view = render(
    <div onContextMenu={() => outer++}>
      <AddToTasksButton title="Follow up" account="account" threadId="thread" />
    </div>,
  )
  fireEvent.contextMenu(await view.findByRole('button', { name: 'Add to Tasks' }))
  fireEvent.contextMenu(await view.findByRole('button', { name: /^Tomorrow morning/ }))
  expect(outer).toBe(0)
})
