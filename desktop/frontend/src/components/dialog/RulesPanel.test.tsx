import { afterEach, expect, it, spyOn } from 'bun:test'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { accounts$ } from '../../states/accounts'
import { mail$ } from '../../states/mail'
import type { Rule, RuleCondition, RuleStatus } from '../../states/mailRules'
import { settleConfirm, ui$ } from '../../states/ui'
import type { Account } from '../../types'
import { RulesPanel } from './RulesPanel'

const from = (value: string): RuleCondition[] => [{ field: 'from', value, negate: false }]

const bills: Rule = {
  id: 'r1',
  conditions: from('billing'),
  match_any: false,
  tags: ['finance'],
  mark_read: true,
  star: false,
  move_to: 'archive',
  folder: '',
  folder_account: '',
  accounts: [],
  copy_folder: '',
  copy_account: '',
  disabled: false,
}

const ran: string[] = []
const stopped: string[] = []
let statusReply: RuleStatus = { log: [], running: {} }
let matches = 0
let withoutBody = 0
let storedRules: Rule[] = []

function addAction(view: ReturnType<typeof render>, name: string) {
  fireEvent.click(view.getByRole('button', { name: 'Add action' }))
  fireEvent.click(view.getByRole('button', { name }))
}

function stubCore(initial: Rule[], refuse = false) {
  const saved: Rule[][] = []
  storedRules = initial
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          if (command === 'mail.rules') return { rules: storedRules }
          if (command === 'mail.ruleSource') {
            const { id: _id, disabled: _disabled, ...rule } = payload.rule
            return { source: JSON.stringify({ meron_rule: 1, rule }, null, 2) }
          }
          if (command === 'mail.parseRule') {
            const source = JSON.parse(payload.source)
            if (source.meron_rule !== 1) throw new Error('unknown rule format')
            return { rules: [{ ...source.rule, id: '', disabled: true }] }
          }
          // An empty list would keep the folder picker polling into later tests, overwriting their folders.
          if (command === 'mail.folderList') {
            const inbox = { id: 'INBOX', name: 'Inbox', account_id: payload.account_id, role: 'inbox', unread: 0 }
            return { folders: [inbox] }
          }
          if (command === 'mail.tagList') return { tags: [{ tag: 'receipts', count: 2 }] }
          if (command === 'mail.ruleMatches' || command === 'mail.runRule') {
            const current = storedRules.find((rule) => rule.id === payload.id)
            if (JSON.stringify(payload.expected_rule) !== JSON.stringify(current)) {
              throw new Error('review the changed rule before running it')
            }
          }
          if (command === 'mail.ruleMatches') return { count: matches, without_body: withoutBody }
          if (command === 'mail.ruleStatus') return statusReply
          if (command === 'mail.stopRule') {
            stopped.push(payload.id)
            statusReply = { log: [], running: {} }
            return { ok: true }
          }
          if (command === 'mail.runRule') {
            ran.push(payload.id)
            return { count: matches }
          }
          if (command !== 'mail.setRules') return { tags: [] }
          if (refuse) throw new Error('a rule needs an action')
          if (JSON.stringify(payload.expected_rules) !== JSON.stringify(storedRules)) {
            return { rules: storedRules, conflict: true }
          }
          saved.push(payload.rules)
          storedRules = payload.rules.map((rule: Rule, at: number) => ({ ...rule, id: rule.id || `new${at}` }))
          return { rules: storedRules }
        },
      },
    },
  }
  return saved
}

afterEach(() => {
  cleanup()
  delete (window as any).go
  accounts$.set([])
  mail$.foldersByAccount.set({})
  ran.length = 0
  stopped.length = 0
  statusReply = { log: [], running: {} }
  matches = 0
  withoutBody = 0
  storedRules = []
  settleConfirm(false)
})

it('sums up what each rule does', async () => {
  stubCore([bills])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('From: billing')).toBeTruthy())
  expect(view.getByText('Tag finance · Mark as read · Move to Archive')).toBeTruthy()
  expect(view.queryByText('from:billing')).toBeNull()
})

it('shows a rule by its name, above its conditions, and lets it be renamed or unnamed', async () => {
  const saved = stubCore([{ ...bills, name: 'Invoices' }])
  const view = render(<RulesPanel />)
  expect(await view.findByText('Invoices')).toBeTruthy()
  expect(view.getByText('From: billing')).toBeTruthy()
  expect(view.getByText('Tag finance · Mark as read · Move to Archive')).toBeTruthy()

  fireEvent.click(view.getByLabelText('Edit rule'))
  const field = view.getByLabelText('Name') as HTMLInputElement
  expect(field.value).toBe('Invoices')
  fireEvent.change(field, { target: { value: ' Client bills ' } })
  fireEvent.click(view.getByRole('button', { name: 'Save' }))
  expect(await view.findByText('Client bills')).toBeTruthy()
  expect(saved[0][0].name).toBe('Client bills')

  fireEvent.click(view.getByLabelText('Edit rule'))
  fireEvent.change(view.getByLabelText('Name'), { target: { value: '' } })
  fireEvent.click(view.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(saved).toHaveLength(2))
  expect(saved[1][0].name).toBeUndefined()
  expect(await view.findByText('From: billing')).toBeTruthy()
})

