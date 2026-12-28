import { afterEach, beforeEach, expect, spyOn, test } from 'bun:test'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { settleConfirm, ui$ } from '../../states/ui'
import { profiles$ } from '../../states/profiles'
import * as openDrafts from '../../states/openDrafts'
import { ProfilesSettingsPanel, readableOnTheWay, sameServerAddress, type ProfileEntry } from './ProfilesSettingsPanel'

let calls: { command: string; payload: any }[]
let profiles: ProfileEntry[]
let active: string
let windowsOpen: boolean
let signIn: string
/** Settles the sign-in waiting for the browser. */
let browser: { finish: () => void; fail: (err: Error) => void }

const studio: ProfileEntry = {
  id: 'server-0123456789abcdef',
  url: 'https://mail.example.com',
  signed_in_as: 'ada',
  name: '',
  server_name: 'Studio mail',
  label: 'Studio mail',
  signed_out: false,
}

beforeEach(() => {
  calls = []
  profiles$.set(null)
  profiles = []
  active = 'local'
  windowsOpen = false
  signIn = 'local'
  ui$.confirm.set(null)
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          calls.push({ command, payload })
          if (command === 'profile.serverInfo') {
            if (!payload.url.includes('example')) throw new Error('not a Meron server')
            const url = payload.url.startsWith('http://') ? payload.url : 'https://mail.example.com'
            return {
              url,
              name: 'Studio mail',
              sign_in: signIn,
              mailbox_hosts: 'any',
            }
          }
          if (command === 'profile.cancelSignIn') browser.fail(new Error('Sign-in was cancelled.'))
          if (command === 'profile.addServer' && signIn === 'oidc') {
            await new Promise<void>((finish, fail) => (browser = { finish, fail }))
            profiles = [studio]
            return { id: studio.id, label: studio.label }
          }
          if (command === 'profile.addServer') {
            if (payload.password !== 'correct horse') throw new Error('wrong name or password')
            profiles = [studio]
            return { id: studio.id, label: studio.label }
          }
          if (command === 'profile.remove') {
            if (windowsOpen && !payload.force) return { windows_open: true }
            profiles = []
          }
          if (command === 'profile.switch') return windowsOpen && !payload.force ? { windows_open: true } : { ok: true }
          return { active, profiles }
        },
      },
    },
  }
})
afterEach(cleanup)

const sent = (command: string) => calls.filter((call) => call.command === command).map((call) => call.payload)

test('signs in to a server, by its address then its account, and opens it', async () => {
  const view = render(<ProfilesSettingsPanel />)
  fireEvent.click(await view.findByText('Sign in to a Meron server'))
  fireEvent.change(view.getByLabelText('Server address'), {
    target: { value: 'nowhere' },
  })
  fireEvent.click(view.getByText('Continue'))
  await view.findByText('not a Meron server')

  fireEvent.change(view.getByLabelText('Server address'), {
    target: { value: 'mail.example.com' },
  })
  fireEvent.click(view.getByText('Continue'))
  // The server signs in by user name.
  fireEvent.change(await view.findByLabelText('User name'), {
    target: { value: 'ada' },
  })
  fireEvent.change(view.getByLabelText('Password'), {
    target: { value: 'wrong' },
  })
  fireEvent.click(view.getByText('Sign in'))
  await view.findByText('wrong name or password')

  fireEvent.change(view.getByLabelText('Password'), {
    target: { value: 'correct horse' },
  })
  fireEvent.click(view.getByText('Sign in'))
  await waitFor(() => expect(sent('profile.switch')).toEqual([{ id: studio.id }]))
  expect(sent('profile.addServer').at(-1)).toEqual({
    url: 'https://mail.example.com',
    user: 'ada',
    password: 'correct horse',
    name: '',
    into: '',
    plain_http: false,
  })
  await view.findByText('Studio mail')
})

