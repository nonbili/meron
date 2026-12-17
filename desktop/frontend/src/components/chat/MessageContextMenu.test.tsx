import { afterEach, expect, it } from 'bun:test'
import { cleanup, fireEvent, render } from '@testing-library/react'
import '../../states/compose'
import type { Message } from '../../types'
import { MessageContextMenu } from './MessageContextMenu'

afterEach(cleanup)

const message = { id: 'm1', account_id: 'ada@example.com', folder_id: 'INBOX', body: 'Read the post' } as Message

it('offers the link as well as the text selected by right-clicking it', () => {
  const copied: string[] = []
  const runtime = (window as any).runtime
  ;(window as any).runtime = {
    ClipboardSetText: async (text: string) => {
      copied.push(text)
      return true
    },
  }
  try {
    const state = { x: 0, y: 0, message, linkUrl: 'https://example.com/x', selection: 'the post' }
    const view = render(<MessageContextMenu state={state} isRSS={false} onClose={() => {}} />)
    expect(view.getByText('Open link')).toBeTruthy()
    fireEvent.click(view.getByText('Copy link address'))
    fireEvent.click(view.getByText('Copy'))
    expect(copied).toEqual(['https://example.com/x', 'the post'])
  } finally {
    ;(window as any).runtime = runtime
  }
})
