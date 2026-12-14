import { describe, expect, it } from 'bun:test'
import { MIN_FOLDED_LINES, foldedLineCount } from './longBodyFold'
import { MESSAGE_BODY_MAX_HEIGHT } from './messageHelpers'

describe('foldedLineCount', () => {
  it('leaves a body that fits the bubble whole', () => {
    expect(foldedLineCount(MESSAGE_BODY_MAX_HEIGHT, 24)).toBe(0)
    expect(foldedLineCount(120, 24)).toBe(0)
  })

  // Folding away a line or two would save less room than the button takes.
  it('leaves a body just over the cap whole', () => {
    expect(foldedLineCount(MESSAGE_BODY_MAX_HEIGHT + 24 * (MIN_FOLDED_LINES - 1), 24)).toBe(0)
  })

  it('counts the lines a long body hides, a partly hidden one included', () => {
    expect(foldedLineCount(MESSAGE_BODY_MAX_HEIGHT + 24 * 10 + 5, 24)).toBe(11)
  })

  it('never folds without a usable line height', () => {
    expect(foldedLineCount(5000, 0)).toBe(0)
    expect(foldedLineCount(5000, Number.NaN)).toBe(0)
  })
})