test('opens, renames and signs out of a server', async () => {
  profiles = [studio]
  const view = render(<ProfilesSettingsPanel />)
  await view.findByText('Studio mail')
  expect(view.getByText('Signed in as ada')).toBeTruthy()
  fireEvent.click(view.getByText('Open'))
  await waitFor(() => expect(sent('profile.switch')).toEqual([{ id: studio.id }]))

  fireEvent.click(view.getByLabelText('Edit server'))
  fireEvent.change(view.getByLabelText('Name (optional)'), {
    target: { value: 'Work' },
  })
  fireEvent.click(view.getByText('Save'))
  await waitFor(() => expect(sent('profile.rename')).toEqual([{ id: studio.id, name: 'Work' }]))

  fireEvent.click(view.getByLabelText('Sign out'))
  await waitFor(() => expect(ui$.confirm.get()).not.toBeNull())
  expect(ui$.confirm.get()!.message).toContain('Studio mail')
  settleConfirm(true)
  await waitFor(() => expect(sent('profile.remove')).toEqual([{ id: studio.id }]))
  await waitFor(() => expect(view.queryByText('Studio mail')).toBeNull())
})

test("edits a server's address and user, signing in again into its profile", async () => {
  profiles = [studio]
  active = studio.id
  const view = render(<ProfilesSettingsPanel />)
  await view.findByText('Studio mail')
  fireEvent.click(view.getByLabelText('Edit server'))
  const address = view.getByLabelText('Server address') as HTMLInputElement
  expect(address.value).toBe(studio.url)
  expect((view.getByLabelText('User name') as HTMLInputElement).value).toBe('ada')
  // Only the name changed: no password asked for.
  expect(view.getByText('Leave empty to stay signed in.')).toBeTruthy()
  fireEvent.change(address, { target: { value: 'mail.example.com/' } })
  expect(view.getByText('Leave empty to stay signed in.')).toBeTruthy()
  fireEvent.change(address, { target: { value: 'https://new.example.com' } })
  expect(view.getByText('Enter your password to sign in again.')).toBeTruthy()
  fireEvent.change(view.getByLabelText('Password'), {
    target: { value: 'correct horse' },
  })
  fireEvent.click(view.getByText('Sign in'))
  await waitFor(() =>
    expect(sent('profile.addServer')).toEqual([
      {
        url: 'https://new.example.com',
        user: 'ada',
        password: 'correct horse',
        name: '',
        into: studio.id,
        plain_http: false,
      },
    ]),
  )
  expect(sent('profile.rename')).toEqual([])
})

test('closes the form of a server signed out of', async () => {
  profiles = [studio]
  const view = render(<ProfilesSettingsPanel />)
  await view.findByText('Studio mail')
  fireEvent.click(view.getByLabelText('Edit server'))
  expect(view.getByLabelText('Server address')).toBeTruthy()
  fireEvent.click(view.getByLabelText('Sign out'))
  await waitFor(() => expect(ui$.confirm.get()).not.toBeNull())
  settleConfirm(true)
  await waitFor(() => expect(view.queryByLabelText('Server address')).toBeNull())
})

test("saves the drafts before signing in again on a server's profile", async () => {
  const order: string[] = []
  const saving = spyOn(openDrafts, 'saveOpenDrafts').mockImplementation(async () => {
    order.push('save')
    return true
  })
  const invoke = (window as any).go.main.App.Invoke
  ;(window as any).go.main.App.Invoke = (command: string, payload: any) => {
    if (command === 'profile.addServer') order.push('sign in')
    return invoke(command, payload)
  }
  try {
    document.head.innerHTML = `<meta name="meron-profile" content="${studio.id}">`
    profiles = [studio]
    active = studio.id
    const view = render(<ProfilesSettingsPanel />)
    await view.findByText('Studio mail')
    fireEvent.click(view.getByText('Sign in to a Meron server'))
    fireEvent.change(view.getByPlaceholderText('https://mail.example.com'), {
      target: { value: 'mail.example.com' },
    })
    fireEvent.click(view.getByText('Continue'))
    fireEvent.change(await view.findByLabelText('User name'), {
      target: { value: 'ada' },
    })
    fireEvent.change(view.getByLabelText('Password'), {
      target: { value: 'correct horse' },
    })
    fireEvent.click(view.getByText('Sign in'))
    await waitFor(() => expect(order.slice(0, 2)).toEqual(['save', 'sign in']))
  } finally {
    saving.mockRestore()
    document.head.innerHTML = ''
  }
})

