import { afterEach, beforeEach, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { accounts$, LOCAL_ACCOUNT_ID } from '../../states/accounts'
import {
  defaultSyncChoices,
  defaultSyncStatus,
  sync$,
  type SyncAccount,
  type SyncChoices,
  type SyncDevice,
  type SyncStatus,
} from '../../states/sync'
import { settleConfirm, ui$ } from '../../states/ui'
import type { Account } from '../../types'
import { AccountPanel } from './AccountPanel'
import { RuleActions } from './RuleActions'
import { SyncSettingsPanel } from './SyncSettingsPanel'
import { seedAppConstants } from '../../states/appConstantsTestFixture'

seedAppConstants()

const mailAccount = (id: string, extra: Partial<Account> = {}): Account =>
  ({
    id,
    email: `${id}@example.test`,
    display_name: id,
    provider: 'custom',
    auth_type: 'password',
    imap_host: 'imap.example.test',
    imap_port: 993,
    smtp_host: 'smtp.example.test',
    smtp_port: 465,
    tls: true,
    ...extra,
  }) as Account

let calls: { command: string; payload: any }[]
let mockStatus: SyncStatus
let mockDevices: SyncDevice[]
let mockChoices: SyncChoices
let mockForwarding: string | null
let mockDirectory: SyncAccount[]

beforeEach(() => {
  calls = []
  mockStatus = defaultSyncStatus()
  mockDevices = []
  mockChoices = defaultSyncChoices()
  mockForwarding = null
  mockDirectory = []
  sync$.status.set(defaultSyncStatus())
  sync$.devices.set([])
  sync$.choices.set(defaultSyncChoices())
  sync$.forwardingDevice.set(null)
  sync$.accountsDirectory.set([])
  sync$.loaded.set(false)
  sync$.joinSummary.set(null)
  accounts$.set([
    mailAccount('work', { id: 'work@example.test', email: 'work@example.test', display_name: 'Work' }),
    mailAccount(LOCAL_ACCOUNT_ID, { id: LOCAL_ACCOUNT_ID, email: '', provider: 'local', auth_type: 'local' }),
  ])
  ui$.confirm.set(null)
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          calls.push({ command, payload })
          switch (command) {
            case 'sync.defaultDeviceName':
              return { name: 'Studio-Mac' }
            case 'sync.pickFolder':
              return { path: '/Users/alex/Syncthing/Meron' }
            case 'sync.status':
              return mockStatus
            case 'sync.devices':
              return { devices: mockDevices }
            case 'sync.get_choices':
              return { choices: mockChoices, forwarding_device: mockForwarding }
            case 'sync.accounts_directory':
              return { accounts: mockDirectory }
            case 'sync.enable':
              mockStatus = {
                ...defaultSyncStatus(),
                enabled: true,
                folder_path: payload.folder_path ?? null,
                transport_kind: payload.webdav ? 'webdav' : 'folder',
                webdav_url: payload.webdav?.url ?? null,
                webdav_username: payload.webdav?.username ?? null,
                webdav_proxy: payload.webdav?.proxy ?? null,
                device_id: 'dev-local',
                last_sync_ms: Date.now(),
              }
              mockDevices = [
                {
                  device_id: 'dev-local',
                  name: payload.device_name,
                  platform: 'desktop',
                  this_device: true,
                  last_sync_ms: Date.now(),
                  choices: mockChoices,
                  pending: false,
                },
              ]
              mockForwarding = 'dev-local'
              return mockStatus
            case 'sync.join':
              mockStatus = {
                ...defaultSyncStatus(),
                enabled: true,
                folder_path: payload.folder_path ?? null,
                transport_kind: payload.webdav ? 'webdav' : 'folder',
                webdav_url: payload.webdav?.url ?? null,
                webdav_username: payload.webdav?.username ?? null,
                device_id: 'dev-joined',
                waiting_for_confirmation: true,
                waiting_for: 'MacBook',
              }
              return mockStatus
            case 'sync.update_webdav_password':
              return mockStatus
            case 'sync.set_webdav_proxy':
              mockStatus = { ...mockStatus, webdav_proxy: payload.proxy }
              return mockStatus
            case 'sync.disable':
              mockStatus = defaultSyncStatus()
              mockDevices = []
              mockForwarding = null
              return mockStatus
            case 'sync.invite':
              return {
                payload: { location: { type: 'folder' }, group_id: 'g1', invite_id: 'i1', secret: 's1' },
                join_code: payload.include_password ? 'meron1-with-password' : 'meron1-eyJ0ZXN0Ijp0cnVlfQ',
                expires_ms: Date.now() + 600_000,
              }
            case 'sync.set_choices':
              mockChoices = payload.choices
              if ('forwarding_device' in payload) mockForwarding = payload.forwarding_device
              return { choices: mockChoices, forwarding_device: mockForwarding }
            case 'sync.remove_device':
              mockDevices = mockDevices.filter((d) => d.device_id !== payload.device_id)
              return mockStatus
            case 'sync.now':
              mockStatus = { ...mockStatus, last_sync_ms: Date.now(), last_error: null }
              return mockStatus
            case 'pgp.account.status':
              return { enabled: false, has_own_key: false, sign_plain: false, own_keys: [] }
            default:
              return { ok: true }
          }
        },
      },
    },
  }
})