it('shares a saved rule from its editor and appends a disabled copy after review', async () => {
  const saved = stubCore([bills])
  const writeText = spyOn(navigator.clipboard, 'writeText').mockResolvedValue(undefined)
  try {
    const view = render(<RulesPanel />)
    await view.findByText('From: billing')
    expect(view.queryByLabelText('Share rule')).toBeNull()
    fireEvent.click(view.getByLabelText('Edit rule'))
    fireEvent.click(await view.findByLabelText('Share rule'))
    await waitFor(() => expect(writeText).toHaveBeenCalledTimes(1))
    const [[source]] = writeText.mock.calls
    const { id: _id, disabled: _disabled, ...shared } = bills
    expect(JSON.parse(source)).toEqual({ meron_rule: 1, rule: shared })
    expect(source).toContain('\n  "rule": {\n')
    fireEvent.click(view.getByLabelText('Back'))

    fireEvent.click(view.getByRole('button', { name: 'Import rule' }))
    const field = view.getByRole('textbox', { name: 'Paste a shared rule' })
    fireEvent.change(field, { target: { value: 'invalid' } })
    fireEvent.click(view.getByRole('button', { name: /^Import$/ }))
    expect((await view.findByRole('alert')).textContent).toContain('Enter a valid Meron rule')
    fireEvent.change(field, { target: { value: source } })
    fireEvent.keyDown(field, { key: 'Enter', ctrlKey: true })
    expect(
      await view.findByText('Review the accounts, conditions, and actions. The rule will be saved disabled.'),
    ).toBeTruthy()
    expect(saved).toHaveLength(0)
    fireEvent.click(view.getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(storedRules).toHaveLength(2))
    expect(storedRules[0]).toEqual(bills)
    expect(storedRules[1]).toEqual({
      ...bills,
      id: 'new1',
      disabled: true,
      trigger: 'arrival',
      delay_seconds: 0,
      sent: false,
      forward_to: '',
    })
  } finally {
    writeText.mockRestore()
  }
})

it('requires a local scope when importing a rule scoped to an unavailable account', async () => {
  accounts$.set([{ id: 'local-mail', email: 'local@example.com', provider: 'imap' }] as Account[])
  const saved = stubCore([])
  const view = render(<RulesPanel />)
  await view.findByText('No rules yet.')
  fireEvent.click(view.getByRole('button', { name: 'Import rule' }))
  fireEvent.change(view.getByRole('textbox', { name: 'Paste a shared rule' }), {
    target: { value: JSON.stringify({ meron_rule: 1, rule: { ...bills, accounts: ['foreign'] } }) },
  })
  fireEvent.click(view.getByRole('button', { name: /^Import$/ }))
  const save = (await view.findByRole('button', { name: 'Save' })) as HTMLButtonElement
  expect(save.disabled).toBe(true)
  fireEvent.click(view.getByRole('checkbox', { name: /local@example\.com/ }))
  expect(save.disabled).toBe(false)
  fireEvent.click(save)
  await waitFor(() => expect(saved).toHaveLength(1))
  expect(saved[0][0].accounts).toEqual(['local-mail'])
  expect(saved[0][0].disabled).toBe(true)
})

it('keeps an unsaved edit when another client changes the rule list', async () => {
  const saved = stubCore([bills])
  const view = render(<RulesPanel />)
  fireEvent.click(await view.findByLabelText('Edit rule'))
  fireEvent.change(view.getByLabelText('From'), { target: { value: 'invoice' } })
  const remote = { ...bills, id: 'remote', conditions: from('mcp') }
  storedRules = [bills, remote]
  fireEvent.click(view.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect((view.getByRole('button', { name: 'Save' }) as HTMLButtonElement).disabled).toBe(false))
  expect((view.getByLabelText('From') as HTMLInputElement).value).toBe('invoice')
  expect(saved).toHaveLength(0)
  fireEvent.click(view.getByRole('button', { name: 'Save' }))
  expect(await view.findByText('From: mcp')).toBeTruthy()
  expect(view.getByText('From: invoice')).toBeTruthy()
})

it('shows when saving the draft again would replace a newer version of the same rule', async () => {
  const saved = stubCore([bills])
  const view = render(<RulesPanel />)
  fireEvent.click(await view.findByLabelText('Edit rule'))
  fireEvent.change(view.getByLabelText('From'), { target: { value: 'invoice' } })
  storedRules = [{ ...bills, accounts: ['work'] }]
  fireEvent.click(view.getByRole('button', { name: 'Save' }))
  expect((await view.findByRole('alert')).textContent).toContain(
    'Saving again replaces the newer version with your draft.',
  )
  expect((view.getByLabelText('From') as HTMLInputElement).value).toBe('invoice')
  expect(saved).toHaveLength(0)
})

it('takes a pasted name and address as the address alone', async () => {
  stubCore([bills])
  const view = render(<RulesPanel />)
  fireEvent.click(await view.findByLabelText('Edit rule'))
  const field = view.getByLabelText('From') as HTMLInputElement
  field.setSelectionRange(0, field.value.length)
  fireEvent.paste(field, { clipboardData: { getData: () => 'Lee, Ann <ann@client.example>' } })
  expect(field.value).toBe('ann@client.example')
  // Before another address, the caret stays right after what was pasted.
  field.setSelectionRange(0, 0)
  fireEvent.paste(field, { clipboardData: { getData: () => 'Roe, Bo <bo@client.example>, ' } })
  expect(field.value).toBe('bo@client.example, ann@client.example')
  expect(field.selectionStart).toBe('bo@client.example, '.length)
})

