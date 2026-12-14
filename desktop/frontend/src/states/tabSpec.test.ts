import { beforeEach, describe, expect, it } from 'bun:test'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { closeMessageTab, keepCurrentTab, keepThread, openThreadTab, showPickedThread } from './compose'
import { compose$ } from './composeState'
import { closeCurrentConversation, kanban$ } from './kanban'
import { selectAdjacentThread } from './mail'
import { mail$ } from './mailState'
import { ui$ } from './ui'
import type { Message } from '../types'

// The scenarios every frontend with tabs replays (see spec/tabs.json).
type Step = { do: string; thread?: string; tabs?: string[]; active?: string }
const spec = JSON.parse(readFileSync(join(import.meta.dir, '../../../../spec/tabs.json'), 'utf8')) as {
  scenarios: { name: string; steps: Step[] }[]
}

const thread = (id: string) =>
  ({
    id: `m-${id}`,
    account_id: 'acct',
    folder_id: 'INBOX',
    thread_id: id,
    from_name: 'A',
    from_addr: 'a@example.com',
    to: '',
    subject: `Subject ${id}`,
    preview: '',
    body: '',
    date: 1,
    unread: false,
    starred: false,
    has_attachments: false,
  }) as Message

async function run(step: Step) {
  const id = step.thread ?? ''
  if (step.do === 'pick') showPickedThread(id)
  else if (step.do === 'keep') keepThread(thread(id))
  else if (step.do === 'keepTab') await keepCurrentTab()
  else if (step.do === 'open') openThreadTab(thread(id))
  else if (step.do === 'close' && id === '~') closeCurrentConversation()
  else if (step.do === 'close') await closeMessageTab(`thread-${id}`)
  else if (step.do === 'next') selectAdjacentThread(1)
  else if (step.do === 'previous') selectAdjacentThread(-1)
  else throw new Error(`unknown step ${step.do}`)
}

// The strip as the spec writes it: Current, when offered, is the preview tab.
function strip() {
  const current = compose$.conversationThread.get()
  return [...(current ? [`~${current}`] : []), ...compose$.tabs.get().map((tab) => tab.threadId)]
}

function active() {
  const id = compose$.activeTab.get()
  if (id === '') return `~${compose$.conversationThread.get()}`
  return compose$.tabs.get().find((tab) => tab.id === id)?.threadId
}

describe('tabs spec', () => {
  beforeEach(() => {
    compose$.tabs.set([])
    compose$.activeTab.set('')
    compose$.conversationThread.set('')
    ui$.selectedThread.set('')
    kanban$.activeBoardId.set('')
    kanban$.paneThreadId.set('')
    mail$.threads.set(['a', 'b', 'c'].map(thread))
  })

  for (const scenario of spec.scenarios) {
    it(scenario.name, async () => {
      for (const step of scenario.steps) {
        await run(step)
        const after = `after ${step.do} ${step.thread ?? ''}`
        if (step.tabs) expect({ after, tabs: strip() }).toEqual({ after, tabs: step.tabs })
        if (step.active) expect({ after, active: active() }).toEqual({ after, active: step.active })
      }
    })
  }
})