afterEach(() => {
  if (ui$.confirm.peek()) settleConfirm(false)
  cleanup()
})

test('setup enables sync with picked folder and default device name', async () => {
  const view = render(<SyncSettingsPanel />)
  await waitFor(() => expect((view.getByLabelText('Device name') as HTMLInputElement).value).toBe('Studio-Mac'))

  fireEvent.click(view.getByText('Choose folder…'))
  await waitFor(() => expect(view.getByText('/Users/alex/Syncthing/Meron')).toBeTruthy())

  fireEvent.click(view.getByRole('switch', { name: 'Sync this device' }))
  await waitFor(() =>
    expect(calls.find((c) => c.command === 'sync.enable')?.payload).toEqual({
      folder_path: '/Users/alex/Syncthing/Meron',
      device_name: 'Studio-Mac',
    }),
  )
  expect(await view.findByText('Devices (1)')).toBeTruthy()
})

test('join flow pastes a join code, picks folder, and shows waiting status', async () => {
  const view = render(<SyncSettingsPanel />)
  fireEvent.click(await view.findByText('Join a sync group'))

  fireEvent.change(view.getByLabelText('Join code'), { target: { value: 'meron1-examplecode' } })
  fireEvent.click(view.getByText('Choose folder…'))
  await waitFor(() => expect(view.getByText('/Users/alex/Syncthing/Meron')).toBeTruthy())

  fireEvent.click(view.getByRole('button', { name: 'Join sync group' }))
  await waitFor(() =>
    expect(calls.find((c) => c.command === 'sync.join')?.payload).toEqual({
      folder_path: '/Users/alex/Syncthing/Meron',
      device_name: 'Studio-Mac',
      join_code: 'meron1-examplecode',
    }),
  )
  expect(await view.findByText('Waiting for MacBook')).toBeTruthy()
})

test('WebDAV setup can save credentials, rotate the password, switch the proxy, and opt in to sharing it', async () => {
  const view = render(<SyncSettingsPanel />)
  fireEvent.click(await view.findByRole('button', { name: 'WebDAV' }))
  const webdav = {
    url: 'https://dav.example.test/shared/',
    username: 'fixture',
    password: 'fictional-password',
    proxy: 'direct',
  }
  fireEvent.change(view.getByLabelText('WebDAV URL'), { target: { value: webdav.url } })
  fireEvent.change(view.getByLabelText('Username'), { target: { value: webdav.username } })
  fireEvent.change(view.getByLabelText('Password'), { target: { value: webdav.password } })
  fireEvent.click(view.getByRole('button', { name: 'Direct' }))
  fireEvent.click(view.getByRole('switch', { name: 'Sync this device' }))
  await view.findByText(webdav.url)
  expect(calls.find((call) => call.command === 'sync.enable')?.payload).toEqual({ webdav, device_name: 'Studio-Mac' })

  fireEvent.click(view.getByRole('button', { name: 'App proxy' }))
  await waitFor(() =>
    expect(calls.find((call) => call.command === 'sync.set_webdav_proxy')?.payload).toEqual({ proxy: 'global' }),
  )

  fireEvent.change(view.getByLabelText('Update WebDAV password'), { target: { value: 'fictional-replacement' } })
  fireEvent.click(view.getByRole('button', { name: 'Save' }))
  await waitFor(() =>
    expect(calls.find((call) => call.command === 'sync.update_webdav_password')?.payload).toEqual({
      password: 'fictional-replacement',
    }),
  )

  fireEvent.click(view.getByRole('button', { name: 'Add a device' }))
  await view.findByDisplayValue('meron1-eyJ0ZXN0Ijp0cnVlfQ')
  const include = view.getByRole('checkbox', { name: 'Include WebDAV password' }) as HTMLInputElement
  expect(include.checked).toBe(false)
  fireEvent.click(include)
  expect(await view.findByText('Anyone who sees this code will have your WebDAV password.')).toBeTruthy()
  await view.findByDisplayValue('meron1-with-password')
  fireEvent.click(include)
  await view.findByDisplayValue('meron1-eyJ0ZXN0Ijp0cnVlfQ')
  expect(calls.filter((call) => call.command === 'sync.invite').map((call) => call.payload.include_password)).toEqual([
    false,
    true,
    false,
  ])
})