it('keeps the addresses of a From condition made to match any participant', async () => {
  stubCore([bills])
  const view = render(<RulesPanel />)
  fireEvent.click(await view.findByLabelText('Edit rule'))
  fireEvent.change(view.getByLabelText('Condition'), { target: { value: 'participant' } })
  const field = view.getByLabelText('Any participant') as HTMLInputElement
  expect(field.value).toBe('billing')
  field.setSelectionRange(0, field.value.length)
  fireEvent.paste(field, { clipboardData: { getData: () => 'Lee, Ann <ann@client.example>' } })
  expect(field.value).toBe('ann@client.example')
  expect(view.getByText('Ignore accents')).toBeTruthy()
})

it('explains commas and which recipients a condition checks', async () => {
  stubCore([bills])
  const view = render(<RulesPanel />)
  fireEvent.click(await view.findByLabelText('Edit rule'))
  const field = view.getByLabelText('Condition')
  expect(view.getByText(/separate several values with commas/)).toBeTruthy()
  expect(view.queryByText(/but not Bcc/)).toBeNull()
  fireEvent.change(field, { target: { value: 'to' } })
  expect(view.getByText(/checks both To and Cc, but not Bcc/)).toBeTruthy()
  fireEvent.change(field, { target: { value: 'participant' } })
  expect(view.queryByText(/but not Bcc/)).toBeNull()
  expect(view.getByText(/checks From, To, Cc and Bcc/)).toBeTruthy()
  // Neither the body nor a pattern splits at commas.
  fireEvent.change(view.getByLabelText('Comparison'), { target: { value: 'isRe' } })
  expect(view.queryByText(/separate several values with commas/)).toBeNull()
  fireEvent.change(view.getByLabelText('Comparison'), { target: { value: 'is' } })
  fireEvent.change(field, { target: { value: 'body' } })
  expect(view.queryByText(/separate several values with commas/)).toBeNull()
})

it('refreshes the list before offering to run an externally edited rule', async () => {
  stubCore([bills])
  const view = render(<RulesPanel />)
  await view.findByText('From: billing')
  storedRules = [{ ...bills, conditions: from('mcp') }]
  fireEvent.click(view.getByLabelText('Run on existing mail'))
  expect(await view.findByText('From: mcp')).toBeTruthy()
  expect(ui$.confirm.get()).toBeNull()
  expect(ran).toHaveLength(0)
})

it('keeps the form closed until asked for, and closes it on cancel', async () => {
  stubCore([])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('No rules yet.')).toBeTruthy())
  expect(view.queryByLabelText('From')).toBeNull()

  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  expect(view.getByLabelText('From')).toBeTruthy()
  expect(view.queryByText('No rules yet.')).toBeNull()

  fireEvent.click(view.getByRole('button', { name: 'Cancel' }))
  expect(view.queryByLabelText('From')).toBeNull()
})

it('shows only the actions a rule takes, and removing one clears it', async () => {
  const saved = stubCore([bills])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('From: billing')).toBeTruthy())
  fireEvent.click(view.getByRole('button', { name: 'Edit rule' }))
  await waitFor(() => expect(view.getByRole('button', { name: 'Move to' })).toBeTruthy())
  const rows = () => [...view.container.querySelectorAll('[data-action]')].map((row) => row.getAttribute('data-action'))
  expect(rows()).toEqual(['tags', 'mark_read', 'move'])

  fireEvent.click(view.getByRole('button', { name: 'Remove action: Mark as read' }))
  fireEvent.click(view.getByRole('button', { name: 'Remove action: Move to' }))
  expect(rows()).toEqual(['tags'])
  addAction(view, 'Copy to')
  // A row asked for but left without a folder is no action.
  expect(rows()).toEqual(['tags', 'copy'])
  expect(view.getByRole('button', { name: 'Copy to' }).textContent).toBe('Choose a folder')
  fireEvent.click(view.getByRole('button', { name: 'Save' }))

  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0]).toMatchObject({ tags: ['finance'], mark_read: false, move_to: '', copy_folder: '' })
})

it('adds a rule that only moves mail, warning before Trash', async () => {
  const saved = stubCore([])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('No rules yet.')).toBeTruthy())

  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  fireEvent.change(view.getByLabelText('From'), { target: { value: 'spam' } })
  addAction(view, 'Move to')
  fireEvent.click(view.getByText('Trash'))
  expect(view.getByText(/goes to Trash without asking/)).toBeTruthy()
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))

  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0]).toMatchObject({ conditions: from('spam'), tags: [], move_to: 'trash' })
  await waitFor(() => expect(view.getByText('From: spam')).toBeTruthy())
  expect(view.queryByLabelText('From')).toBeNull()
})

it('offers local folders for both actions and explains what happens to the server original', async () => {
  accounts$.set([
    { id: 'a', email: 'a@x.test', provider: 'imap' },
    { id: 'local', email: '', display_name: 'Local Folders', provider: 'local', auth_type: 'local' },
  ] as Account[])
  mail$.foldersByAccount.local.set([
    { id: 'Receipts', name: 'Receipts', account_id: 'local', role: 'folder', unread: 0, delimiter: '', notify: false },
  ])
  const saved = stubCore([])
  const view = render(<RulesPanel />)
  await view.findByText('No rules yet.')
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  expect(view.queryByRole('button', { name: 'Selected accounts' })).toBeNull()

  for (const action of ['Copy to', 'Move to']) {
    addAction(view, action)
    fireEvent.click(view.getByText('Local Folders (On this computer)'))
    fireEvent.click(await view.findByText('Receipts'))
    expect(view.getByRole('button', { name: action }).textContent).toBe('Receipts (On this computer)')
  }
  expect(view.getByText(/moves the server original to Trash/)).toBeTruthy()
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  await waitFor(() =>
    expect(saved[0]?.[0]).toMatchObject({
      accounts: [],
      copy_account: 'local',
      copy_folder: 'Receipts',
      move_to: 'folder',
      folder_account: 'local',
      folder: 'Receipts',
    }),
  )
})

