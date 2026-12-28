import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { testAccount } from '../../test/account'
import { accounts$ } from '../../states/accounts'
import { deletableFolder, emptiableFolder } from '../../states/mailFolders'
import { offerInvitation, type SharedInfo } from '../../states/sharing'
import { settleConfirm, ui$ } from '../../states/ui'
import type { Account, Folder, SystemCheck } from '../../types'
import { AccountSharingGroup } from './AccountSharingGroup'

const team: Account = testAccount({
  id: 'mail-team',
  email: 'team@example.org',
})
const owned: Account = {
  ...team,
  shared: { member: false, permanent_delete: false },
}
const joined: Account = {
  ...team,
  shared: { member: true, permanent_delete: false },
}

const people = [
  { name: 'ada@example.org', owner: true, you: true },
  { id: 'm1', name: 'bob@example.org', owner: false, you: false },
]
const info: SharedInfo = {
  id: team.id,
  email: team.email,
  owner: true,
  permanent_delete: false,
  max_people: 5,
  people,
  invitations: [],
}

describe('shared mailboxes', () => {
  let calls: { method: string; payload: any }[]
  let answers: Record<string, unknown>
  let previousGo: PropertyDescriptor | undefined
  const gateway = document.createElement('meta')
  gateway.name = 'meron-gateway'

  beforeEach(() => {
    calls = []
    answers = { 'shared.members': info }
    document.head.append(gateway)
    ui$.system.set({ sharing: true } as SystemCheck)
    previousGo = Object.getOwnPropertyDescriptor(window, 'go')
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (method: string, payload: unknown) => {
            calls.push({ method, payload })
            return answers[method] ?? {}
          },
        },
      },
    }
  })

  afterEach(() => {
    cleanup()
    gateway.remove()
    ui$.system.set(null)
    ui$.confirm.set(null)
    accounts$.set([])
    if (previousGo) Object.defineProperty(window, 'go', previousGo)
    else delete (window as any).go
  })

  const called = (method: string) => calls.filter((call) => call.method === method).map((call) => call.payload)

  it('is offered only where mailboxes can be shared, and asks first', async () => {
    const { rerender, container } = render(<AccountSharingGroup account={team} shareable={false} />)
    expect(container.textContent).toBe('')
    rerender(<AccountSharingGroup account={team} shareable />)
    fireEvent.click(screen.getByRole('button', { name: 'Share' }))
    expect(ui$.confirm.title.get()).toBe('Share team@example.org?')
    settleConfirm(false)
    await Promise.resolve()
    expect(called('shared.share')).toEqual([])
    fireEvent.click(screen.getByRole('button', { name: 'Share' }))
    settleConfirm(true)
    await waitFor(() => expect(called('shared.share')).toEqual([{ id: team.id }]))
  })

  it('gives its owner a link once, and has them take people out', async () => {
    answers['shared.invite'] = {
      id: 'i1',
      expires: '2030-01-08T00:00:00Z',
      path: '/join/i1.token',
    }
    render(<AccountSharingGroup account={owned} shareable />)
    await screen.findByText('ada@example.org (you)')
    fireEvent.click(screen.getByRole('button', { name: 'Create link' }))
    const link = await screen.findByRole<HTMLInputElement>('textbox')
    expect(link.value).toBe(`${window.location.origin}/join/i1.token`)

    answers['shared.setPermanentDelete'] = { ...info, permanent_delete: true }
    const toggle = screen.getByRole('switch')
    await waitFor(() => expect((toggle as HTMLButtonElement).disabled).toBe(false))
    fireEvent.click(toggle)
    await waitFor(() => expect(toggle.getAttribute('aria-checked')).toBe('true'))
    expect(called('shared.setPermanentDelete')).toEqual([{ id: team.id, enabled: true }])

    answers['shared.removeMember'] = { ...info, people: people.slice(0, 1) }
    fireEvent.click(screen.getByRole('button', { name: 'Remove' }))
    settleConfirm(true)
    await waitFor(() => expect(screen.queryByText('bob@example.org')).toBeNull())
    expect(called('shared.removeMember')).toEqual([{ id: team.id, member: 'm1' }])
  })

  it('lets a member see who is in it, and leave', async () => {
    answers['shared.members'] = { ...info, owner: false }
    render(<AccountSharingGroup account={joined} shareable={false} />)
    await screen.findByText('bob@example.org')
    for (const name of ['Remove', 'Create link', 'Stop sharing']) {
      expect(screen.queryByRole('button', { name })).toBeNull()
    }
    expect(screen.queryByRole('switch')).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Leave mailbox' }))
    settleConfirm(true)
    await waitFor(() => expect(called('shared.leave')).toEqual([{ id: team.id }]))
  })

  it('leaves a member the folders alone, and its Trash unless they may empty it', () => {
    const folder = (id: string, role: string) => ({ id, name: id, role, account_id: team.id }) as Folder
    const can = () => [!!deletableFolder(folder('Projects', 'folder'), []), !!emptiableFolder(folder('Trash', 'trash'))]
    accounts$.set([owned])
    expect(can()).toEqual([true, true])
    accounts$.set([joined])
    expect(can()).toEqual([false, false])
    accounts$.set([{ ...joined, shared: { member: true, permanent_delete: true } }])
    expect(can()).toEqual([false, true])
  })

  it('offers the mailbox of an invitation in the address, once', async () => {
    answers['shared.invitation'] = { email: team.email, owner: 'ada@example.org' }
    window.location.hash = '#join=i1.token'
    const offered = offerInvitation()
    await waitFor(() => expect(ui$.confirm.title.get()).toBe('Join team@example.org?'))
    expect(window.location.hash).toBe('')
    const lookedAt = calls.length
    settleConfirm(true)
    await offered
    expect(calls.length).toBe(lookedAt + 1)
    expect(called('shared.join')).toEqual([{ token: 'i1.token' }])
    await offerInvitation()
    expect(called('shared.invitation')).toHaveLength(1)
  })
})
