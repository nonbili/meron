import { describe, expect, it } from 'bun:test'
import { offscreenRowClassFor } from './offscreenRow'

describe('offscreenRowClassFor', () => {
  it('skips rows out of view in Chromium', () => {
    const windows = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0'
    expect(offscreenRowClassFor(`${windows} Safari/537.36 Edg/159.0.0.0`)).toContain('content-visibility')
  })

  it('leaves them in WebKit, where a click on one just scrolled into view could be lost', () => {
    const webkit = 'AppleWebKit/605.1.15 (KHTML, like Gecko)'
    expect(offscreenRowClassFor(`Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) ${webkit}`)).toBe('')
    expect(offscreenRowClassFor(`Mozilla/5.0 (X11; Linux x86_64) ${webkit} Version/27.0 Safari/605.1.15`)).toBe('')
  })
})
