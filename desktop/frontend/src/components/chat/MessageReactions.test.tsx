import { expect, test } from 'bun:test'
import { renderToStaticMarkup } from 'react-dom/server'

import { MessageReactions } from './MessageReactions'

const reaction = (emoji: string, from_name: string, outgoing = false) => ({
  emoji,
  from_name,
  from_addr: `${from_name.toLowerCase()}@example.com`,
  outgoing,
})

test('groups reactions by emoji and names who reacted', () => {
  const html = renderToStaticMarkup(
    <MessageReactions reactions={[reaction('👍', 'Alice'), reaction('🎉', 'Bob'), reaction('👍', 'Me', true)]} />,
  )
  expect(html.match(/role="img"/g)).toHaveLength(2)
  expect(html).toContain('title="Alice, You"')
  expect(html).toContain('title="Bob"')
})