it('edits a rule in place', async () => {
  const saved = stubCore([bills, { ...bills, id: 'r2', conditions: from('other') }])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getAllByLabelText('Edit rule').length).toBe(2))

  fireEvent.click(view.getAllByLabelText('Edit rule')[0])
  await waitFor(() => expect((view.getByLabelText('From') as HTMLInputElement).value).toBe('billing'))
  expect(view.getByText('finance')).toBeTruthy()
  fireEvent.change(view.getByLabelText('From'), { target: { value: 'bills' } })
  fireEvent.click(view.getByRole('button', { name: 'Save' }))

  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0].map((rule) => [rule.id, rule.conditions, rule.tags])).toEqual([
    ['r1', from('bills'), ['finance']],
    ['r2', from('other'), ['finance']],
  ])
})

it('takes all new mail when no condition is filled in, warning before Trash', async () => {
  const saved = stubCore([])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('No rules yet.')).toBeTruthy())

  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  addAction(view, 'Move to')
  fireEvent.click(view.getByText('Trash'))
  expect(view.getByText(/All matching mail goes to Trash/)).toBeTruthy()
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))

  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0].conditions).toEqual([])
  await waitFor(() => expect(view.getByText('All mail')).toBeTruthy())
})

it('keeps the form and says why when the core refuses', async () => {
  stubCore([], true)
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('No rules yet.')).toBeTruthy())
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  fireEvent.change(view.getByLabelText('From'), { target: { value: 'a' } })
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  await waitFor(() => expect(view.getByText(/A rule needs at least one action/)).toBeTruthy())
  expect((view.getByLabelText('From') as HTMLInputElement).value).toBe('a')
})

it('runs on selected accounts only once one is picked', async () => {
  accounts$.set([
    { id: 'a', email: 'a@x.test', provider: 'imap' },
    { id: 'b', email: 'b@x.test', provider: 'imap' },
  ] as Account[])
  const saved = stubCore([])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('No rules yet.')).toBeTruthy())

  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  fireEvent.change(view.getByLabelText('From'), { target: { value: 'spam' } })
  fireEvent.click(view.getByRole('button', { name: 'Selected accounts' }))
  const add = view.getAllByRole('button', { name: 'Add rule' }).at(-1) as HTMLButtonElement
  expect(add.disabled).toBe(true)

  fireEvent.click(view.getByLabelText(/b@x\.test/))
  addAction(view, 'Move to')
  fireEvent.click(view.getByText('Archive'))
  fireEvent.click(add)

  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0].accounts).toEqual(['b'])
})

it('shows the accounts of a scoped rule by their avatars', async () => {
  accounts$.set([
    { id: 'a', email: 'a@x.test', provider: 'imap' },
    { id: 'b', email: 'b@x.test', provider: 'imap' },
  ] as Account[])
  stubCore([{ ...bills, accounts: ['b'] }])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('From: billing')).toBeTruthy())
  expect(view.getByTitle('b@x.test')).toBeTruthy()
  expect(view.queryByTitle('a@x.test')).toBeNull()
})

it('runs on existing mail only after showing how much and asking', async () => {
  stubCore([bills])
  matches = 12
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('From: billing')).toBeTruthy())

  fireEvent.click(view.getByLabelText('Run on existing mail'))
  await waitFor(() => expect(ui$.confirm.get()?.message).toContain('12'))
  expect(ran).toEqual([])

  settleConfirm(true)
  await waitFor(() => expect(ran).toEqual(['r1']))
})

it('deletes a rule only once confirmed', async () => {
  const saved = stubCore([bills])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('From: billing')).toBeTruthy())

  fireEvent.click(view.getByLabelText('Delete rule'))
  await waitFor(() => expect(ui$.confirm.get()?.message).toContain('From: billing'))
  settleConfirm(false)
  await waitFor(() => expect(ui$.confirm.get()).toBeNull())
  expect(saved).toEqual([])

  fireEvent.click(view.getByLabelText('Delete rule'))
  await waitFor(() => expect(ui$.confirm.get()).toBeTruthy())
  settleConfirm(true)
  await waitFor(() => expect(saved).toEqual([[]]))
})

it('does not ask when nothing matches, and leaves the mail alone', async () => {
  stubCore([bills])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('From: billing')).toBeTruthy())

  fireEvent.click(view.getByLabelText('Run on existing mail'))
  await waitFor(() => expect(ui$.toast.get()).toBe('No matching mail in the Inbox.'))
  expect(ran).toEqual([])
})

const entry = { at: 1, rule_id: 'r1', account: 'a', subject: 'Invoice', count: 1, failed: false, detail: '' }

it('turns a rule off and back on without losing it', async () => {
  const saved = stubCore([bills])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('From: billing')).toBeTruthy())

  fireEvent.click(view.getByRole('switch', { name: 'Rule on' }))
  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0]).toMatchObject({ id: 'r1', conditions: from('billing'), disabled: true })
  await waitFor(() => expect((view.getByLabelText('Run on existing mail') as HTMLButtonElement).disabled).toBe(true))
})

