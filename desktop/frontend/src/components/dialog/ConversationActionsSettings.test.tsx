import { afterEach, expect, it } from 'bun:test'
import { cleanup, fireEvent, render } from '@testing-library/react'
import { ConversationFooterSettings } from './ConversationActionsSettings'
import { DEFAULT_CONVERSATION_FOOTER_ACTIONS, settings$ } from '../../states/settings'

afterEach(() => {
  cleanup()
  settings$.conversationFooterActions.set(DEFAULT_CONVERSATION_FOOTER_ACTIONS)
})

it('adds, removes, reorders and resets the buttons at the bottom', () => {
  const view = render(<ConversationFooterSettings />)
  expect(view.queryByRole('button', { name: 'Reset to default' })).toBeNull()

  fireEvent.click(view.getByRole('switch', { name: 'Tags' }))
  fireEvent.click(view.getByRole('switch', { name: 'Forward' }))
  expect(settings$.conversationFooterActions.peek()).toEqual(['reply', 'replyAll', 'delete', 'tags'])

  fireEvent.keyDown(view.getAllByRole('button', { name: 'Drag to reorder' })[3], { key: 'ArrowUp' })
  expect(settings$.conversationFooterActions.peek()).toEqual(['reply', 'replyAll', 'tags', 'delete'])

  fireEvent.click(view.getByRole('button', { name: 'Reset to default' }))
  expect(settings$.conversationFooterActions.peek()).toEqual(DEFAULT_CONVERSATION_FOOTER_ACTIONS)
})
