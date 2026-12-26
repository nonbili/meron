import { afterEach, beforeEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { AddToTasksButton } from './AddToTasksButton'
import { ui$ } from '../../states/ui'
import type { Task, TaskList } from '../../states/tasks'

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

beforeEach(() => {
  lists = [{ id: 'only', title: 'Only list' }]
  threadTasks = []
  lookupFails = false
  calls = []
  handlers = new Map()
  ui$.toast.set('')
  ui$.tasksPanelOpen.set(false)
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
          if (command === 'tasks.lists') return { lists, default_list_id: lists[0]?.id ?? '' }
          if (command === 'tasks.forThread') {
            if (lookupFails) throw new Error('core busy')
            return { tasks: threadTasks }
          }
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
  const add = view.getByRole('button', { name: 'Add task or reminder' })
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
  const add = await view.findByRole('button', { name: 'Add task or reminder' })
  fireEvent.click(add)
  await waitFor(() => expect(count('tasks.setDone')).toBe(1))
  expect(calls.find((call) => call.command === 'tasks.setDone')?.payload).toEqual({ task_id: 'latest', done: false })
  await view.findByRole('button', { name: 'Complete task' })
  expect(count('tasks.create')).toBe(0)
})

it('files a thread with no task, and is lit afterwards', async () => {
  const view = button()
  fireEvent.click(await view.findByRole('button', { name: 'Add task or reminder' }))
  fireEvent.click(await view.findByRole('button', { name: 'Only list' }))
  await waitFor(() => expect(count('tasks.create')).toBe(1))
  await view.findByRole('button', { name: 'Complete task' })
})

it('follows a task completed in the panel', async () => {
  threadTasks = [task()]
  const view = button()
  await view.findByRole('button', { name: 'Complete task' })
  threadTasks = [task({ done: true, completed_at: 3 })]
  act(() => handlers.get('tasks.changed')?.())
  await view.findByRole('button', { name: 'Add task or reminder' })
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

it('files a thread by the time to be reminded of it, and is lit afterwards', async () => {
  const view = button()
  fireEvent.click(await view.findByRole('button', { name: 'Add task or reminder' }))
  fireEvent.click(await view.findByRole('button', { name: /^Tomorrow morning/ }))
  await waitFor(() => expect(count('tasks.create')).toBe(1))
  expect(calls.find((call) => call.command === 'tasks.create')?.payload).toMatchObject({
    list_id: 'only',
    thread_id: 'thread',
    due_has_time: true,
  })
  await view.findByRole('button', { name: 'Complete task' })
})