test('WebDAV join prefills the endpoint and accepts a password included in the code', async () => {
  const view = render(<SyncSettingsPanel />)
  fireEvent.click(await view.findByText('Join a sync group'))
  const location = { type: 'webdav', url: 'https://dav.example.test/shared/', username: 'fixture' }
  const encoded = (payload: object) => 'meron1-' + btoa(JSON.stringify(payload)).replace(/=+$/, '')
  const joinButton = view.getByRole('button', { name: 'Join sync group' }) as HTMLButtonElement

  fireEvent.change(view.getByLabelText('Join code'), { target: { value: encoded({ location }) } })
  expect(view.getByDisplayValue(location.url)).toBeTruthy()
  expect(view.getByLabelText('Password')).toBeTruthy()
  expect(joinButton.disabled).toBe(true)

  const code = encoded({ location, password: 'fictional-password' })
  fireEvent.change(view.getByLabelText('Join code'), { target: { value: code } })
  expect(view.queryByLabelText('Password')).toBeNull()
  fireEvent.click(joinButton)
  await waitFor(() =>
    expect(calls.find((call) => call.command === 'sync.join')?.payload).toEqual({
      webdav: { url: location.url, username: location.username, password: '', proxy: 'global' },
      device_name: 'Studio-Mac',
      join_code: code,
    }),
  )
})

