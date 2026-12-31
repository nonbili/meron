import { testAccount } from '../../test/account'
import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { accounts$ } from '../../states/accounts'
import { caldav$ } from '../../states/caldav'
import { sameDavAccount, type OnlineAccount } from '../../states/onlineAccounts'
import { ui$ } from '../../states/ui'
import { AddressBooks } from '../contacts/AddressBooks'
import { AccountDialog } from './AccountDialog'
import { CalendarAccountsPanel } from './CalendarAccountsPanel'

const mail: OnlineAccount = {
  id: 'goa-mail',
  name: 'ada@example.test',
  provider: 'IMAP and SMTP',
  mail: {
    email: 'ada@example.test',
    sender_name: 'Ada Example',
    username: 'ada',
    imap_host: 'imap.example.test',
    imap_port: 1143,
    imap_security: 'starttls',
    smtp_host: 'smtp.example.test',
    smtp_port: 465,
    smtp_security: 'tls',
  },
}
const cloud: OnlineAccount = {
  id: 'goa-cloud',
  name: 'ada@cloud.example.test',
  provider: 'Nextcloud',
  calendar: { server: 'https://cloud.example.test/remote.php/dav', username: 'ada' },
  contacts: { server: 'https://cloud.example.test/remote.php/dav', username: 'ada' },
}
const PASSWORD = 'Password (blank uses the one in GNOME)'

