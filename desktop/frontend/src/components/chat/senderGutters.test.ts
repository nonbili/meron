import { expect, it } from 'bun:test'
import type { Message } from '../../types'
import { senderGutters } from './senderGutters'

const message = (id: string, from: string, date = 0, name = from) =>
  ({ id, from_addr: `${from}@example.com`, from_name: name, date }) as Message

const gutters = (messages: Message[]) =>
  Object.fromEntries(
    senderGutters(
      messages,
      (one) => one.from_addr === 'me@example.com',
      (one, previous) => one.date !== previous.date,
    ),
  )

it('gives no gutter while only one other person wrote', () => {
  expect(gutters([message('1', 'ann'), message('2', 'me'), message('3', 'ann')])).toEqual({})
})

it('shows the avatar on the first message of each run', () => {
  const thread = [
    message('1', 'ann'),
    message('2', 'ann'),
    message('3', 'bob'),
    message('4', 'me'),
    message('5', 'bob'),
  ]
  expect(gutters(thread)).toEqual({ 1: 'avatar', 2: 'empty', 3: 'avatar', 5: 'avatar' })
})

it('starts a run again after a date divider', () => {
  expect(gutters([message('1', 'bob'), message('2', 'ann'), message('3', 'ann', 1)])).toEqual({
    1: 'avatar',
    2: 'avatar',
    3: 'avatar',
  })
})

it('tells apart people a service writes for from one address', () => {
  expect(gutters([message('1', 'notifications', 0, 'Ann'), message('2', 'notifications', 0, 'Bob')])).toEqual({
    1: 'avatar',
    2: 'avatar',
  })
})
