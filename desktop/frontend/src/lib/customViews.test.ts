import { expect, test } from 'bun:test'
import type { Folder } from '../types'
import {
  isMergedAccount,
  isPeopleView,
  isViewAccount,
  sanitizeCustomViews,
  viewAccountId,
  viewIdOf,
  viewUnread,
} from './customViews'

const folder = (id: string, unread: number, role = ''): Folder => ({
  id,
  account_id: 'a',
  name: id,
  role,
  delimiter: '/',
  unread,
  notify: false,
})

test('a view is addressed by an account id of its own', () => {
  expect(viewIdOf(viewAccountId('v1'))).toBe('v1')
  expect(isViewAccount('unified')).toBe(false)
  expect(isMergedAccount('unified')).toBe(true)
  expect(isMergedAccount(viewAccountId('v1'))).toBe(true)
  expect(isMergedAccount('ana@example.com')).toBe(false)
})

test('stored views drop what cannot be shown and keep the rest in order', () => {
  expect(sanitizeCustomViews({})).toBeNull()
  expect(
    sanitizeCustomViews([
      { id: 'v1', name: ' Work ', folders: [{ accountId: 'a', folderId: 'x' }, { accountId: 'a' }, null] },
      { id: 'v1', name: 'Again', folders: [] },
      { id: 'v2', name: ' ' },
      { id: 'v3', name: 'Empty' },
      { id: 'v4', name: 'Boss', query: ' from:boss ', folders: [] },
      { id: 'v5', name: 'Blank', query: ' ', folders: [] },
      { id: 'v6', name: 'Icon', folders: [], avatarUrl: '/media/avatars/v6/a.png' },
      { id: 'v7', name: 'Remote', folders: [], avatarUrl: 'https://example.com/a.png' },
    ]),
  ).toEqual([
    { id: 'v1', name: 'Work', folders: [{ accountId: 'a', folderId: 'x' }] },
    { id: 'v3', name: 'Empty', folders: [] },
    { id: 'v4', name: 'Boss', query: 'from:boss', folders: [] },
    { id: 'v5', name: 'Blank', folders: [] },
    { id: 'v6', name: 'Icon', folders: [], avatarUrl: '/media/avatars/v6/a.png' },
    { id: 'v7', name: 'Remote', folders: [] },
  ])
})

test('a view keeps how it is grouped, and lists people unless it is a saved search', () => {
  const view = { id: 'v', name: 'People', folders: [] }
  const stored = [
    { ...view, groupBy: 'person' },
    { ...view, id: 'w', groupBy: 'newer' },
    { ...view, id: 'x', groupBy: 'person', query: 'from:ada' },
    { ...view, id: 'y', groupBy: 3 },
    { ...view, id: 'z', groupBy: 'personAccount' },
  ]
  const views = sanitizeCustomViews(stored)!
  expect(views.map((item) => item.groupBy)).toEqual(['person', 'newer', 'person', undefined, 'personAccount'])
  expect(views.map(isPeopleView)).toEqual([true, false, false, false, true])
})

test('a view keeps what it takes in, without what is no kind of mail', () => {
  const view = { id: 'v', name: 'People', folders: [], groupBy: 'person' }
  const views = sanitizeCustomViews([
    { ...view, include: ['automated', 3, 'newer'] },
    { ...view, id: 'w', include: [] },
    { ...view, id: 'x', include: 'automated' },
  ])!
  expect(views.map((item) => item.include)).toEqual([['automated', 'newer'], undefined, undefined])
})

test('unread counts add up only the folders in the view', () => {
  const view = {
    id: 'v1',
    name: 'Work',
    folders: [
      { accountId: 'a', folderId: 'inbox' },
      { accountId: 'a', folderId: 'INBOX/one' },
      { accountId: 'gone', folderId: 'x' },
    ],
  }
  const folders = { a: [folder('INBOX', 2, 'inbox'), folder('INBOX/one', 3), folder('INBOX/two', 9)] }
  expect(viewUnread(view, folders)).toBe(5)
})

test('a saved search has no unread count to tell', () => {
  const view = { id: 'v1', name: 'Boss', query: 'from:boss', folders: [{ accountId: 'a', folderId: 'inbox' }] }
  expect(viewUnread(view, { a: [folder('INBOX', 2, 'inbox')] })).toBe(0)
})
