import { incompleteRecipients } from './recipientInput'
import { expect, it } from 'bun:test'
import {
  isCompleteRecipient,
  joinRecipients,
  normalizeRecipientInput,
  parseRecipient,
  pasteRecipientInput,
  rewriteRecipients,
  ruleAddresses,
  settledRecipients,
  splitRecipients,
} from './recipientInput'

it('normalizes Excel rows, columns, rectangles, and mixed separators', () => {
  for (const separator of [',', '; ', '\t', '\r\n', ' ', '  ', '\t\r\n']) {
    expect(normalizeRecipientInput(`a@x.com${separator}b@y.com`)).toBe('a@x.com, b@y.com')
  }
  expect(normalizeRecipientInput('a@x.com\tb@y.com\r\nc@z.com\td@z.com\r\n')).toBe(
    'a@x.com, b@y.com, c@z.com, d@z.com, ',
  )
})

it('preserves display names, escapes, unfinished input, and unrecognized cells', () => {
  for (const entry of ['Alice Smith <a@x.com>', '"Doe, Jane; Q" <a@x.com>', '"A \\" B" <a@x.com>', '"Doe,']) {
    expect(normalizeRecipientInput(entry)).toBe(entry)
  }
  expect(normalizeRecipientInput(String.raw`"A \" B" <a@x.com>; b@y.com`)).toBe(String.raw`"A \" B" <a@x.com>, b@y.com`)
  expect(normalizeRecipientInput('Email\r\na@x.com\tinvalid')).toBe('Email, a@x.com, invalid')
  expect(normalizeRecipientInput('a@x.com not-an-address')).toBe('a@x.com not-an-address')
  expect(normalizeRecipientInput('a@x.com ')).toBe('a@x.com, ')
})

it('recovers at spreadsheet cell boundaries after malformed names or brackets', () => {
  for (const malformed of ['Bob <b@y.com', '"Bob <b@y.com']) {
    expect(normalizeRecipientInput(`${malformed}\tc@z.com\r\nd@w.com\r\n`)).toBe(`${malformed}\tc@z.com\td@w.com\t`)
  }
})

it('maps the paste caret through separator changes caused by malformed suffixes', () => {
  const result = pasteRecipientInput('a@x.com\t"Bob <b@y.com\tc@z.com', 0, 0, 'd@d.com\te@e.com\t')
  expect(result.value).toBe('d@d.com\te@e.com\ta@x.com\t"Bob <b@y.com\tc@z.com')
  expect(result.caret).toBe('d@d.com\te@e.com\t'.length)
})

it('splits a field into its entries and the token being typed, and back', () => {
  const value = '"Lee, Ann" <ann@x.com>, b@y.com, ca'
  expect(splitRecipients(value)).toEqual({ entries: ['"Lee, Ann" <ann@x.com>', 'b@y.com'], tail: 'ca' })
  expect(joinRecipients(['"Lee, Ann" <ann@x.com>', 'b@y.com'], 'ca')).toBe(value)
  expect(joinRecipients([], 'ca')).toBe('ca')
  expect(joinRecipients(['a@x.com'])).toBe('a@x.com, ')
  // An entry that would swallow a comma keeps a hard boundary.
  expect(joinRecipients(['"unfinished', 'b@y.com'])).toBe('"unfinished\tb@y.com\t')
})

it('reads a complete address left unseparated as an entry at rest', () => {
  expect(isCompleteRecipient('bob@x.com')).toBe(true)
  expect(isCompleteRecipient('Bob <bob@x.com>')).toBe(true)
  expect(isCompleteRecipient('bob@x')).toBe(true)
  expect(isCompleteRecipient('bob')).toBe(false)
  expect(isCompleteRecipient('Bob <bob@x')).toBe(false)
  expect(settledRecipients('a@x.com, Bob <bob@x.com>')).toEqual({ entries: ['a@x.com', 'Bob <bob@x.com>'], tail: '' })
  expect(settledRecipients('a@x.com, bo')).toEqual({ entries: ['a@x.com'], tail: 'bo' })
})

it('parses the name and address a chip shows', () => {
  expect(parseRecipient('"Lee, Ann" <ann@x.com>')).toEqual({ name: 'Lee, Ann', addr: 'ann@x.com' })
  expect(parseRecipient('"Say \\"hi\\"" <s@x.com>')).toEqual({ name: 'Say "hi"', addr: 's@x.com' })
  expect(parseRecipient('Bob <bob@x.com>')).toEqual({ name: 'Bob', addr: 'bob@x.com' })
  expect(parseRecipient(' bob@x.com ')).toEqual({ name: '', addr: 'bob@x.com' })
})

it('finds recipients with no @', () => {
  expect(incompleteRecipients('Ann <ann@example.com>, botest', 'lee@example.com', 'bob')).toEqual(['botest', 'bob'])
  expect(incompleteRecipients('ann@example.com, ', undefined, '')).toEqual([])
})

it('keeps only the addresses of named recipients in a rule', () => {
  expect(ruleAddresses('Lee, Ann <ann@client.example>')).toBe('ann@client.example')
  expect(ruleAddresses('"Lee, Ann" <ann@client.example>, ')).toBe('ann@client.example, ')
  expect(ruleAddresses('bob@client.example, Lee, Ann <ann@client.example>, Cy <cy@client.example>')).toBe(
    'bob@client.example, ann@client.example, cy@client.example',
  )
  for (const value of ['', 'Lee, Ann', 'Lee, Ann <ann@cl', 'Acme, ann@client.example, ', '@client.example']) {
    expect(ruleAddresses(value)).toBe(value)
  }
})

it('keeps the caret in place through a rewrite', () => {
  // `|` marks the caret.
  const rewrite = (marked: string) => {
    const caret = marked.indexOf('|')
    const result = rewriteRecipients(marked.replace('|', ''), caret, ruleAddresses)
    return `${result.value.slice(0, result.caret)}|${result.value.slice(result.caret)}`
  }
  expect(rewrite('Roe, Bo <bo@x.example>, |ann@x.example')).toBe('bo@x.example, |ann@x.example')
  expect(rewrite('Roe, Bo <bo@x.example>|, ann@x.example')).toBe('bo@x.example|, ann@x.example')
  expect(rewrite('bo@x.example, |Lee, Ann <ann@x.example>')).toBe('bo@x.example, |ann@x.example')
  // Not finished yet, so not rewritten.
  expect(rewrite('Roe, Bo <bo@x.example>|ann@x.example')).toBe('Roe, Bo <bo@x.example>|ann@x.example')
  expect(ruleAddresses('Ann <ann@x.example>, acme ')).toBe('ann@x.example, acme ')
})