it('reorders rules, since the first to move a message wins', async () => {
  const saved = stubCore([bills, { ...bills, id: 'r2', conditions: from('other') }])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getAllByLabelText('Drag to reorder').length).toBe(2))
  const handle = view.getAllByLabelText('Drag to reorder')[0]
  handle.focus()

  fireEvent.keyDown(handle, { key: 'ArrowUp' })
  expect(saved.length).toBe(0)

  fireEvent.keyDown(handle, { key: 'ArrowDown' })
  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0].map((rule) => rule.id)).toEqual(['r2', 'r1'])
  expect(document.activeElement).toBe(view.getAllByLabelText('Drag to reorder')[1])
})

async function dragFirstRuleDown(refuse: boolean) {
  const saved = stubCore([bills, { ...bills, id: 'r2', conditions: from('other') }], refuse)
  const rect = spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    const row = this.closest('[data-rule]')
    const top = row ? [...row.parentElement!.children].indexOf(row) * 40 : 0
    return new DOMRect(0, top, 200, 40)
  })
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getAllByLabelText('Drag to reorder').length).toBe(2))
  const handle = view.getAllByLabelText('Drag to reorder')[0]

  fireEvent.mouseDown(handle, { clientX: 10, clientY: 10, button: 0 })
  fireEvent.mouseMove(document, { clientX: 10, clientY: 30 })
  fireEvent.mouseMove(document, { clientX: 10, clientY: 55 })
  await waitFor(() => expect(handle.closest('[data-rule]')!.className).toContain('bg-raised'))
  fireEvent.mouseUp(document)
  rect.mockRestore()
  // dnd-kit retains its document click listener for 50ms after dragging.
  await new Promise((resolve) => setTimeout(resolve, 60))
  return saved
}

const shownOrder = () => [...document.querySelectorAll('[data-rule]')].map((row) => row.getAttribute('data-rule'))

it('saves the order a rule is dragged to', async () => {
  const saved = await dragFirstRuleDown(false)
  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0].map((rule) => rule.id)).toEqual(['r2', 'r1'])
  await waitFor(() => expect(shownOrder()).toEqual(['r2', 'r1']))
})

it('puts a dragged rule back when the save fails', async () => {
  await dragFirstRuleDown(true)
  await waitFor(() => expect(shownOrder()).toEqual(['r1', 'r2']))
})

it('shows what a run has left and stops it', async () => {
  stubCore([bills])
  statusReply = { log: [], running: { r1: 40 } }
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText(/Messages left: 40/)).toBeTruthy())
  expect(view.queryByLabelText('Run on existing mail')).toBeNull()

  fireEvent.click(view.getByLabelText('Stop'))
  await waitFor(() => expect(stopped).toEqual(['r1']))
  await waitFor(() => expect(view.getByLabelText('Run on existing mail')).toBeTruthy())
})

it('says when a rule last failed, and lists what rules did', async () => {
  stubCore([bills])
  statusReply = {
    log: [
      { ...entry, failed: true, detail: 'no such folder' },
      { ...entry, subject: '', count: 12 },
    ],
    running: {},
  }
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('Last run failed')).toBeTruthy())
  expect(view.getAllByTitle('no such folder').length).toBe(2)
  expect(view.getByText('Invoice')).toBeTruthy()
  expect(view.getByText(/Messages: 12/)).toBeTruthy()
})

it('lets a rule whose only account was removed move to the one that is left', async () => {
  accounts$.set([{ id: 'a', email: 'a@x.test', provider: 'imap' }] as Account[])
  const saved = stubCore([{ ...bills, disabled: true, accounts: ['gone'] }])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByLabelText('Edit rule')).toBeTruthy())

  fireEvent.click(view.getByLabelText('Edit rule'))
  await waitFor(() => expect(view.getByLabelText(/a@x\.test/)).toBeTruthy())
  fireEvent.click(view.getByLabelText(/a@x\.test/))
  fireEvent.click(view.getByRole('button', { name: 'Save' }))

  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0].accounts).toEqual(['a'])
})

it('says when a rule uses a removed account, and keeps it off', async () => {
  accounts$.set([{ id: 'a', email: 'a@x.test', provider: 'imap' }] as Account[])
  const saved = stubCore([{ ...bills, disabled: true, copy_account: 'gone', copy_folder: 'Saved' }])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText(/account this rule uses was removed/)).toBeTruthy())

  fireEvent.click(view.getByRole('switch', { name: 'Rule on' }))
  expect(saved).toEqual([])
})

