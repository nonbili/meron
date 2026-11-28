import { describe, expect, it } from 'bun:test'
import { isKanbanCopyModifier } from './useKanbanBoard'

describe('isKanbanCopyModifier', () => {
  it('is Ctrl off macOS and Option on it', () => {
    expect(isKanbanCopyModifier({ ctrlKey: true, altKey: false }, false)).toBe(true)
    expect(isKanbanCopyModifier({ ctrlKey: false, altKey: true }, false)).toBe(false)
    expect(isKanbanCopyModifier({ ctrlKey: false, altKey: true }, true)).toBe(true)
    // Ctrl+click is a right-click on macOS.
    expect(isKanbanCopyModifier({ ctrlKey: true, altKey: false }, true)).toBe(false)
  })
})