test('tells the address Go keeps from a new one', () => {
  expect(sameServerAddress('mail.example.com', 'https://mail.example.com')).toBe(true)
  expect(sameServerAddress(' https://mail.example.com/ ', 'https://mail.example.com')).toBe(true)
  expect(sameServerAddress('https://mail.example.com/meron/', 'https://mail.example.com/meron')).toBe(true)
  expect(sameServerAddress('http://mail.example.com', 'https://mail.example.com')).toBe(false)
  expect(sameServerAddress('https://mail.example.com:8443', 'https://mail.example.com')).toBe(false)
  expect(sameServerAddress('https://mail.example.com:443', 'https://mail.example.com:443')).toBe(true)
  expect(sameServerAddress('mail.example.com', 'https://mail.example.com:443')).toBe(true)
  expect(sameServerAddress('not a url', 'https://mail.example.com')).toBe(false)
})

test('a server that signed this app out is signed in to again, into its profile', async () => {
  profiles = [{ ...studio, signed_out: true }]
  const view = render(<ProfilesSettingsPanel />)
  await view.findByText('Signed out')
  // Neither: this computer's is open, and the server's can't be.
  expect(view.queryByText('Open')).toBeNull()
  fireEvent.click(view.getByLabelText('Sign in'))
  const user = (await view.findByLabelText('User name')) as HTMLInputElement
  expect(user.value).toBe('ada')
  fireEvent.change(view.getByLabelText('Password'), {
    target: { value: 'correct horse' },
  })
  fireEvent.click(view.getByText('Sign in'))
  await waitFor(() => expect(sent('profile.addServer').at(-1)?.into).toBe(studio.id))
})

test('asks first when switching closes open windows', async () => {
  profiles = [studio]
  windowsOpen = true
  const view = render(<ProfilesSettingsPanel />)
  fireEvent.click(await view.findByText('Open'))
  await waitFor(() => expect(ui$.confirm.get()?.message).toContain('composer windows will close'))
  settleConfirm(false)
  await waitFor(() => expect(sent('profile.switch')).toEqual([{ id: studio.id }]))
  fireEvent.click(view.getByText('Open'))
  await waitFor(() => expect(ui$.confirm.get()).not.toBeNull())
  settleConfirm(true)
  await waitFor(() =>
    expect(sent('profile.switch').at(-1)).toEqual({
      id: studio.id,
      force: true,
    }),
  )
})

test('warns before signing in over plain HTTP off this computer', async () => {
  expect(readableOnTheWay('http://mail.example.com')).toBe(true)
  expect(readableOnTheWay('http://127.0.0.1:8090')).toBe(false)
  expect(readableOnTheWay('http://localhost:8090')).toBe(false)
  expect(readableOnTheWay('http://127.mail.example.com')).toBe(true)
  expect(readableOnTheWay('https://mail.example.com')).toBe(false)

  const view = render(<ProfilesSettingsPanel />)
  fireEvent.click(await view.findByText('Sign in to a Meron server'))
  fireEvent.change(view.getByLabelText('Server address'), {
    target: { value: 'http://mail.example.com' },
  })
  fireEvent.click(view.getByText('Continue'))
  fireEvent.change(await view.findByLabelText('User name'), {
    target: { value: 'ada' },
  })
  fireEvent.change(view.getByLabelText('Password'), {
    target: { value: 'correct horse' },
  })
  fireEvent.click(view.getByText('Sign in'))
  await waitFor(() => expect(ui$.confirm.get()?.message).toContain('unencrypted'))
  settleConfirm(false)
  await new Promise((resolve) => setTimeout(resolve, 20))
  expect(sent('profile.addServer')).toEqual([])
  fireEvent.click(view.getByText('Sign in'))
  await waitFor(() => expect(ui$.confirm.get()).not.toBeNull())
  settleConfirm(true)
  await waitFor(() => expect(sent('profile.addServer').at(-1)?.plain_http).toBe(true))
})