it('saves and edits a five-minute wait after reading', async () => {
  const saved = stubCore([bills])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('From: billing')).toBeTruthy())
  fireEvent.click(view.getByRole('button', { name: 'Edit rule' }))
  await waitFor(() => expect(view.getByLabelText('When to run')).toBeTruthy())
  expect(view.queryByLabelText('Wait')).toBeNull()
  fireEvent.change(view.getByLabelText('When to run'), { target: { value: 'read' } })
  expect((view.getByLabelText('Wait') as HTMLInputElement).value).toBe('5')
  fireEvent.click(view.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0].trigger).toBe('read')
  expect(saved[0][0].delay_seconds).toBe(300)
  await waitFor(() => expect(view.getByText(/5 minutes after it's read/)).toBeTruthy())
  fireEvent.click(view.getByRole('button', { name: 'Edit rule' }))
  await waitFor(() => expect((view.getByLabelText('Wait') as HTMLInputElement).value).toBe('5'))
  expect((view.getByLabelText('When to run') as HTMLSelectElement).value).toBe('read')
})

it('shows an age rule in days and blocks saving an empty age', async () => {
  const saved = stubCore([{ ...bills, trigger: 'age', delay_seconds: 30 * 86400 }])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText(/Older than 30 days/)).toBeTruthy())
  fireEvent.click(view.getByRole('button', { name: 'Edit rule' }))
  await waitFor(() => expect((view.getByLabelText('Age') as HTMLInputElement).value).toBe('30'))
  expect((view.getByLabelText('Unit') as HTMLSelectElement).value).toBe('days')
  fireEvent.change(view.getByLabelText('Age'), { target: { value: '' } })
  expect((view.getByRole('button', { name: 'Save' }) as HTMLButtonElement).disabled).toBe(true)
  fireEvent.change(view.getByLabelText('Age'), { target: { value: '2' } })
  fireEvent.change(view.getByLabelText('Unit'), { target: { value: 'hours' } })
  fireEvent.click(view.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0].delay_seconds).toBe(7200)
})

it('turns a rule into one for sent mail, dropping what sent mail cannot have done to it', async () => {
  const saved = stubCore([{ ...bills, trigger: 'read', delay_seconds: 300, forward_to: 'dan@example.org' }])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('From: billing')).toBeTruthy())
  fireEvent.click(view.getByRole('button', { name: 'Edit rule' }))
  await waitFor(() => expect(view.getByLabelText('When to run')).toBeTruthy())
  expect(view.getByRole('button', { name: 'Move to' })).toBeTruthy()

  fireEvent.click(view.getByRole('button', { name: 'Mail I send' }))
  expect(view.getByText(/can only be moved to another account/)).toBeTruthy()
  expect(view.queryByLabelText('When to run')).toBeNull()
  // A move to Archive is within the account.
  expect(view.queryByRole('button', { name: 'Move to' })).toBeNull()
  expect(view.queryByText('Mark as read')).toBeNull()
  expect(view.queryByText('Forward to')).toBeNull()
  // Nor can it be asked for again.
  fireEvent.click(view.getByRole('button', { name: 'Add action' }))
  expect(view.getByRole('button', { name: 'Copy to' })).toBeTruthy()
  expect(view.getByRole('button', { name: 'Move to' })).toBeTruthy()
  for (const name of ['Mark as read', 'Forward to']) expect(view.queryByRole('button', { name })).toBeNull()
  fireEvent.click(view.getByRole('button', { name: 'Add action' }))
  fireEvent.click(view.getByRole('button', { name: 'Save' }))

  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0]).toMatchObject({
    sent: true,
    trigger: 'arrival',
    delay_seconds: 0,
    mark_read: false,
    move_to: '',
    forward_to: '',
    tags: ['finance'],
  })
  await waitFor(() => expect(view.getByText('Sent mail · Tag finance')).toBeTruthy())
})

it('moves sent mail only to another account, from the accounts chosen', async () => {
  accounts$.set([
    { id: 'a', email: 'a@x.test', provider: 'imap' },
    { id: 'b', email: 'b@x.test', provider: 'imap' },
  ] as Account[])
  mail$.foldersByAccount.b.set([
    { id: 'Sent', name: 'Sent', account_id: 'b', role: 'sent', unread: 0, delimiter: '', notify: false },
  ])
  const saved = stubCore([{ ...bills, mark_read: false, move_to: '', sent: true }])
  try {
    const view = render(<RulesPanel />)
    await view.findByText('From: billing')
    fireEvent.click(view.getByRole('button', { name: 'Edit rule' }))
    addAction(view, 'Move to')
    expect(view.queryByText('Archive')).toBeNull()
    expect(view.queryByText('Trash')).toBeNull()
    fireEvent.click(view.getByText('b@x.test'))
    fireEvent.click(await view.findByText('Sent'))
    expect(view.getByRole('alert').textContent).toMatch(/leaving out the one it moves to/)
    expect((view.getByRole('button', { name: 'Save' }) as HTMLButtonElement).disabled).toBe(true)

    fireEvent.click(view.getByRole('button', { name: 'Selected accounts' }))
    fireEvent.click(view.getByLabelText(/b@x\.test/))
    expect((view.getByRole('button', { name: 'Save' }) as HTMLButtonElement).disabled).toBe(true)
    fireEvent.click(view.getByLabelText(/b@x\.test/))
    fireEvent.click(view.getByLabelText(/a@x\.test/))
    expect(view.queryByRole('alert')).toBeNull()
    expect(view.getByText(/checks the copy is there before moving the original to Trash/)).toBeTruthy()
    fireEvent.click(view.getByRole('button', { name: 'Save' }))
    await waitFor(() =>
      expect(saved[0]?.[0]).toMatchObject({
        sent: true,
        accounts: ['a'],
        move_to: 'folder',
        folder_account: 'b',
        folder: 'Sent',
      }),
    )
  } finally {
    mail$.foldersByAccount.b.delete()
  }
})

it('asks about Sent, not the Inbox, before running a rule for sent mail on existing mail', async () => {
  stubCore([{ ...bills, mark_read: false, move_to: '', sent: true }])
  matches = 3
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('From: billing')).toBeTruthy())
  fireEvent.click(view.getByRole('button', { name: 'Run on existing mail' }))
  await waitFor(() => expect(ui$.confirm.get()?.message).toMatch(/already in Sent\? Matching messages: 3/))
})

