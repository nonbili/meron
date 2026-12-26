import { expect, it } from 'bun:test'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'

const source = readFileSync(join(import.meta.dir, '../../public/meron-sw.js'), 'utf8')

/** Runs the service worker's script, with the labels a page stored if any;
 *  returns how to send it an event, and the notifications it showed, with the threads their clicks open. */
function startWorker(labels: Record<string, string> | null) {
  const listeners = new Map<string, (event: unknown) => void>()
  const shown: { title: string; body: string; tag: string }[] = []
  const targets: string[] = []
  const self = {
    addEventListener: (name: string, listener: (event: unknown) => void) => listeners.set(name, listener),
    registration: {
      showNotification: async (
        title: string,
        { body, tag, data }: { body: string; tag: string; data: { threadId: string } },
      ) => {
        shown.push({ title, body, tag })
        targets.push(data.threadId)
      },
    },
  }
  const stored = new Map<string, string>()
  if (labels) stored.set('/meron-sw/labels', JSON.stringify(labels))
  const caches = {
    open: async () => ({
      match: async (path: string) => (stored.has(path) ? new Response(stored.get(path)) : undefined),
      put: async (path: string, response: Response) => void stored.set(path, await response.text()),
    }),
  }
  new Function('self', 'caches', source)(self, caches)
  const send = async (name: string, event: Record<string, unknown>) => {
    let done: Promise<unknown> = Promise.resolve()
    listeners.get(name)?.({
      ...event,
      waitUntil: (promise: Promise<unknown>) => (done = promise),
    })
    await done
  }
  const push = (message: unknown) => send('push', { data: { json: () => message } })
  return { shown, targets, push, hear: (data: unknown) => send('message', { data }) }
}

const event = {
  key: 'event:1:2:3',
  kind: 'calendar',
  title: 'Planning',
  body: 'Harbour office',
  at: 3,
}
const task = {
  key: 'task:1:2',
  kind: 'tasks',
  title: 'Tide tables',
  body: '',
  at: 2,
}
const labels = { user: 'ada', calendar: 'Kalender', tasks: 'Aufgaben' }

it('shows a reminder pushed and heard by a page once, in the words of the page', async () => {
  const worker = startWorker(labels)
  await worker.push({
    v: 1,
    event: 'reminder.due',
    user: 'ada',
    detail: event,
  })
  await worker.hear({ type: 'meron.reminder', user: 'ada', detail: event })
  await worker.push({ v: 1, event: 'reminder.due', user: 'ada', detail: task })
  const planning = {
    title: 'Planning',
    body: 'Kalender · Harbour office',
    tag: 'meron-reminder-event:1:2:3',
  }
  expect(worker.shown).toEqual([planning, { title: 'Tide tables', body: 'Aufgaben', tag: 'meron-reminder-task:1:2' }])
})

it("shows nobody another user's reminders", async () => {
  const worker = startWorker(labels)
  await worker.push({ v: 1, event: 'reminder.due', user: 'bob', detail: task })
  await worker.hear({ type: 'meron.reminder', user: 'bob', detail: task })
  const signedOut = startWorker(null)
  await signedOut.push({
    v: 1,
    event: 'reminder.due',
    user: 'ada',
    detail: task,
  })
  expect([...worker.shown, ...signedOut.shown]).toEqual([])
})

it('still shows new mail, and nothing for what it does not know', async () => {
  const worker = startWorker(labels)
  await worker.push({
    v: 1,
    event: 'mail.newMessages',
    user: 'ada',
    detail: { account: 'mail', from: 'Bob', subject: 'Tea?' },
  })
  await worker.push({ v: 1, event: 'toString', user: 'ada', detail: task })
  await worker.hear({ type: 'unknown', user: 'ada', detail: task })
  expect(worker.shown.map(({ title }) => title)).toEqual(['Bob - mail'])
})

it('opens the mail a reminded task was made from', async () => {
  const worker = startWorker(labels)
  const detail = { ...task, thread_id: 'ada#INBOX#t.cm9vdA' }
  await worker.push({ v: 1, event: 'reminder.due', user: 'ada', detail })
  expect(worker.targets).toEqual(['ada#INBOX#t.cm9vdA'])
})
