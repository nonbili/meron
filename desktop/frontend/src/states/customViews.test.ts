import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { testAccount } from '../test/account'
import { accounts$ } from './accounts'
import { saveCustomView, viewFoldersOf } from './customViews'
import { mail$ } from './mail'
import { settings$ } from './settings'

const view = (id: string, name: string) => ({ id, name, folders: [{ accountId: 'acc-1', folderId: 'INBOX' }] })

describe('saveCustomView', () => {
  let previousGo: unknown
  let fail: (error: Error) => void = () => {}

  beforeEach(() => {
    previousGo = (window as any).go
    // The first write of the test hangs until it is failed; later ones succeed.
    let writes = 0
    const first = new Promise((_, reject) => (fail = reject))
    ;(window as any).go = { main: { App: { Invoke: async () => (writes++ === 0 ? {} : writes === 2 ? first : {}) } } }
    settings$.customViews.set([view('a', 'Before')])
  })

  afterEach(() => {
    settings$.customViews.set([])
    if (previousGo === undefined) delete (window as any).go
    else (window as any).go = previousGo
  })

  it('puts an edited view back when it cannot be saved', async () => {
    const saved = saveCustomView(view('a', 'After'))
    expect(settings$.customViews.get().map((item) => item.name)).toEqual(['After'])
    fail(new Error('disk full'))
    expect(await saved.catch((error) => error.message)).toBe('disk full')
    expect(settings$.customViews.get().map((item) => item.name)).toEqual(['Before'])
  })

  it('takes a new view out again, keeping later edits', async () => {
    const saved = saveCustomView(view('b', 'New'))
    settings$.customViews.set([...settings$.customViews.peek(), view('c', 'Later')])
    fail(new Error('disk full'))
    expect(await saved.catch((error) => error.message)).toBe('disk full')
    expect(settings$.customViews.get().map((item) => item.name)).toEqual(['Before', 'Later'])
  })
})

describe('viewFoldersOf', () => {
  afterEach(() => {
    settings$.customViews.set([])
    accounts$.set([])
    mail$.foldersByAccount.set({})
  })

  it('leaves out missing accounts and folders, once the folders are known', () => {
    const folder = (id: string, role = '') => ({
      id,
      account_id: 'acc-1',
      name: id,
      role,
      unread: 0,
      delimiter: '/',
      notify: false,
    })
    const entry = (accountId: string, folderId: string) => ({ accountId, folderId })
    accounts$.set([testAccount({ id: 'acc-1' })] as any)
    settings$.customViews.set([
      { id: 'a', name: 'A', folders: [entry('acc-1', 'Kept'), entry('acc-1', 'Deleted'), entry('gone', 'INBOX')] },
    ])
    const shown = () => viewFoldersOf('view:a').map((item) => item.folderId)

    mail$.foldersByAccount['acc-1'].set([folder('INBOX', 'inbox')])
    expect(shown()).toEqual(['Kept', 'Deleted'])
    mail$.foldersByAccount['acc-1'].set([folder('INBOX', 'inbox'), folder('Kept')])
    expect(shown()).toEqual(['Kept'])
  })
})