it('adds a rule that forwards mail, saying how forwarding works', async () => {
  const saved = stubCore([])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('No rules yet.')).toBeTruthy())

  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  fireEvent.change(view.getByLabelText('From'), { target: { value: 'billing' } })
  expect(view.queryByText(/with the original attached/)).toBeNull()
  addAction(view, 'Forward to')
  const forward = view.getByText('Forward to').parentElement!.querySelector('input')!
  fireEvent.change(forward, { target: { value: 'dan@example.org' } })
  expect(view.getByText(/with the original attached/)).toBeTruthy()
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))

  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0]).toMatchObject({ conditions: from('billing'), forward_to: 'dan@example.org' })
  await waitFor(() => expect(view.getByText('Forward to dan@example.org')).toBeTruthy())
})

it('asks about forwarding before running a forwarding rule on existing mail', async () => {
  stubCore([{ ...bills, forward_to: 'dan@example.org' }])
  matches = 4
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('From: billing')).toBeTruthy())
  fireEvent.click(view.getByRole('button', { name: 'Run on existing mail' }))
  await waitFor(() =>
    expect(ui$.confirm.get()?.message).toMatch(
      /Forward matching mail in the Inbox to dan@example\.org\? Matching messages: 4/,
    ),
  )
  expect(ui$.confirm.get()?.tone).toBe('danger')
})

it('builds a rule from rows that may be negated, any of which is enough', async () => {
  const saved = stubCore([])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('No rules yet.')).toBeTruthy())

  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  expect(view.queryByText('Any condition')).toBeNull()
  fireEvent.change(view.getByLabelText('From'), { target: { value: 'shop.test' } })
  fireEvent.click(view.getByRole('button', { name: 'Add condition' }))
  const fields = view.getAllByLabelText('Condition')
  fireEvent.change(fields[1], { target: { value: 'subject' } })
  fireEvent.change(view.getAllByLabelText('Comparison')[1], { target: { value: 'not' } })
  fireEvent.change(view.getByLabelText('Subject'), { target: { value: 'receipt' } })
  fireEvent.click(view.getByRole('button', { name: 'Add condition' }))
  fireEvent.change(view.getAllByLabelText('Condition')[2], { target: { value: 'starred' } })
  fireEvent.click(view.getByRole('button', { name: 'Add condition' }))
  fireEvent.click(view.getByText('Any condition'))
  addAction(view, 'Star')
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))

  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0]).toMatchObject({
    match_any: true,
    conditions: [
      { field: 'from', value: 'shop.test', negate: false },
      { field: 'subject', value: 'receipt', negate: true },
      { field: 'starred', value: '', negate: false },
    ],
  })
  await waitFor(() => expect(view.getByText('Any of: From: shop.test · not Subject: receipt · Starred')).toBeTruthy())
})

it('picks a tag for a condition from the tags there are', async () => {
  const saved = stubCore([])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('No rules yet.')).toBeTruthy())

  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  fireEvent.change(view.getByLabelText('Condition'), { target: { value: 'subject' } })
  fireEvent.change(view.getByLabelText('Subject'), { target: { value: 'no such tag' } })
  fireEvent.change(view.getByLabelText('Condition'), { target: { value: 'tag' } })
  // Text doesn't carry over into a tag, which has to be picked.
  expect((view.getByLabelText('Tag') as HTMLSelectElement).value).toBe('')
  expect(view.queryByRole('option', { name: 'no such tag' })).toBeNull()
  fireEvent.change(view.getByLabelText('Comparison'), { target: { value: 'not' } })
  await waitFor(() => expect(view.getByRole('option', { name: 'receipts' })).toBeTruthy())
  fireEvent.change(view.getByLabelText('Tag'), { target: { value: 'receipts' } })
  addAction(view, 'Star')
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))

  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0].conditions).toEqual([{ field: 'tag', value: 'receipts', negate: true }])
  await waitFor(() => expect(view.getByText('not Tag: receipts')).toBeTruthy())
})

it('checks the body, which a rule for sent mail cannot', async () => {
  const saved = stubCore([])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('No rules yet.')).toBeTruthy())

  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  fireEvent.change(view.getByLabelText('Condition'), { target: { value: 'subject_or_body' } })
  fireEvent.change(view.getByLabelText('Subject or body'), { target: { value: 'invoice' } })
  fireEvent.click(view.getByRole('button', { name: 'Add condition' }))
  expect(view.queryAllByRole('option', { name: 'Search' })).toEqual([])

  // Sent mail is acted on before its body is here: such rows go.
  fireEvent.click(view.getByText('Mail I send'))
  expect(view.getAllByLabelText('Condition').length).toBe(1)
  expect(view.queryAllByRole('option', { name: 'Body' })).toEqual([])
  fireEvent.click(view.getByText('Mail I receive'))

  fireEvent.click(view.getByText('Add condition'))
  fireEvent.change(view.getAllByLabelText('Condition')[1], { target: { value: 'subject_or_body' } })
  fireEvent.change(view.getByLabelText('Subject or body'), { target: { value: 'invoice' } })
  addAction(view, 'Star')
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0].conditions).toEqual([{ field: 'subject_or_body', value: 'invoice', negate: false }])
})

