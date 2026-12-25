import { expect, it } from 'bun:test'
import { Archive, Folder, MessageCircle, MessagesSquare } from 'lucide-react'
import { folderIcon } from './folderIcon'

it('tells chats from folders, whatever they are called', () => {
  const icon = (id: string, account_id = 'chat:a1') => folderIcon({ id, name: 'Archive', role: 'folder', account_id })
  expect(icon('all')).toBe(MessagesSquare)
  expect(icon('chat-7')).toBe(MessageCircle)
  expect(icon('space-7')).toBe(Folder)
  expect(icon('Archive', 'm1')).toBe(Archive)
})
