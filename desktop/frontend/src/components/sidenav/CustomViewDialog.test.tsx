import { afterEach, beforeEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import type { CustomView } from '../../lib/customViews'
import { accounts$ } from '../../states/accounts'
import { settings$ } from '../../states/settings'
import { ui$ } from '../../states/ui'
import type { Account } from '../../types'
import { CustomViewDialog } from './CustomViewDialog'

const view: CustomView = { id: 'v', name: 'Friends', folders: [{ accountId: 'acc-1', folderId: 'INBOX' }] }
const previousGo = (window as any).go

beforeEach(() => {
  ;(window as any).go = { main: { App: { Invoke: async () => ({ folders: [] }) } } }
  accounts$.set([
    { id: 'acc-1', email: 'ada@example.com', provider: 'imap' } as Account,
    { id: 'acc-2', email: 'ada@example.org', provider: 'imap' } as Account,
  ])
})
afterEach(() => {
  cleanup()
  accounts$.set([])
  settings$.customViews.set([])
  ;(window as any).go = previousGo
})

/** Edit `edited` by `steps`, and give what is saved. */
async function saved(edited: CustomView, steps: (dialog: ReturnType<typeof render>) => void) {
  settings$.customViews.set([edited])
  const dialog = render(<CustomViewDialog view={edited} onClose={() => {}} />)
  steps(dialog)
  await act(async () => void fireEvent.click(dialog.getByText('Done')))
  return settings$.customViews.peek()[0]
}
const button = (dialog: ReturnType<typeof render>, name: string) => dialog.getByRole('button', { name })

it('lists people in place of a search, and keeps the search for going back', async () => {
  const searching = { ...view, query: 'from:grace' }
  const people = await saved(searching, (dialog) => {
    fireEvent.click(button(dialog, 'People'))
    expect(dialog.queryByLabelText('Search')).toBeNull()
    fireEvent.click(dialog.getByRole('switch', { name: 'Separate accounts' }))
  })
  expect([people.groupBy, people.query ?? '']).toEqual(['personAccount', ''])
  cleanup()
  const back = await saved(searching, (dialog) => {
    fireEvent.click(button(dialog, 'People'))
    fireEvent.click(button(dialog, 'Messages'))
  })
  expect([back.groupBy ?? '', back.query]).toEqual(['', 'from:grace'])
})

it('opens on what the smart folder lists, and leaves a newer grouping alone', async () => {
  const same = await saved({ ...view, groupBy: 'personAccount' }, (dialog) => {
    expect(button(dialog, 'People').getAttribute('aria-pressed')).toBe('true')
    expect(dialog.getByRole('switch', { name: 'Separate accounts' }).getAttribute('aria-checked')).toBe('true')
  })
  expect(same.groupBy).toBe('personAccount')
  cleanup()
  expect((await saved({ ...view, groupBy: 'newer' }, () => {})).groupBy).toBe('newer')
})

it('takes in the mail chosen, and leaves what a newer version does alone', async () => {
  const people = { ...view, groupBy: 'person', include: ['newer', 'newsletters'] }
  const edited = await saved(people, (dialog) => {
    const automated = dialog.getByRole('switch', { name: 'Automated mail' })
    const newsletters = dialog.getByRole('switch', { name: 'Newsletters and mailing lists' })
    expect([automated, newsletters].map((row) => row.getAttribute('aria-checked'))).toEqual(['false', 'true'])
    fireEvent.click(automated)
    fireEvent.click(newsletters)
  })
  expect(edited.include).toEqual(['newer', 'automated'])
})

it('leaves no search over the people of a smart folder made from one', async () => {
  ui$.query.set('from:grace')
  const dialog = render(
    <CustomViewDialog initial={{ name: 'Grace', query: 'from:grace', folders: view.folders }} onClose={() => {}} />,
  )
  // Cleared here, it is on screen still.
  fireEvent.change(dialog.getByLabelText('Search'), { target: { value: '' } })
  fireEvent.click(button(dialog, 'People'))
  await act(async () => void fireEvent.click(dialog.getByText('Done')))
  expect(settings$.customViews.peek()[0].groupBy).toBe('person')
  expect(ui$.query.peek()).toBe('')
  ui$.selectedAccount.set('')
})