test('enabled panel shows devices, warnings, Add a device QR dialog, confirmations, remote accounts, and forwarding picker', async () => {
  mockStatus = {
    ...defaultSyncStatus(),
    enabled: true,
    folder_path: '/Users/alex/Sync',
    device_id: 'dev-1',
    last_sync_ms: Date.now() - 120_000,
  }
  mockChoices = defaultSyncChoices()
  mockForwarding = 'dev-1'
  mockDevices = [
    {
      device_id: 'dev-1',
      name: 'MacBook',
      platform: 'desktop',
      this_device: true,
      last_sync_ms: Date.now() - 120_000,
      choices: mockChoices,
      pending: false,
    },
    {
      device_id: 'dev-2',
      name: 'Linux',
      platform: 'desktop',
      this_device: false,
      last_sync_ms: Date.now() - 300_000,
      choices: { ...mockChoices, tasks: false },
      pending: false,
    },
    {
      device_id: 'dev-3',
      name: 'Tablet',
      platform: 'mobile',
      this_device: false,
      last_sync_ms: null,
      choices: null,
      pending: true,
    },
  ]
  mockDirectory = [
    {
      device_id: 'dev-2',
      device_name: 'Linux',
      id: 'old@isp.test',
      engine: 'mail',
      email: 'old@isp.test',
      avatar_url: '',
    },
  ]

  const view = render(<SyncSettingsPanel />)
  expect(await view.findByText('Devices (3)')).toBeTruthy()
  expect(view.getByText('Synced 2 min ago')).toBeTruthy()
  expect(view.getByText('This device')).toBeTruthy()
  expect(view.getByText('Waiting for confirmation')).toBeTruthy()
  expect(view.getByText('Tasks is only enabled on MacBook.')).toBeTruthy()

  // Passwords toggle asks for extra confirmation.
  fireEvent.click(view.getByRole('switch', { name: 'Passwords' }))
  await waitFor(() => expect(ui$.confirm.get()?.title).toBe('Sync passwords?'))
  await act(async () => settleConfirm(false))
  expect(calls.some((c) => c.command === 'sync.set_choices')).toBe(false)

  fireEvent.click(view.getByRole('switch', { name: 'Passwords' }))
  await waitFor(() => expect(ui$.confirm.get()?.title).toBe('Sync passwords?'))
  await act(async () => settleConfirm(true))
  await waitFor(() => expect(calls.find((c) => c.command === 'sync.set_choices')?.payload.choices.passwords).toBe(true))

  // OpenPGP own keys toggle asks for extra confirmation.
  calls = []
  fireEvent.click(view.getByRole('switch', { name: 'OpenPGP own keys' }))
  await waitFor(() => expect(ui$.confirm.get()?.title).toBe('Sync OpenPGP own keys?'))
  await act(async () => settleConfirm(true))
  await waitFor(() => expect(calls.find((c) => c.command === 'sync.set_choices')?.payload.choices.pgp_own).toBe(true))

  // Selected accounts includes remote account marked "On Linux" and excludes Local Folders.
  calls = []
  fireEvent.click(view.getByText('Selected accounts'))
  await waitFor(() => expect(view.getByText('old@isp.test')).toBeTruthy())
  expect(view.getByText('On Linux')).toBeTruthy()
  expect(view.queryByText('Local Folders')).toBeNull()

  fireEvent.click(view.getByText('Select all'))
  await waitFor(() =>
    expect(calls.at(-1)?.payload.choices.scope).toEqual({
      all: false,
      accounts: ['work@example.test', 'old@isp.test'],
    }),
  )

  // Forwarding device picker switches forwarding_device.
  calls = []
  const forwardSelect = view.getByRole('combobox') as HTMLSelectElement
  fireEvent.change(forwardSelect, { target: { value: 'dev-2' } })
  await waitFor(() =>
    expect(calls.find((c) => c.command === 'sync.set_choices')?.payload.forwarding_device).toBe('dev-2'),
  )

  // Add a device dialog renders QR code SVG, join code, countdown, and no WebDAV password checkbox.
  fireEvent.click(view.getByText('Add a device'))
  expect(await view.findByRole('img', { name: 'Device sync QR code' })).toBeTruthy()
  expect((view.getByLabelText('Join code') as HTMLTextAreaElement).value).toBe('meron1-eyJ0ZXN0Ijp0cnVlfQ')
  expect(view.getByText(/Expires in/)).toBeTruthy()
  expect(view.queryByText(/WebDAV/i)).toBeNull()
  fireEvent.click(view.getByText('Close'))

  // Removing a device warns about downloaded data and passwords.
  calls = []
  fireEvent.click(view.getAllByRole('button', { name: 'Remove' })[1])
  await waitFor(() => expect(ui$.confirm.get()?.title).toBe('Remove Linux?'))
  expect(ui$.confirm.get()?.message).toContain('cannot take back data already downloaded')
  expect(ui$.confirm.get()?.message).toContain('passwords')
  await act(async () => settleConfirm(true))
  await waitFor(() =>
    expect(calls.find((c) => c.command === 'sync.remove_device')?.payload).toEqual({ device_id: 'dev-2' }),
  )
})

test('AccountPanel shows From sync badge and Sign in to finish setup for synced OAuth accounts', () => {
  const oauthSynced = mailAccount('alex@gmail.test', {
    id: 'alex@gmail.test',
    email: 'alex@gmail.test',
    display_name: 'Alex',
    provider: 'gmail',
    auth_type: 'gmail_oauth',
    from_sync: true,
    needs_reconnect: true,
  })
  const view = render(<AccountPanel account={oauthSynced} />)
  expect(view.getByText('From sync')).toBeTruthy()
  expect(view.getByText('Sign in to finish setup')).toBeTruthy()
})

test('RuleActions displays forwarding device note while device sync is on', () => {
  const view = render(
    <RuleActions
      values={{
        tags: '',
        mark_read: false,
        star: false,
        copy_folder: '',
        copy_account: '',
        forward_to: 'dest@example.test',
        move_to: '',
        folder: '',
        folder_account: '',
      }}
      shown={['forward']}
      sent={false}
      trashHint=""
      forwardingDevice="MacBook"
      copyLabel={() => ''}
      moveLabel={() => ''}
      onChange={() => {}}
    />,
  )
  expect(view.getByText('Forwards are sent from MacBook.')).toBeTruthy()
})
