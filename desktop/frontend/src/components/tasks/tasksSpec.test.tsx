import { afterEach, describe, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { deleteTask, setTaskDone, tasks$, type Task } from '../../states/tasks'
import { dismissToast, runToastUndo, ui$ } from '../../states/ui'
import { TasksPanel } from './TasksPanel'

// The scenarios every frontend replays (see spec/tasks.json).
type Notice = { text: string; undo: boolean } | null
type Step = { do: string; task?: string; open: string[]; completed: string[]; notice: Notice }
type Scenario = {
  name: string
  frontends?: string[]
  undoable?: boolean
  start: { open: string[]; completed: string[] }
  steps: Step[]
}
const spec = JSON.parse(readFileSync(join(import.meta.dir, '../../../../../spec/tasks.json'), 'utf8')) as {
  scenarios: Scenario[]
}
const FRONTEND = 'desktop'
const applies = (item: { frontends?: string[] }) => !item.frontends || item.frontends.includes(FRONTEND)

afterEach(() => {
  cleanup()
  dismissToast()
})

/**
 * A core holding one list, where a task keeps its place through every change.
 * Like the real one, it lists the open tasks first, then the completed ones,
 * most recently ticked first.
 */
function fakeCore(scenario: Scenario) {
  let ticks = 0
  const task = (title: string, done: boolean): Task => ({
    id: title,
    list_id: 'list',
    title,
    notes: '',
    due_at: 0,
    completed_at: done ? ++ticks : 0,
    done,
    account: '',
    thread_id: '',
    message_id: '',
  })
  let stored = [
    ...scenario.start.open.map((title) => task(title, false)),
    // `start` lists the completed tasks most recent first, so tick them in reverse.
    ...[...scenario.start.completed]
      .reverse()
      .map((title) => task(title, true))
      .reverse(),
  ]
  const removed = new Map<string, { task: Task; at: number }>()
  return async (command: string, payload: any) => {
    switch (command) {
      case 'tasks.lists':
        return { lists: [{ id: 'list', title: 'Tasks' }], default_list_id: 'list' }
      case 'tasks.items':
        return {
          tasks: [
            ...stored.filter((item) => !item.done),
            ...stored.filter((item) => item.done).sort((a, b) => b.completed_at - a.completed_at),
          ],
        }
      case 'tasks.setDone':
        stored = stored.map((item) =>
          item.id === payload.task_id
            ? { ...item, done: payload.done, completed_at: payload.done ? ++ticks : 0 }
            : item,
        )
        return { task: stored.find((item) => item.id === payload.task_id) }
      case 'tasks.delete': {
        const at = stored.findIndex((item) => item.id === payload.task_id)
        removed.set(payload.task_id, { task: stored[at], at })
        stored = stored.filter((item) => item.id !== payload.task_id)
        return { ok: true, restore: scenario.undoable === false ? null : { task_id: payload.task_id } }
      }
      case 'tasks.restore': {
        const { task: back, at } = removed.get(payload.restore.task_id)!
        stored = [...stored.slice(0, at), back, ...stored.slice(at)]
        return { ok: true, restored: 1 }
      }
      default:
        return {}
    }
  }
}

function useCore(invoke: (command: string, payload: any) => Promise<unknown>) {
  ui$.activeTaskList.set('list')
  tasks$.lists.set([{ id: 'list', title: 'Tasks' }])
  tasks$.items.set([])
  ;(window as any).runtime = { EventsOn: () => () => {} }
  ;(window as any).go = { main: { App: { Invoke: invoke } } }
}

describe('task notices', () => {
  // The spec replay dismisses each notice before the next step; here nothing does.
  it('keep the Undo for the latest tick, even when an earlier one answers last', async () => {
    const core = fakeCore({ name: '', start: { open: ['Call Ann', 'Buy milk'], completed: [] }, steps: [] })
    let answerAnn = () => {}
    const annHeld = new Promise<void>((resolve) => {
      answerAnn = resolve
    })
    useCore(async (command, payload) => {
      const result = await core(command, payload)
      if (command === 'tasks.setDone' && payload.task_id === 'Call Ann' && payload.done) await annHeld
      return result
    })
    const ann = setTaskDone('Call Ann', true)
    await setTaskDone('Buy milk', true)
    answerAnn()
    await ann
    expect(ui$.toast.peek()).toBe('Task completed')
    act(() => runToastUndo())
    await waitFor(() => {
      expect(
        tasks$.items
          .peek()
          .filter((item) => !item.done)
          .map((item) => item.title),
      ).toEqual(['Buy milk'])
    })
  })
})

describe('a task notice still up', () => {
  const start = (undoable = true) =>
    useCore(
      fakeCore({
        name: '',
        undoable,
        start: { open: ['Call Ann', 'Buy milk'], completed: ['Pay rent'] },
        steps: [],
      }),
    )
  const openTitles = () =>
    tasks$.items
      .peek()
      .filter((item) => !item.done)
      .map((item) => item.title)

  it('gives way to the next Undo', async () => {
    start()
    await setTaskDone('Call Ann', true)
    await setTaskDone('Buy milk', true)
    act(() => runToastUndo())
    await waitFor(() => expect(openTitles()).toEqual(['Buy milk']))
  })

  it('loses its Undo to a notice without one', async () => {
    start(false)
    await setTaskDone('Call Ann', true)
    await deleteTask('Buy milk')
    expect(ui$.toast.peek()).toBe('Task deleted')
    expect(ui$.toastUndo.peek()).toBeNull()
  })

  it('goes when a task is taken back', async () => {
    start()
    await setTaskDone('Call Ann', true)
    await setTaskDone('Pay rent', false)
    expect(ui$.toast.peek()).toBe('')
  })

  it('goes when a task is taken back, even without Undo', async () => {
    start(false)
    await deleteTask('Buy milk')
    await setTaskDone('Pay rent', false)
    expect(ui$.toast.peek()).toBe('')
  })
})

describe('tasks spec', () => {
  spec.scenarios.forEach((scenario) => {
    const test = applies(scenario) ? it : it.skip
    test(scenario.name, async () => {
      useCore(fakeCore(scenario))
      const view = render(<TasksPanel listId="list" />)

      // The completed tasks are folded away until their section is opened.
      const boxes = (checked: boolean) => {
        const section = view.queryByText('Completed')
        if (section && !view.container.querySelector('input[type=checkbox]:checked')) fireEvent.click(section)
        return Array.from(view.container.querySelectorAll<HTMLInputElement>('input[type=checkbox]'))
          .filter((box) => box.checked === checked)
          .map((box) => box.getAttribute('aria-label'))
      }
      const check = async (expected: Step | Scenario['start'], label: string) => {
        await waitFor(() => {
          expect(boxes(false), `${label}: open`).toEqual(expected.open)
          expect(boxes(true), `${label}: completed`).toEqual(expected.completed)
        })
      }
      await check(scenario.start, 'start')

      for (const [index, step] of scenario.steps.entries()) {
        const label = `step ${index + 1} (${step.do})`
        // Each step's notice is its own; Undo answers the one before.
        if (step.do !== 'undo') dismissToast()
        if (step.do === 'tick' || step.do === 'untick') {
          boxes(step.do === 'untick')
          fireEvent.click(view.getByRole('checkbox', { name: step.task }))
        } else if (step.do === 'delete') {
          boxes(true)
          const row = view.getByRole('checkbox', { name: step.task }).closest('.group') as HTMLElement
          fireEvent.click(row.querySelector('button[aria-label="Delete task"]') as HTMLElement)
        } else if (step.do === 'undo') {
          act(() => runToastUndo())
        } else {
          throw new Error(`unknown step ${step.do}`)
        }
        await check(step, label)
        await waitFor(() => {
          if (!step.notice) {
            expect(ui$.toast.peek(), `${label}: no notice`).toBe('')
            return
          }
          expect(ui$.toast.peek(), `${label}: notice`).toBe(step.notice.text)
          expect(ui$.toastPlacement.peek(), `${label}: over the panel`).toBe('tasks')
          expect(!!ui$.toastUndo.peek(), `${label}: Undo`).toBe(step.notice.undo)
        })
      }
    })
  })
})
