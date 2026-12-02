import { expect, it } from 'bun:test'
import { moveRecipient } from './ComposerHeaderFields'

const fields = { to: 'a@x.com, Bob <b@y.com>, ', cc: 'c@z.com, ', bcc: '' }

it('moves a chip from one field to another', () => {
  expect(moveRecipient(fields, { field: 'to', index: 1, entry: 'Bob <b@y.com>' }, 'cc', 0)).toEqual({
    to: 'a@x.com, ',
    cc: 'Bob <b@y.com>, c@z.com, ',
  })
  expect(moveRecipient(fields, { field: 'cc', index: 0, entry: 'c@z.com' }, 'bcc', 0)).toEqual({
    cc: '',
    bcc: 'c@z.com, ',
  })
})

it('reorders chips within a field', () => {
  expect(moveRecipient(fields, { field: 'to', index: 0, entry: 'a@x.com' }, 'to', 2)).toEqual({
    to: 'Bob <b@y.com>, a@x.com, ',
  })
  // Dropped where it already is.
  expect(moveRecipient(fields, { field: 'to', index: 0, entry: 'a@x.com' }, 'to', 1)).toBeNull()
})

it('keeps what is being typed, and refuses a chip that has since changed', () => {
  expect(moveRecipient({ ...fields, to: 'a@x.com, bo' }, { field: 'to', index: 0, entry: 'a@x.com' }, 'cc', 1)).toEqual(
    { to: 'bo', cc: 'c@z.com, a@x.com, ' },
  )
  expect(moveRecipient(fields, { field: 'to', index: 0, entry: 'z@x.com' }, 'cc', 0)).toBeNull()
})

it('moves an address a reply filled in without a separator', () => {
  expect(
    moveRecipient({ to: 'b@y.com', cc: '', bcc: '' }, { field: 'to', index: 0, entry: 'b@y.com' }, 'cc', 0),
  ).toEqual({
    to: '',
    cc: 'b@y.com, ',
  })
})

it('leaves the address being typed in a focused field as text', () => {
  expect(
    moveRecipient(
      { to: 'a@x.com, name@example', cc: 'c@z.com, ', bcc: '' },
      { field: 'cc', index: 0, entry: 'c@z.com' },
      'to',
      1,
      'to',
    ),
  ).toEqual({ cc: '', to: 'a@x.com, c@z.com, name@example' })
})
