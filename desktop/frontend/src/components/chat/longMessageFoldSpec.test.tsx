import { afterAll, afterEach, beforeAll, describe, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
// Initialize this side of the mail/compose cycle before the body pulls both
// modules in through its native/link helpers (see ConversationMessageList.test).
import '../../states/compose'
import { setSentCopyRenderKey } from '../../states/threadData'
import type { Message } from '../../types'
import { MessageBubbleBody } from './MessageBubbleBody'
import { bodyContentKey } from './messageHelpers'
import { setQuoteUnfolded } from './quoteFold'

// The scenarios every frontend replays (see spec/long-message-fold.json).
type Part = 'long' | 'short'
type Expect = { body?: 'folded' | 'open' | 'whole'; quote?: 'open' | 'closed' }
type Step = Expect & { do: string; match?: number; frontends?: string[] }
type Scenario = {
  name: string
  frontends?: string[]
  mail: { answer: Part; quote?: Part; quoteOpen?: boolean }
  start: Expect
  steps: Step[]
}
const spec = JSON.parse(readFileSync(join(import.meta.dir, '../../../../../spec/long-message-fold.json'), 'utf8')) as {
  scenarios: Scenario[]
}
const FRONTEND = 'desktop'
const applies = (item: { frontends?: string[] }) => !item.frontends || item.frontends.includes(FRONTEND)

// happy-dom has no layout: an element is as tall as its lines of text, and
// the size observers fire when a step is done, the way the browser's would.
const LINE = 25
const observers = new Set<() => void>()
let originalHeight: PropertyDescriptor | undefined
let originalObserver: typeof ResizeObserver
beforeAll(() => {
  originalHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'offsetHeight')
  Object.defineProperty(HTMLElement.prototype, 'offsetHeight', {
    configurable: true,
    get(this: HTMLElement) {
      return ((this.textContent ?? '').split('\n').length + 1) * LINE
    },
  })
  originalObserver = globalThis.ResizeObserver
  globalThis.ResizeObserver = class {
    private fire: () => void
    constructor(callback: ResizeObserverCallback) {
      this.fire = () => callback([], this as unknown as ResizeObserver)
    }
    observe() {
      observers.add(this.fire)
    }
    unobserve() {}
    disconnect() {
      observers.delete(this.fire)
    }
  } as unknown as typeof ResizeObserver
  getComputedStyle(document.body)
})
afterAll(() => {
  if (originalHeight) Object.defineProperty(HTMLElement.prototype, 'offsetHeight', originalHeight)
  globalThis.ResizeObserver = originalObserver
})
afterEach(() => {
  cleanup()
  observers.clear()
})

function lines(label: string, part: Part) {
  return Array.from({ length: part === 'long' ? 60 : 2 }, (_, index) => `${label} ${index + 1}`)
}

function mailBody(name: string, scenario: Scenario) {
  // Each scenario's own text: the quote is remembered by its content.
  const answer = lines(`${name}: answer line`, scenario.mail.answer).join('\n')
  if (!scenario.mail.quote) return { body: answer, quoteStart: null }
  const quote = `On Monday, Jane wrote:\n${lines('> quoted line', scenario.mail.quote).join('\n')}`
  return { body: `${answer}\n\n${quote}`, quoteStart: answer.length + 2 }
}

describe('long message fold spec', () => {
  spec.scenarios.forEach((scenario, index) => {
    const test = applies(scenario) ? it : it.skip
    test(scenario.name, () => {
      const { body, quoteStart } = mailBody(`scenario ${index}`, scenario)
      if (scenario.mail.quoteOpen) setQuoteUnfolded(bodyContentKey(body), true)
      let id = `spec-${index}`
      let search = { query: '', offset: -1 }
      const view = (): Message => ({
        id,
        account_id: 'account-1',
        folder_id: 'inbox',
        thread_id: `spec-thread-${index}`,
        from_name: 'Sender',
        from_addr: 'sender@example.com',
        to: 'me@example.com',
        subject: 'Subject',
        preview: '',
        body,
        body_quote_start: quoteStart,
        date: 0,
        unread: false,
        starred: false,
        has_attachments: false,
      })
      const element = () => (
        <MessageBubbleBody
          message={view()}
          useHtmlBody={false}
          normalizedSearchQuery={search.query}
          activeSearchOffset={search.offset}
        />
      )
      const { container, rerender, queryByRole } = render(element())
      const settle = () => act(() => observers.forEach((fire) => fire()))
      settle()

      const check = (expected: Expect, label: string) => {
        if (expected.body) {
          const body = queryByRole('button', { name: /more lines/ })
            ? 'folded'
            : queryByRole('button', { name: 'Show less' })
              ? 'open'
              : 'whole'
          expect(`${label}: body ${body}`).toBe(`${label}: body ${expected.body}`)
        }
        if (expected.quote) {
          const quote = queryByRole('button', { name: 'Hide quoted text' }) ? 'open' : 'closed'
          expect(`${label}: quote ${quote}`).toBe(`${label}: quote ${expected.quote}`)
        }
      }
      const focusAt = (bottom: number) => {
        const link = document.createElement('a')
        link.href = 'https://example.com'
        link.getBoundingClientRect = () => ({ bottom }) as DOMRect
        container.querySelector('.whitespace-pre-wrap')!.appendChild(link)
        fireEvent.focus(link)
      }

      check(scenario.start, 'start')
      scenario.steps.filter(applies).forEach((step, stepIndex) => {
        const button = (name: string | RegExp) => {
          const found = queryByRole('button', { name })
          if (!found) throw new Error(`step ${stepIndex} (${step.do}): no ${name} button`)
          fireEvent.click(found)
        }
        if (step.do === 'more') button(/more lines/)
        else if (step.do === 'less') button('Show less')
        else if (step.do === 'quote') button(/quoted text/)
        else if (step.do === 'search') search = { query: 'answer', offset: step.match ?? 0 }
        else if (step.do === 'searchAway' || step.do === 'searchEnd') search = { query: '', offset: -1 }
        else if (step.do === 'sentCopy') {
          setSentCopyRenderKey(`spec-thread-${index}`, `${id}-copy`, id)
          id = `${id}-copy`
        } else if (step.do === 'focusBelow') focusAt(5000)
        else if (step.do === 'focusAbove') focusAt(10)
        else throw new Error(`unknown step ${step.do}`)
        rerender(element())
        settle()
        check(step, `step ${stepIndex} (${step.do})`)
      })
    })
  })
})
