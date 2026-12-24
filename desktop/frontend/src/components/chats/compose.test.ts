import { expect, it } from 'bun:test'
import { format, mentionAt, type Look } from './compose'

/** The text with `[` and `]` around what is selected. */
const apply = (marked: string, look: Look) => {
  const from = marked.indexOf('‹')
  const to = marked.indexOf('›') - 1
  const text = marked.replace(/[‹›]/g, '')
  const change = format(text, from, to, look)
  const after = text.slice(0, change.start) + change.text + text.slice(change.end)
  const [start, end] = change.select
  return `${after.slice(0, start)}‹${after.slice(start, end)}›${after.slice(end)}`
}

it('gives words a look and takes it away', () => {
  expect(apply('a ‹b c ›d', 'bold')).toBe('a **‹b c›** d')
  expect(apply('a **‹b c›** d', 'bold')).toBe('a ‹b c› d')
  expect(apply('a ‹**b c**› d', 'bold')).toBe('a ‹b c› d')
  expect(apply('a‹›', 'italic')).toBe('a_‹›_')
  expect(apply('‹a›', 'code')).toBe('`‹a›`')
  expect(apply('‹a\nb›', 'code')).toBe('```\n‹a\nb›\n```')
  expect(apply('see ‹this›.', 'link')).toBe('see [this](‹https://›).')
  expect(apply('‹›', 'link')).toBe('[‹›](https://)')
  expect(apply('a\nb‹›b\nc', 'quote')).toBe('a\n> bb‹›\nc')
  expect(apply('‹›\nhello', 'quote')).toBe('> ‹›\nhello')
  expect(apply('> ‹a\n> b›', 'quote')).toBe('a\nb‹›')
})

it('finds the name being typed', () => {
  expect(mentionAt('hi @ad', 6)).toEqual({ start: 3, typed: 'ad' })
  expect(mentionAt('@', 1)).toEqual({ start: 0, typed: '' })
  expect(mentionAt('**@b and', 4)).toEqual({ start: 2, typed: 'b' })
  expect(mentionAt('mail ada@example.org', 20)).toBeNull()
  expect(mentionAt('@ada there', 10)).toBeNull()
  expect(mentionAt('字@a', 3)).toEqual({ start: 1, typed: 'a' })
  expect(mentionAt('😀@a', 4)).toEqual({ start: 2, typed: 'a' })
})
