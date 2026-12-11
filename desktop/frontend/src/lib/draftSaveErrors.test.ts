import { describe, expect, it } from 'bun:test'
import { draftSaveErrorMessage } from './draftSaveErrors'

describe('draftSaveErrorMessage', () => {
  it('asks to reconnect instead of showing the raw sidecar error', () => {
    expect(draftSaveErrorMessage('sidecar save_draft error: account needs reconnect: acc-1')).toBe(
      'Draft not saved: reconnect this account',
    )
  })

  it('keeps other failures in context', () => {
    expect(draftSaveErrorMessage(new Error('offline'))).toBe('Draft autosave failed: offline')
  })
})