it('keeps the search an older rule could only say as one, and says what a run skips', async () => {
  stubCore([{ ...bills, conditions: [{ field: 'words', value: 'from:a OR to:b', negate: false }] }])
  matches = 2
  withoutBody = 5
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('Search: from:a OR to:b')).toBeTruthy())
  fireEvent.click(view.getByRole('button', { name: 'Run on existing mail' }))
  await waitFor(() => expect(ui$.confirm.get()?.message).toMatch(/not downloaded yet is skipped\. Messages: 5/))
  settleConfirm(false)

  fireEvent.click(view.getByLabelText('Edit rule'))
  expect((view.getByLabelText('Condition') as HTMLSelectElement).value).toBe('words')
  expect(view.getByRole('option', { name: 'Search' })).toBeTruthy()
})

it('matches text as a pattern or without accents, and the body without quotes', async () => {
  const saved = stubCore([])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('No rules yet.')).toBeTruthy())

  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  fireEvent.change(view.getByLabelText('Condition'), { target: { value: 'subject' } })
  fireEvent.change(view.getByLabelText('Comparison'), { target: { value: 'isRe' } })
  expect(view.getByText(/A pattern is a regular expression/)).toBeTruthy()
  fireEvent.change(view.getByLabelText('Subject'), { target: { value: '^faktura \\d+' } })
  fireEvent.click(view.getByLabelText('Ignore accents'))
  // Only body rows can skip quotes; a pattern carries over to another text field.
  expect(view.queryByLabelText('Skip quoted text')).toBeNull()
  fireEvent.click(view.getByRole('button', { name: 'Add condition' }))
  fireEvent.change(view.getAllByLabelText('Condition')[1], { target: { value: 'body' } })
  fireEvent.change(view.getByLabelText('Body'), { target: { value: 'invoice' } })
  fireEvent.click(view.getByLabelText('Skip quoted text'))
  fireEvent.click(view.getByRole('button', { name: 'Add condition' }))
  fireEvent.change(view.getAllByLabelText('Condition')[2], { target: { value: 'attachment_name' } })
  fireEvent.change(view.getAllByLabelText('Comparison')[2], { target: { value: 'not' } })
  fireEvent.change(view.getByLabelText('Attachment name'), { target: { value: '.exe' } })
  fireEvent.click(view.getByRole('button', { name: 'Add condition' }))
  fireEvent.change(view.getAllByLabelText('Condition')[3], { target: { value: 'folder' } })
  // A folder is or isn't, and can't be a pattern.
  expect(
    Array.from((view.getAllByLabelText('Comparison')[3] as HTMLSelectElement).options).map((option) => option.value),
  ).toEqual(['is', 'not'])
  fireEvent.change(view.getByLabelText('Folder'), { target: { value: 'Lists' } })
  addAction(view, 'Star')
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))

  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0].conditions).toEqual([
    { field: 'subject', value: '^faktura \\d+', negate: false, regex: true, ignore_accents: true },
    { field: 'body', value: 'invoice', negate: false, skip_quoted: true },
    { field: 'attachment_name', value: '.exe', negate: true },
    { field: 'folder', value: 'Lists', negate: false },
  ])
  await waitFor(() =>
    expect(
      view.getByText(
        'Subject: /^faktura \\d+/ (Ignore accents) · Body: invoice (Skip quoted text) · not Attachment name: .exe · Folder: Lists',
      ),
    ).toBeTruthy(),
  )
})

it('says what is wrong with a pattern the core refuses', async () => {
  stubCore([])
  const invoke = (window as any).go.main.App.Invoke
  ;(window as any).go.main.App.Invoke = async (command: string, payload: any) => {
    if (command === 'mail.setRules') {
      throw new Error("a rule's pattern is invalid: regex parse error:\n    (\n    ^\nerror: unclosed group")
    }
    return invoke(command, payload)
  }
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('No rules yet.')).toBeTruthy())
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  fireEvent.change(view.getByLabelText('Comparison'), { target: { value: 'isRe' } })
  fireEvent.change(view.getByLabelText('From'), { target: { value: '(' } })
  addAction(view, 'Star')
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  await waitFor(() => expect(view.getByText("This pattern isn't a valid regular expression.")).toBeTruthy())
  expect(view.getByText(/error: unclosed group/)).toBeTruthy()
  expect(view.queryByText(/A rule needs at least one action/)).toBeNull()
})

it('keeps a blank pattern for the core to refuse rather than taking all mail', async () => {
  const saved = stubCore([])
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText('No rules yet.')).toBeTruthy())
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  fireEvent.change(view.getByLabelText('Comparison'), { target: { value: 'isRe' } })
  addAction(view, 'Star')
  fireEvent.click(view.getByRole('button', { name: 'Add rule' }))
  await waitFor(() => expect(saved.length).toBe(1))
  expect(saved[0][0].conditions).toEqual([{ field: 'from', value: '', negate: false, regex: true }])
})

it('says which folders past the Inbox a run on existing mail reaches', async () => {
  stubCore([
    {
      ...bills,
      conditions: [
        { field: 'folder', value: 'Lists', negate: false },
        { field: 'folder', value: 'INBOX', negate: false },
      ],
    },
  ])
  matches = 3
  const view = render(<RulesPanel />)
  await waitFor(() => expect(view.getByText(/Folder: Lists/)).toBeTruthy())
  fireEvent.click(view.getByLabelText('Run on existing mail'))
  await waitFor(() => expect(ui$.confirm.get()?.message).toContain('Also includes mail in: Lists.'))
  settleConfirm(false)
})