describe("setting up from the desktop's accounts", () => {
  let calls: { command: string; payload: any }[]
  let online: OnlineAccount[]
  let books: unknown[]
  let previousGo: PropertyDescriptor | undefined

  const sent = (command: string) => calls.filter((call) => call.command === command).map((call) => call.payload)
  const show = async (element: React.ReactElement) => {
    await act(async () => void render(element))
  }
  const press = async (name: string) => {
    await act(async () => fireEvent.click(screen.getByRole('button', { name })))
  }

  beforeEach(() => {
    calls = []
    online = [mail, cloud]
    books = []
    accounts$.set([])
    caldav$.accounts.set([])
    ui$.setupMode.set('gmail')
    ui$.reconnectAccountId.set('')
    ui$.system.set(null)
    ui$.setupOpen.set(true)
    previousGo = Object.getOwnPropertyDescriptor(window, 'go')
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: any) => {
            calls.push({ command, payload })
            if (command === 'onlineAccounts.list') return { accounts: online }
            if (command === 'account.addPassword') throw new Error('refused')
            if (command === 'carddav.accounts') return { accounts: books }
            if (command === 'carddav.add') return { account_id: 'book' }
            if (command === 'caldav.accounts') return { accounts: caldav$.accounts.peek() }
            return {}
          },
        },
      },
    }
  })

  afterEach(() => {
    cleanup()
    accounts$.set([])
    caldav$.accounts.set([])
    ui$.setupOpen.set(false)
    ui$.setupMode.set('gmail')
    if (previousGo) Object.defineProperty(window, 'go', previousGo)
    else delete (window as any).go
  })

  it('fills in the mail form and saves without the password passing through', async () => {
    await show(<AccountDialog />)
    expect(screen.queryByRole('button', { name: `Set up: ${cloud.name}` })).toBeNull()
    await press(`Set up: ${mail.name}`)
    expect(sent('account.addPassword')).toEqual([])
    expect((screen.getByLabelText(PASSWORD, { selector: 'input' }) as HTMLInputElement).value).toBe('')
    await press('Save Account')
    expect(sent('account.addPassword')).toEqual([
      expect.objectContaining({
        online_account_id: 'goa-mail',
        password: '',
        email: 'ada@example.test',
        sender_name: 'Ada Example',
        username: 'ada',
        imap_host: 'imap.example.test',
        imap_port: 1143,
        tls: false,
        starttls: true,
        smtp_host: 'smtp.example.test',
        smtp_port: 465,
        smtp_tls: true,
        smtp_starttls: false,
      }),
    ])
  })

  it('uses a typed password, and asks for one once the address changes', async () => {
    await show(<AccountDialog />)
    await press(`Set up: ${mail.name}`)
    fireEvent.change(screen.getByLabelText(PASSWORD, { selector: 'input' }), { target: { value: 'typed' } })
    await press('Save Account')
    expect(sent('account.addPassword')[0].password).toBe('typed')
    expect('online_account_id' in sent('account.addPassword')[0]).toBe(false)
    fireEvent.change(screen.getByLabelText(PASSWORD, { selector: 'input' }), { target: { value: '' } })
    fireEvent.change(screen.getByLabelText('Email Address'), { target: { value: 'sam@example.test' } })
    expect(screen.queryByLabelText(PASSWORD, { selector: 'input' })).toBeNull()
    expect((screen.getByRole('button', { name: 'Save Account' }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('drops the servers it filled in once the address changes', async () => {
    await show(<AccountDialog />)
    await press(`Set up: ${mail.name}`)
    await press('Advanced server settings')
    expect(screen.getByDisplayValue('imap.example.test')).toBeTruthy()
    fireEvent.change(screen.getByLabelText(PASSWORD, { selector: 'input' }), { target: { value: 'typed' } })
    fireEvent.change(screen.getByLabelText('Email Address'), { target: { value: 'sam@example.org' } })
    expect(screen.queryByDisplayValue('imap.example.test')).toBeNull()
    expect(screen.queryByDisplayValue('smtp.example.test')).toBeNull()
    expect(screen.queryByDisplayValue('ada')).toBeNull()
    expect(screen.queryByDisplayValue('Ada Example')).toBeNull()
    expect(screen.queryByDisplayValue('typed')).toBeNull()
  })

  it('asks for a password once a server is edited', async () => {
    await show(<AccountDialog />)
    await press(`Set up: ${mail.name}`)
    await press('Advanced server settings')
    fireEvent.change(screen.getByDisplayValue('smtp.example.test'), { target: { value: 'other.example.test' } })
    expect(screen.queryByLabelText(PASSWORD, { selector: 'input' })).toBeNull()
    expect((screen.getByRole('button', { name: 'Save Account' }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('tells services on one host apart by their paths', () => {
    const dav = { server: 'https://dav.example.test/team-b/', username: 'ada' }
    expect(sameDavAccount(dav, 'https://dav.example.test/team-a/', 'ada')).toBe(false)
    expect(sameDavAccount(dav, 'https://dav.example.test/team-b', 'Ada')).toBe(true)
    expect(sameDavAccount(dav, 'dav.example.test', 'ada')).toBe(true)
    expect(sameDavAccount(dav, 'https://dav.example.test/team-b/sub/', 'ada')).toBe(false)
    expect(sameDavAccount(dav, 'http://dav.example.test/team-b/', 'ada')).toBe(false)
  })

  it('leaves out mail accounts that are here, and shows nothing without any', async () => {
    accounts$.set([testAccount({ id: 'ada', email: 'Ada@Example.test' })])
    await show(<AccountDialog />)
    expect(screen.queryByText('GNOME Online Accounts')).toBeNull()
  })

  it('connects a calendar', async () => {
    await show(<CalendarAccountsPanel />)
    expect(screen.queryByRole('button', { name: `Set up: ${mail.name}` })).toBeNull()
    await press(`Set up: ${cloud.name}`)
    expect(sent('caldav.add')).toEqual([])
    await press('Connect')
    expect(sent('caldav.add')).toEqual([
      expect.objectContaining({
        server_url: cloud.calendar!.server,
        username: 'ada',
        password: '',
        online_account_id: 'goa-cloud',
      }),
    ])
  })

  it("does not fall back to a mail account's password for an edited server", async () => {
    accounts$.set([testAccount({ id: 'ada', email: 'ada@example.test', username: 'ada', auth_type: 'password' })])
    const forms = [
      [<CalendarAccountsPanel />, cloud.calendar!.server],
      [<AddressBooks onChange={() => {}} />, cloud.contacts!.server],
    ] as const
    for (const [form, server] of forms) {
      await show(form)
      await press(`Set up: ${cloud.name}`)
      const connect = () => screen.getByRole('button', { name: 'Connect' }) as HTMLButtonElement
      expect(connect().disabled).toBe(false)
      fireEvent.change(screen.getByDisplayValue(server), { target: { value: 'https://other.example.test/' } })
      expect(connect().disabled).toBe(true)
      cleanup()
    }
  })

  it('connects an address book', async () => {
    await show(<AddressBooks onChange={() => {}} />)
    await press(`Set up: ${cloud.name}`)
    await press('Connect')
    expect(sent('carddav.add')).toEqual([
      expect.objectContaining({
        server_url: cloud.contacts!.server,
        username: 'ada',
        password: '',
        online_account_id: 'goa-cloud',
      }),
    ])
  })

  it('leaves out an address book that is connected', async () => {
    books = [{ id: 'book', username: 'ADA', server: 'https://cloud.example.test/', books: [] }]
    await show(<AddressBooks onChange={() => {}} />)
    expect(screen.queryByText('GNOME Online Accounts')).toBeNull()
  })
})