test('asks before signing out of the open profile closes its windows', async () => {
  profiles = [studio]
  active = studio.id
  windowsOpen = true
  const view = render(<ProfilesSettingsPanel />)
  fireEvent.click(await view.findByLabelText('Sign out'))
  await waitFor(() => expect(ui$.confirm.get()).not.toBeNull())
  settleConfirm(true)
  await waitFor(() => expect(ui$.confirm.get()?.message).toContain('composer windows will close'))
  settleConfirm(false)
  await new Promise((resolve) => setTimeout(resolve, 20))
  expect(sent('profile.remove')).toEqual([{ id: studio.id }])
  expect(view.getByText('Studio mail')).toBeTruthy()
})

test('signs in through the browser where the server has users sign in there', async () => {
  signIn = 'oidc'
  const view = render(<ProfilesSettingsPanel />)
  fireEvent.click(await view.findByText('Sign in to a Meron server'))
  fireEvent.change(view.getByLabelText('Server address'), {
    target: { value: 'mail.example.com' },
  })
  fireEvent.click(view.getByText('Continue'))
  await view.findByText('This server signs you in through your browser.')
  expect(view.queryByLabelText('Password')).toBeNull()
  fireEvent.click(view.getByText('Sign in'))
  await view.findByText('Finish signing in using your browser, then return here.')

  // Given up: no error to tell, and nothing opened.
  fireEvent.click(view.getByText('Cancel'))
  await waitFor(() => expect(sent('profile.cancelSignIn')).toHaveLength(1))
  await waitFor(() => expect((view.getByText('Sign in to a Meron server') as HTMLElement).isConnected).toBe(true))
  expect(view.queryByRole('alert')).toBeNull()
  expect(sent('profile.switch')).toEqual([])

  fireEvent.click(view.getByText('Sign in to a Meron server'))
  fireEvent.change(view.getByLabelText('Server address'), {
    target: { value: 'mail.example.com' },
  })
  await waitFor(() => expect((view.getByText('Continue').closest('button') as HTMLButtonElement).disabled).toBe(false))
  fireEvent.click(view.getByText('Continue'))
  await view.findByText('This server signs you in through your browser.')
  fireEvent.click(view.getByText('Sign in'))
  await view.findByText('Finish signing in using your browser, then return here.')
  browser.finish()
  await waitFor(() => expect(sent('profile.switch')).toEqual([{ id: studio.id }]))
})

test('edits a server signed in to through the browser without a password', async () => {
  signIn = 'oidc'
  profiles = [{ ...studio, signed_out: true }]
  const view = render(<ProfilesSettingsPanel />)
  fireEvent.click(await view.findByLabelText('Edit server'))
  await view.findByText('This server signs you in through your browser.')
  expect(view.queryByText('Password')).toBeNull()
  const submit = view.getAllByText('Sign in').at(-1)!
  fireEvent.click(submit)
  await view.findByText('Finish signing in using your browser, then return here.')
  expect(sent('profile.addServer').at(-1)).toMatchObject({
    into: studio.id,
    password: '',
  })
  // Leaving the page ends it.
  view.unmount()
  await waitFor(() => expect(sent('profile.cancelSignIn')).toHaveLength(1))
})
