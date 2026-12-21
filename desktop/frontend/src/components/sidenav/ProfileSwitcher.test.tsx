import { afterEach, beforeEach, expect, it, spyOn } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { settleConfirm, ui$ } from '../../states/ui'
import * as openDrafts from '../../states/openDrafts'
import { profiles$ } from '../../states/profiles'
import { ProfileSwitcher } from './ProfileSwitcher'

let calls: { command: string; payload: any }[] = []
let previousGo: any

const servers = [
  {
    id: 'server-1',
    url: 'https://mail.example.com',
    signed_in_as: 'ada',
    name: '',
    server_name: 'Studio mail',
    label: 'Studio mail',
    signed_out: false,
  },
  {
    id: 'server-2',
    url: 'https://old.example.com',
    signed_in_as: 'ada',
    name: '',
    server_name: 'Old mail',
    label: 'Old mail',
    signed_out: true,
  },
]
const list = { active: 'server-1', profiles: [...servers] }

beforeEach(() => {
  calls = []
  list.profiles = [...servers]
  profiles$.set(null)
  previousGo = (window as any).go
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          calls.push({ command, payload })
          if (command === 'profile.list') return list
          return { ok: true }
        },
      },
    },
  }
})

afterEach(() => {
  cleanup()
  document.head.innerHTML = ''
  ui$.settingsOpen.set(false)
  ui$.accountSettingsId.set('')
  ;(window as any).go = previousGo
})

it('switches to another profile from the side navigation, not to one signed out', async () => {
  document.head.innerHTML = '<meta name="meron-profile" content="server-1">'
  const view = render(<ProfileSwitcher className="" />)
  const button = await waitFor(() => view.getByRole('button', { name: 'Studio mail — Switch profile' }))
  fireEvent.click(button)
  expect(view.getByText('Signed in as ada')).toBeTruthy()
  expect(view.getByText('Old mail').closest('button')?.disabled).toBe(true)
  await act(async () => {
    fireEvent.click(view.getByText('This device'))
  })
  expect(calls.filter((call) => call.command === 'profile.switch').map((call) => call.payload)).toEqual([
    { id: 'local' },
  ])
})

it('opens Settings › Profiles from its menu', async () => {
  document.head.innerHTML = '<meta name="meron-profile" content="local">'
  const view = render(<ProfileSwitcher className="" />)
  fireEvent.click(await waitFor(() => view.getByRole('button', { name: 'This device — Switch profile' })))
  fireEvent.click(view.getByText('Profiles'))
  expect(ui$.settingsOpen.peek()).toBe(true)
  expect(ui$.accountSettingsId.peek()).toBe('profiles')
})

it('leaves a profile with no account from the setup screen, named, without Settings', async () => {
  document.head.innerHTML = '<meta name="meron-profile" content="server-1">'
  const view = render(<ProfileSwitcher className="" setup />)
  const button = await waitFor(() => view.getByRole('button', { name: 'Studio mail — Switch profile' }))
  expect(button.textContent).toBe('Studio mail')
  fireEvent.click(button)
  expect(view.queryByText('Profiles')).toBeNull()
  await act(async () => {
    fireEvent.click(view.getByText('This device'))
  })
  expect(calls.filter((call) => call.command === 'profile.switch').map((call) => call.payload)).toEqual([
    { id: 'local' },
  ])
})

it('stays out of the way with no server to switch to, and outside the desktop app', async () => {
  document.head.innerHTML = '<meta name="meron-profile" content="local">'
  list.profiles.splice(0)
  const none = render(<ProfileSwitcher className="" />)
  await waitFor(() => expect(calls.some((call) => call.command === 'profile.list')).toBe(true))
  expect(none.queryByRole('button')).toBeNull()
  cleanup()
  document.head.innerHTML = ''
  calls = []
  const web = render(<ProfileSwitcher className="" />)
  expect(web.queryByRole('button')).toBeNull()
  expect(calls).toEqual([])
})

it('shows, and goes, as Settings › Profiles adds and signs out of servers', async () => {
  document.head.innerHTML = '<meta name="meron-profile" content="local">'
  list.profiles = []
  const view = render(<ProfileSwitcher className="" />)
  await waitFor(() => expect(profiles$.peek()).not.toBeNull())
  expect(view.queryByRole('button')).toBeNull()
  act(() => profiles$.set({ active: 'local', profiles: servers }))
  expect(view.getByRole('button', { name: 'This device — Switch profile' })).toBeTruthy()
  act(() => profiles$.set({ active: 'local', profiles: [] }))
  expect(view.queryByRole('button')).toBeNull()
})

it('saves the drafts before switching, and asks when some could not be', async () => {
  const order: string[] = []
  const saving = spyOn(openDrafts, 'saveOpenDrafts').mockImplementation(async () => {
    order.push('save')
    return saved
  })
  let saved = true
  const invoke = (window as any).go.main.App.Invoke
  ;(window as any).go.main.App.Invoke = (command: string, payload: any) => {
    if (command === 'profile.switch') order.push('switch')
    return invoke(command, payload)
  }
  try {
    document.head.innerHTML = '<meta name="meron-profile" content="server-1">'
    const view = render(<ProfileSwitcher className="" />)
    const pick = async () => {
      fireEvent.click(await waitFor(() => view.getByRole('button', { name: 'Studio mail — Switch profile' })))
      await act(async () => {
        fireEvent.click(view.getByText('This device'))
      })
    }
    await pick()
    await waitFor(() => expect(order).toEqual(['save', 'switch']))

    saved = false
    order.length = 0
    await pick()
    await waitFor(() =>
      expect(ui$.confirm.get()?.message).toBe(
        "Some drafts couldn't be saved. If you switch profiles now, they will be lost.",
      ),
    )
    await act(async () => settleConfirm(false))
    expect(order).toEqual(['save'])
  } finally {
    saving.mockRestore()
    ui$.confirm.set(null)
  }
})

it('says so when Go refuses the switch', async () => {
  const saving = spyOn(openDrafts, 'saveOpenDrafts').mockResolvedValue(true)
  const invoke = (window as any).go.main.App.Invoke
  ;(window as any).go.main.App.Invoke = (command: string, payload: any) =>
    command === 'profile.switch' ? Promise.reject(new Error('servers.json: read-only')) : invoke(command, payload)
  try {
    document.head.innerHTML = '<meta name="meron-profile" content="server-1">'
    const view = render(<ProfileSwitcher className="" />)
    fireEvent.click(await waitFor(() => view.getByRole('button', { name: 'Studio mail — Switch profile' })))
    await act(async () => {
      fireEvent.click(view.getByText('This device'))
    })
    await waitFor(() => expect(ui$.toast.get()).toBe('servers.json: read-only'))
    expect(ui$.toastTone.get()).toBe('error')
    ui$.toast.set('')
  } finally {
    saving.mockRestore()
  }
})
