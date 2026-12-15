import { afterEach, describe, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { tasks$, type Task } from '../../states/tasks'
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

/** A core holding one list, where a task keeps its place through every change. */
function fakeCore(scenario: Scenario) {
  const task = (title: string, done: boolean): Task => ({
    id: title,
    list_id: 'list',
    title,
    notes: '',
    due_at: 0,
    completed_at: done ? 1 : 0,
    done,
    account: '',
    thread_id: '',
    message_id: '',
  })
  let stored = [
    ...scenario.start.open.map((title) => task(title, false)),
    ...scenario.start.completed.map((title) => task(title, true)),
  ]
  const removed = new Map<string, { task: Task; at: number }>()
  return async (command: string, payload: any) => {
    switch (command) {
      case 'tasks.lists':
        return { lists: [{ id: 'list', title: 'Tasks' }], default_list_id: 'list' }
      case 'tasks.items':
        return { tasks: stored }
      case 'tasks.setDone':
        stored = stored.map((item) =>
          item.id === payload.task_id ? { ...item, done: payload.done, completed_at: payload.done ? 1 : 0 } : item,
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

describe('tasks spec', () => {
  spec.scenarios.forEach((scenario) => {
    const test = applies(scenario) ? it : it.skip
    test(scenario.name, async () => {
      ui$.activeTaskList.set('list')
      tasks$.lists.set([{ id: 'list', title: 'Tasks' }])
      tasks$.items.set([])
      ;(window as any).runtime = { EventsOn: () => () => {} }
      ;(window as any).go = { main: { App: { Invoke: fakeCore(scenario) } } }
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
