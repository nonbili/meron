import { afterEach, beforeEach, expect, jest, it } from 'bun:test'

import type { Message } from '../types'
import { reactToMessage, recentReactions$, rememberReaction, settleReactions, shownReactions } from './reactions'
import { runToastUndo, ui$, UNDO_TOAST_MS } from './ui'

let sent: unknown[] = []
let prepared: string[] = []
let holds: { held: boolean; failed: boolean }[] = []
let fail = false
let next = 0

beforeEach(() => {
  sent = []
  prepared = []
  holds = []
  fail = false
  jest.useFakeTimers()
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          if (command === 'app.holdQuit') holds.push(payload)
          if (command === 'mail.react' && payload.prepare) prepared.push(payload.message)
          else if (command === 'mail.react') {
            sent.push(payload)
            if (fail) throw new Error('smtp unreachable')
          }
          return {}
        },
      },
    },
  }
})

afterEach(() => {
  jest.useRealTimers()
})

function message(reactions: Message['reactions'] = []): Message {
  return { id: `acc#INBOX#${++next}`, account_id: 'acc', reactions } as Message
}
const mine = (target: Message) => shownReactions(target).flatMap((r) => (r.outgoing ? [r.emoji] : []))

it('shows a reaction at once and mails it once its undo has passed', async () => {
  const target = message()
  reactToMessage(target, '👍')
  // Again while it waits: still one mail.
  reactToMessage(target, '👍')
  expect(mine(target)).toEqual(['👍'])
  jest.advanceTimersByTime(UNDO_TOAST_MS - 1)
  expect(sent).toEqual([])
  // The message may be archived before then: the core has noted it.
  expect(prepared).toEqual([target.id])
  // And quitting now would wait for it.
  expect(holds.at(-1)).toMatchObject({ held: true })
  jest.advanceTimersByTime(1)
  await settleReactions()
  expect(sent).toEqual([{ message: target.id, emoji: '👍' }])
  expect(mine(target)).toEqual(['👍'])
  expect(holds.at(-1)).toMatchObject({ held: false, failed: false })
  // Its Sent copy arrived: still one chip.
  const reloaded = {
    ...target,
    reactions: [
      {
        emoji: '👍',
        from_name: 'Me',
        from_addr: 'me@example.com',
        outgoing: true,
      },
    ],
  }
  expect(shownReactions(reloaded)).toHaveLength(1)
})

it('sends nothing when undone', async () => {
  const target = message()
  reactToMessage(target, '🎉')
  runToastUndo()
  expect(mine(target)).toEqual([])
  // Reported after the one still on its way.
  for (let i = 0; i < 5; i++) await Promise.resolve()
  expect(holds.at(-1)).toMatchObject({ held: false, failed: false })
  jest.advanceTimersByTime(UNDO_TOAST_MS * 2)
  await settleReactions()
  expect(sent).toEqual([])
})

it('sends what is still held back when its window closes', async () => {
  const target = message()
  reactToMessage(target, '👍')
  reactToMessage(target, '🙏')
  expect(await settleReactions()).toBe(true)
  expect(sent).toHaveLength(2)
  jest.advanceTimersByTime(UNDO_TOAST_MS * 2)
  expect(sent).toHaveLength(2)
})

it('takes the reaction back and says why when it could not be sent', async () => {
  fail = true
  const target = message()
  reactToMessage(target, '👍')
  // The window it was made in stays open for the reason to be read.
  expect(await settleReactions()).toBe(false)
  expect(mine(target)).toEqual([])
  expect(ui$.toast.peek()).toContain('smtp unreachable')
  expect(holds.at(-1)).toMatchObject({ held: false, failed: true })
})

it('leaves out an emoji the user reacted with before', async () => {
  const target = message([
    {
      emoji: '👍',
      from_name: 'Me',
      from_addr: 'me@example.com',
      outgoing: true,
    },
  ])
  reactToMessage(target, '👍')
  await settleReactions()
  expect(sent).toEqual([])
})

it('keeps the recent emoji another window picked', () => {
  rememberReaction('🚣')
  localStorage.setItem('meron.recentReactions', JSON.stringify(['🎃', '🚣']))
  rememberReaction('🦖')
  expect(recentReactions$.peek().slice(0, 3)).toEqual(['🦖', '🎃', '🚣'])
  expect(JSON.parse(localStorage.getItem('meron.recentReactions')!)).toEqual(recentReactions$.peek())
})
