import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { DndContext, closestCenter } from '@dnd-kit/core'
import { restrictToVerticalAxis } from '@dnd-kit/modifiers'
import { SortableContext, arrayMove, useSortable, verticalListSortingStrategy } from '@dnd-kit/sortable'
import { CSS } from '@dnd-kit/utilities'
import { useValue } from '@legendapp/state/react'
import { ArrowLeft, Forward, GripVertical, Pencil, Play, Plus, Square, Trash2, Upload } from 'lucide-react'
import { formatDateTime } from '../../lib/dateLocale'
import { useTranslation } from '../../lib/i18n'
import { copyText } from '../../lib/native'
import { accounts$, isLocalAccountId, isSendableAccount } from '../../states/accounts'
import {
  loadRules,
  loadRuleStatus,
  parseRuleSource,
  readsBody,
  ruleMatches,
  runRule,
  ruleSource,
  saveRules,
  stopRule,
  type Rule,
  type RuleMove,
  type RuleTrigger,
  type RuleStatus,
  ruleRunFolders,
} from '../../states/mailRules'
import { confirmAction, showToast } from '../../states/ui'
import { forwardingDeviceName, sync$ } from '../../states/sync'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { AccountAvatar } from '../avatar/AccountAvatar'
import { Checkbox } from '../field/Checkbox'
import { SelectInput, TextInput } from '../field/Field'
import { useTaskDragSensors } from '../tasks/taskDrag'
import { accountLabel } from '../threads/ThreadMoveCopyItems'
import { SegmentedRow, SettingRow, SettingsGroup, Switch } from './AccountSettingsRows'
import { RuleActions, ruleActions, sentActions, sentMoveKept, type RuleAction } from './RuleActions'
import { useRuleActionSummary } from './RuleFolderPicker'
import {
  conditionSet,
  draftCondition,
  RuleConditions,
  useConditionSummary,
  type DraftCondition,
} from './RuleConditions'
import { Form } from '../field/Form'

type Timing = 'now' | RuleTrigger
type Unit = 'minutes' | 'hours' | 'days'

const TIMINGS: Timing[] = ['now', 'arrival', 'read', 'age']
const UNITS: Unit[] = ['minutes', 'hours', 'days']
const UNIT_SECONDS: Record<Unit, number> = { minutes: 60, hours: 3600, days: 86400 }
const MAX_DELAY_SECONDS = 315360000

// The largest unit that holds the delay whole, so 30 days isn't shown as 43200 minutes.
function splitDelay(seconds: number): { amount: number; unit: Unit } {
  const unit =
    (['days', 'hours'] as const).find((unit) => seconds > 0 && seconds % UNIT_SECONDS[unit] === 0) ?? 'minutes'
  return { amount: seconds / UNIT_SECONDS[unit], unit }
}

type Draft = {
  name: string
  conditions: DraftCondition[]
  match_any: boolean
  // "Right away" is arrival with no delay, kept apart so that choosing "After
  // it arrives" doesn't fall back to it while the amount is still empty.
  timing: Timing
  amount: string
  unit: Unit
  tags: string
  mark_read: boolean
  star: boolean
  move_to: RuleMove
  folder: string
  folder_account: string
  accounts: string[]
  copy_folder: string
  copy_account: string
  forward_to: string
  disabled: boolean
  sent: boolean
  /** The action rows showing, some perhaps without a value yet. */
  actions: RuleAction[]
}

/** The draft's delay in seconds, or null while the amount isn't a usable one. */
function draftDelay({ timing, amount, unit }: Draft) {
  if (timing === 'now') return 0
  const value = Number(amount)
  if (!amount.trim() || !Number.isFinite(value) || value < 0) return null
  const seconds = Math.round(value * UNIT_SECONDS[unit])
  return seconds <= MAX_DELAY_SECONDS ? seconds : null
}

const RUN_POLL_MS = 1500
const ACTIVITY_SHOWN = 20

const emptyDraft = (): Draft => ({
  name: '',
  conditions: [draftCondition()],
  match_any: false,
  timing: 'now',
  amount: '',
  unit: 'minutes',
  tags: '',
  mark_read: false,
  star: false,
  move_to: '',
  folder: '',
  folder_account: '',
  accounts: [],
  copy_folder: '',
  copy_account: '',
  forward_to: '',
  disabled: false,
  sent: false,
  actions: [],
})

type RuleRowProps = {
  id: string
  at: number
  locked: boolean
  onMove: (to: number) => void
  children: ReactNode
}

// Dragged by its handle, since the rest of the row is controls. The arrow keys
// move it instead of dnd-kit's keyboard sensor, which would lose Escape to the
// dialog around it.
function RuleRow({ id, at, locked, onMove, children }: RuleRowProps) {
  const { t } = useTranslation()
  const { listeners, setNodeRef, setActivatorNodeRef, transform, transition, isDragging } = useSortable({
    id,
    disabled: locked,
  })
  const handle = useRef<HTMLButtonElement | null>(null)
  const keepFocus = useRef(false)

  // Moving a row in the DOM can drop the focus it holds.
  useLayoutEffect(() => {
    if (keepFocus.current) handle.current?.focus()
    keepFocus.current = false
  }, [at])

  return (
    <div
      ref={setNodeRef}
      data-rule={id}
      style={{ transform: CSS.Translate.toString(transform), transition: isDragging ? 'none' : transition }}
      className={`flex items-center gap-2 px-3.5 py-2 text-xs ${isDragging ? 'relative z-10 bg-raised' : ''}`}
    >
      <button
        ref={(node) => {
          handle.current = node
          setActivatorNodeRef(node)
        }}
        type="button"
        title={t('common.dragToReorder')}
        aria-label={t('common.dragToReorder')}
        aria-keyshortcuts="ArrowUp ArrowDown"
        aria-disabled={locked}
        className="-ml-1.5 flex h-6 w-4 shrink-0 cursor-grab touch-none items-center justify-center rounded text-secondary hover:text-primary active:cursor-grabbing"
        {...listeners}
        onKeyDown={(event) => {
          if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return
          event.preventDefault()
          keepFocus.current = true
          onMove(at + (event.key === 'ArrowUp' ? -1 : 1))
        }}
      >
        <GripVertical size={13} />
      </button>
      {children}
    </div>
  )
}

// What to do with new mail that matches some conditions, each a row of its own.
export function RulesPanel() {
  const { t } = useTranslation()
  const allAccounts = useValue(accounts$)
  const mailAccounts = allAccounts.filter(isSendableAccount)
  // Each save replaces the whole list, so nothing may start from a stale one:
  // not before the list has loaded, and not while another save is on its way.
  const [rules, setRules] = useState<Rule[] | null>(null)
  const [saving, setSaving] = useState(false)
  const [draft, setDraft] = useState<Draft>(emptyDraft)
  const [editing, setEditing] = useState<string | null>(null)
  const [adding, setAdding] = useState(false)
  const [imported, setImported] = useState(false)
  const [importText, setImportText] = useState<string | null>(null)
  const [importing, setImporting] = useState(false)
  const [importInvalid, setImportInvalid] = useState(false)
  // Apart from `draft.accounts`: picking "selected" starts with none ticked,
  // which as a list would mean all of them.
  const [scoped, setScoped] = useState(false)
  const [invalid, setInvalid] = useState(false)
  const [patternError, setPatternError] = useState('')
  const [editConflict, setEditConflict] = useState(false)
  const [starting, setStarting] = useState<string | null>(null)
  const [status, setStatus] = useState<RuleStatus>({ log: [], running: {} })
  const rulesRevision = useValue(sync$.rulesRevision)
  const syncEnabled = useValue(sync$.status.enabled)
  const syncDevices = useValue(sync$.devices)
  const syncForwardingDevice = useValue(sync$.forwardingDevice)
  const forwardingDevice = syncEnabled ? forwardingDeviceName(syncDevices, syncForwardingDevice) : ''
  const conditionSummary = useConditionSummary()
  const sensors = useTaskDragSensors()

  useEffect(() => {
    void loadRules().then(setRules, () => setRules(null))
  }, [rulesRevision])

  const refreshStatus = () => void loadRuleStatus().then(setStatus, () => {})

  useEffect(refreshStatus, [])

  // Only while a run has work left: the log otherwise changes on its own terms,
  // and this page isn't where anyone waits for new mail.
  const runActive = Object.keys(status.running).length > 0
  useEffect(() => {
    if (!runActive) return
    const timer = setInterval(refreshStatus, RUN_POLL_MS)
    return () => clearInterval(timer)
  }, [runActive])

  const change = (patch: Partial<Draft>) => {
    setDraft({ ...draft, ...patch })
    setInvalid(false)
  }

  // Always asks: it can touch far more mail than a rule normally does, and a
  // save may have changed what the rule does since it last ran.
  const run = async (rule: Rule) => {
    setStarting(rule.id)
    try {
      const { count, withoutBody } = await ruleMatches(rule)
      // A rule reading the body can't tell about mail whose body isn't here.
      const skipped = withoutBody > 0 ? t('rules.runWithoutBody', { count: withoutBody }) : ''
      if (count === 0) {
        showToast([t(rule.sent ? 'rules.runSentNothing' : 'rules.runNothing'), skipped].filter(Boolean).join(' '))
        return
      }
      const removes = rule.move_to === 'trash' || (rule.move_to === 'folder' && rule.folder_account !== '')
      // Sending mail out can't be undone, so it is what the question is about.
      const forwards = !rule.sent && !!rule.forward_to
      const question = rule.sent
        ? t('rules.runSentConfirm', { count })
        : forwards
          ? t('rules.runForwardConfirm', { count, addresses: rule.forward_to })
          : t(rule.move_to === 'trash' ? 'rules.runTrashConfirm' : 'rules.runConfirm', { count })
      // A folder condition reaches past the Inbox the question names.
      const folders = rule.sent ? [] : ruleRunFolders(rule)
      const elsewhere = folders.length > 0 ? t('rules.runFolders', { folders: folders.join(', ') }) : ''
      const confirmed = await confirmAction({
        title: t('rules.run'),
        message: [question, elsewhere, skipped].filter(Boolean).join('\n'),
        confirmLabel: t('rules.runAction'),
        cancelLabel: t('buttons.cancel'),
        tone: removes || forwards ? 'danger' : 'default',
      })
      if (!confirmed) return
      showToast(t('rules.runStarted', { count: await runRule(rule) }))
    } catch {
      const latest = await loadRules().catch(() => null)
      const changed = latest && JSON.stringify(latest.find((item) => item.id === rule.id)) !== JSON.stringify(rule)
      if (latest && changed) setRules((current) => (current === rules ? latest : current))
      showToast(t(changed ? 'rules.changedElsewhere' : 'rules.runFailed'), 'error')
    } finally {
      setStarting(null)
      refreshStatus()
    }
  }

  const stop = async (rule: Rule) => {
    await stopRule(rule.id).catch(() => showToast(t('rules.runFailed'), 'error'))
    refreshStatus()
  }

  const known = (id: string) => allAccounts.some((account) => account.id === id)

  // A rule keeps a removed account until edited, so that it says what is wrong
  // instead of quietly becoming a different rule.
  const lostAccount = (rule: Rule) =>
    [...rule.accounts, rule.copy_account, rule.folder_account].some((id) => id && !known(id))

  const lastFailure = (rule: Rule) => {
    const last = status.log.find((entry) => entry.rule_id === rule.id)
    return last?.failed ? last : undefined
  }

  const setDisabled = (rule: Rule, disabled: boolean) =>
    rules && save(() => rules.map((item) => (item.id === rule.id ? { ...item, disabled } : item)))

  // Order matters: the first rule to move a message decides where it goes. The
  // new order shows at once, or a dropped row would jump back until the save.
  const move = async (from: number, to: number) => {
    if (!rules || saving || to < 0 || to >= rules.length || from === to) return
    const next = arrayMove(rules, from, to)
    setRules(next)
    await save(() => next)
  }

  const chosenAccounts = draft.accounts.filter((id) =>
    imported ? mailAccounts.some((account) => account.id === id) : known(id),
  )

  // Sent mail moved to another mail account comes only from the accounts
  // chosen, and never from that one: see `sent_move_allowed` in the core.
  const sentMoveProblem =
    draft.sent &&
    draft.move_to === 'folder' &&
    !isLocalAccountId(draft.folder_account) &&
    (!scoped || chosenAccounts.length === 0 || chosenAccounts.includes(draft.folder_account))
      ? t('rules.sentMoveScope')
      : undefined

  // Sent mail only leaves its account, and is acted on at once: what such a
  // rule can't do is dropped from the draft, not just hidden, or the core
  // refuses the save.
  const pickSent = (sent: boolean) =>
    change(
      sent
        ? {
            sent,
            timing: 'now',
            amount: '',
            mark_read: false,
            ...(sentMoveKept(draft) ? {} : { move_to: '' as const, folder: '', folder_account: '' }),
            forward_to: '',
            actions: sentActions(draft.actions, draft),
            // Sent mail is always in Sent, and acted on before its body is here.
            conditions: draft.conditions.filter(
              (condition) => !readsBody(condition.field) && condition.field !== 'folder',
            ),
          }
        : { sent },
    )

  const reset = () => {
    setDraft(emptyDraft())
    setEditing(null)
    setAdding(false)
    setImported(false)
    setScoped(false)
    setInvalid(false)
    setPatternError('')
    setEditConflict(false)
  }

  const save = async (next: () => Rule[] | Promise<Rule[]>) => {
    if (!rules || saving) return false
    setSaving(true)
    try {
      const saved = await saveRules(await next(), rules)
      setRules(saved.rules)
      if (saved.conflict) {
        if (editing) {
          const latest = saved.rules.find((rule) => rule.id === editing)
          if (!latest) {
            setDraft((current) => ({ ...current, disabled: true }))
            setEditing(null)
            setAdding(true)
            setEditConflict(false)
          } else if (JSON.stringify(latest) !== JSON.stringify(rules.find((rule) => rule.id === editing))) {
            setEditConflict(true)
          }
        }
        setInvalid(false)
        showToast(t('rules.changedElsewhere'), 'error')
        return false
      }
      return true
    } catch (err) {
      setRules(rules)
      setInvalid(true)
      // The core says what is wrong with a pattern; nothing else here can.
      const pattern = /a rule's pattern is invalid: ([\s\S]*)/.exec(String(err))
      setPatternError(pattern ? pattern[1].trim() : '')
      return false
    } finally {
      setSaving(false)
    }
  }

  const submit = async () => {
    if (!rules) return
    const tags = draft.tags.split(/[\s,]+/).filter(Boolean)
    const { conditions, timing, amount: _, unit: __, actions: ___, ...values } = draft
    const delay = draftDelay(draft)
    if (delay === null) return
    const saved = await save(() => {
      const rule: Rule = {
        ...values,
        trigger: timing === 'now' ? 'arrival' : timing,
        delay_seconds: delay,
        id: editing ?? '',
        name: draft.name.trim() || undefined,
        // A row left blank is no condition at all.
        conditions: conditions.filter(conditionSet).map(({ key: _, ...condition }) => condition),
        tags,
        accounts: chosenAccounts,
        // Editing doesn't turn a rule on or off.
        disabled: rules.find((item) => item.id === editing)?.disabled ?? draft.disabled,
      }
      return editing ? rules.map((item) => (item.id === editing ? rule : item)) : [...rules, rule]
    })
    if (saved) reset()
  }

  const edit = (rule: Rule) => {
    const {
      id: _,
      name = '',
      conditions,
      trigger = 'arrival',
      delay_seconds: delay = 0,
      sent = false,
      forward_to = '',
      ...actions
    } = rule
    const timing = trigger === 'arrival' && delay === 0 ? 'now' : trigger
    const { amount, unit } = splitDelay(delay)
    const values = { ...actions, sent, forward_to, tags: rule.tags.join(' ') }
    setDraft({
      ...values,
      name,
      timing,
      amount: timing === 'now' ? '' : String(amount),
      unit,
      conditions: conditions.map(draftCondition),
      actions: ruleActions(values),
    })
    setEditing(rule.id || null)
    setAdding(!rule.id)
    setImported(!rule.id)
    setImportText(null)
    setScoped(rule.accounts.length > 0)
    setInvalid(false)
  }

  const importRule = async () => {
    if (!importText?.trim() || importing) return
    setImporting(true)
    try {
      edit(await parseRuleSource(importText))
    } catch {
      setImportInvalid(true)
    } finally {
      setImporting(false)
    }
  }

  const remove = async (rule: Rule) => {
    if (!rules) return
    const confirmed = await confirmAction({
      title: t('rules.delete'),
      message: `${rule.name || condition(rule)}\n${t('rules.deleteConfirm')}`,
      confirmLabel: t('buttons.delete'),
      cancelLabel: t('buttons.cancel'),
      tone: 'danger',
    })
    if (!confirmed) return
    if ((await save(() => rules.filter((item) => item.id !== rule.id))) && editing === rule.id) reset()
  }

  const condition = (rule: Rule) => conditionSummary(rule.conditions, rule.match_any)

  const { moveLabel, copyLabel, actions: actionSummary } = useRuleActionSummary()

  const timingSummary = ({ trigger = 'arrival', delay_seconds: delay = 0 }: Rule) => {
    if (trigger === 'arrival' && delay === 0) return ''
    const { amount, unit } = splitDelay(delay)
    return t(`rules.summary.${trigger}`, { duration: t(`rules.duration.${unit}`, { count: amount }) })
  }

  // A delayed choice starts from a typical amount rather than an empty, unsavable one.
  const pickTiming = (timing: Timing) => {
    if (timing === 'now') change({ timing, amount: '' })
    else if (draft.amount) change({ timing })
    else change({ timing, ...(timing === 'age' ? { amount: '30', unit: 'days' } : { amount: '5', unit: 'minutes' }) })
  }

  const summary = (rule: Rule) =>
    [rule.sent && t('rules.sentMail'), timingSummary(rule), ...actionSummary(rule)].filter(Boolean).join(' · ')

  const share = (rule: Rule) =>
    ruleSource(rule)
      .then(copyText)
      .then(() => showToast(t('rules.shareCopied')))
      .catch(() => showToast(t('rules.shareFailed'), 'error'))

  const formOpen = adding || editing !== null
  // What Share copies is the rule as saved, not the draft being edited.
  const shared = editing ? rules?.find((rule) => rule.id === editing) : undefined
  const delay = draftDelay(draft)

  // Adding or editing takes over the panel, as an MCP client does: the list
  // stays an overview, and the form isn't read as part of it.
  if (formOpen) {
    return (
      <div className="flex flex-col gap-4">
        <div className="flex items-center gap-2">
          <button
            type="button"
            aria-label={t('buttons.back')}
            title={t('buttons.back')}
            onClick={reset}
            className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-secondary transition-colors hover:bg-active hover:text-primary cursor-pointer"
          >
            <ArrowLeft size={16} />
          </button>
          <h2 className="min-w-0 flex-1 truncate text-base font-bold leading-tight tracking-tight">
            {t(editing ? 'rules.edit' : imported ? 'rules.import' : 'rules.add')}
          </h2>
          {shared && (
            <IconButton
              icon={Forward}
              iconSize={14}
              label={t('rules.share')}
              size="sm"
              onClick={() => void share(shared)}
            />
          )}
        </div>
        {imported && <p className="text-xs text-secondary">{t('rules.importReview')}</p>}
        <label className="flex flex-col gap-2">
          <span className="px-1 text-[0.75rem] font-semibold text-secondary">{t('rules.name')}</span>
          <TextInput
            value={draft.name}
            placeholder={t('rules.namePlaceholder')}
            onChange={(event) => change({ name: event.target.value })}
            className="w-full"
          />
        </label>
        {/* The address suggestions open below their field, past the card when it is the last. */}
        <SettingsGroup title={t('rules.when')} overflowVisible>
          <SegmentedRow
            title={t('rules.direction')}
            value={draft.sent ? 'sent' : 'received'}
            options={[
              { value: 'received', label: t('rules.direction.received') },
              { value: 'sent', label: t('rules.direction.sent') },
            ]}
            onChange={(value) => pickSent(value === 'sent')}
          />
          {draft.sent && <p className="px-3.5 py-2.5 text-[0.6875rem] text-secondary">{t('rules.sentHint')}</p>}
          {(mailAccounts.length > 1 || scoped) && (
            <>
              <SegmentedRow
                title={t('rules.scope')}
                value={scoped ? 'selected' : 'all'}
                options={[
                  { value: 'all', label: t('kanban.allAccounts') },
                  { value: 'selected', label: t('rules.selectedAccounts') },
                ]}
                onChange={(value) => {
                  setScoped(value === 'selected')
                  if (value === 'all') change({ accounts: [] })
                }}
              />
              {scoped && (
                <div className="flex flex-col gap-2 px-3.5 py-2.5">
                  {mailAccounts.map((account) => (
                    <label
                      key={account.id}
                      className="flex cursor-pointer items-center gap-2 text-xs text-primary select-none"
                    >
                      <Checkbox
                        checked={draft.accounts.includes(account.id)}
                        onChange={(event) =>
                          change({
                            accounts: event.target.checked
                              ? [...draft.accounts, account.id]
                              : draft.accounts.filter((id) => id !== account.id),
                          })
                        }
                      />
                      <AccountAvatar
                        accountId={account.id}
                        name={accountLabel(account)}
                        src={account.avatar_url}
                        size={18}
                        className="shrink-0"
                      />
                      <span className="min-w-0 truncate">{accountLabel(account)}</span>
                    </label>
                  ))}
                </div>
              )}
            </>
          )}
          <RuleConditions
            conditions={draft.conditions}
            matchAny={draft.match_any}
            sent={draft.sent}
            onChange={(conditions, match_any) => change({ conditions, match_any })}
          />
        </SettingsGroup>

        {!draft.sent && (
          <SettingsGroup title={t('rules.timing')}>
            <SettingRow
              title={t('rules.runWhen')}
              control={
                <SelectInput
                  aria-label={t('rules.timing')}
                  value={draft.timing}
                  onChange={(event) => pickTiming(event.target.value as Timing)}
                  className="w-48 rounded-xl py-1.5 pl-3 font-semibold"
                >
                  {TIMINGS.map((timing) => (
                    <option key={timing} value={timing} className="bg-chats text-primary">
                      {t(`rules.timing.${timing}`)}
                    </option>
                  ))}
                </SelectInput>
              }
            />
            {draft.timing !== 'now' && (
              <SettingRow
                title={t(draft.timing === 'age' ? 'rules.age' : 'rules.wait')}
                control={
                  <div className="flex items-center gap-2">
                    <TextInput
                      aria-label={t(draft.timing === 'age' ? 'rules.age' : 'rules.wait')}
                      type="number"
                      min={0}
                      step="any"
                      value={draft.amount}
                      invalid={delay === null}
                      aria-invalid={delay === null}
                      onChange={(event) => change({ amount: event.target.value })}
                      className="w-20 font-semibold"
                    />
                    <SelectInput
                      aria-label={t('rules.unit')}
                      value={draft.unit}
                      onChange={(event) => change({ unit: event.target.value as Unit })}
                      className="w-28 rounded-xl py-1.5 pl-3 font-semibold"
                    >
                      {UNITS.map((unit) => (
                        <option key={unit} value={unit} className="bg-chats text-primary">
                          {t(`rules.unit.${unit}`)}
                        </option>
                      ))}
                    </SelectInput>
                  </div>
                }
              />
            )}
            <p className="px-3.5 py-2.5 text-[0.6875rem] text-secondary">{t('rules.timingHint')}</p>
          </SettingsGroup>
        )}

        {/* The tag suggestions open below their row, past the card when it is the last. */}
        <SettingsGroup title={t('rules.then')} overflowVisible>
          <RuleActions
            values={draft}
            shown={draft.actions}
            sent={draft.sent}
            trashHint={t(draft.conditions.some(conditionSet) ? 'rules.trashHint' : 'rules.trashAllHint')}
            moveProblem={sentMoveProblem}
            forwardingDevice={forwardingDevice}
            copyLabel={copyLabel}
            moveLabel={moveLabel}
            onChange={(patch, actions) => change({ ...patch, actions })}
          />
        </SettingsGroup>

        {editConflict && (
          <p role="alert" className="text-[0.6875rem] font-medium text-rose-500">
            {t('rules.editConflict')}
          </p>
        )}
        {invalid && !patternError && <p className="text-[0.6875rem] font-medium text-rose-500">{t('rules.invalid')}</p>}
        {invalid && patternError && (
          <div role="alert" className="flex flex-col gap-1 text-[0.6875rem] font-medium text-rose-500">
            <p>{t('rules.invalidPattern')}</p>
            <pre className="overflow-x-auto whitespace-pre font-mono text-[0.625rem]">{patternError}</pre>
          </div>
        )}
        <div className="flex justify-end gap-2">
          <Button variant="secondary" onClick={reset}>
            {t('buttons.cancel')}
          </Button>
          <Button
            leftIcon={editing || imported ? undefined : Plus}
            disabled={
              saving || !rules || (scoped && chosenAccounts.length === 0) || delay === null || !!sentMoveProblem
            }
            onClick={() => void submit()}
          >
            {editing || imported ? t('buttons.save') : t('rules.add')}
          </Button>
        </div>
      </div>
    )
  }

  return (
    <div className="flex flex-col gap-4">
      {rules?.length === 0 && <p className="text-xs text-secondary">{t('rules.empty')}</p>}
      {rules && rules.length > 0 && (
        <DndContext
          sensors={sensors}
          collisionDetection={closestCenter}
          modifiers={[restrictToVerticalAxis]}
          onDragEnd={({ active, over }) => {
            if (!over) return
            const at = (id: unknown) => rules.findIndex((rule) => rule.id === id)
            void move(at(active.id), at(over.id))
          }}
        >
          <SortableContext items={rules.map((rule) => rule.id)} strategy={verticalListSortingStrategy}>
            <div className="overflow-hidden rounded-xl border border-border divide-rows-border/40">
              {rules.map((rule, at) => {
                const left = status.running[rule.id]
                const failure = lastFailure(rule)
                const lost = lostAccount(rule)
                return (
                  <RuleRow key={rule.id} id={rule.id} at={at} locked={saving} onMove={(to) => void move(at, to)}>
                    <Switch
                      checked={!rule.disabled}
                      label={t('rules.enabled')}
                      onChange={() => {
                        if (!(rule.disabled && lost)) void setDisabled(rule, !rule.disabled)
                      }}
                    />
                    <div className="min-w-0 flex-1">
                      <div className={`flex min-w-0 items-center gap-1.5 ${rule.disabled ? 'opacity-50' : ''}`}>
                        {rule.accounts.map((id) => {
                          const account = allAccounts.find((item) => item.id === id)
                          const name = account ? accountLabel(account) : id
                          return (
                            <span key={id} title={name} className="shrink-0">
                              <AccountAvatar accountId={id} name={name} src={account?.avatar_url} size={16} />
                            </span>
                          )
                        })}
                        <p className="min-w-0 truncate font-medium text-primary">{rule.name || condition(rule)}</p>
                      </div>
                      {rule.name && (
                        <p className={`truncate text-secondary ${rule.disabled ? 'opacity-50' : ''}`}>
                          {condition(rule)}
                        </p>
                      )}
                      <p className={`truncate text-accent ${rule.disabled ? 'opacity-50' : ''}`}>{summary(rule)}</p>
                      {left !== undefined && (
                        <p className="truncate text-secondary">{t('rules.runLeft', { count: left })}</p>
                      )}
                      {lost && <p className="text-rose-500">{t('rules.accountGone')}</p>}
                      {failure && (
                        <p className="truncate text-rose-500" title={failure.detail}>
                          {t('rules.lastFailed')}
                        </p>
                      )}
                    </div>
                    {left !== undefined ? (
                      <IconButton
                        icon={Square}
                        iconSize={13}
                        label={t('rules.stop')}
                        size="sm"
                        onClick={() => void stop(rule)}
                      />
                    ) : (
                      <IconButton
                        icon={Play}
                        iconSize={13}
                        label={t('rules.run')}
                        size="sm"
                        disabled={saving || starting !== null || rule.disabled}
                        onClick={() => void run(rule)}
                      />
                    )}
                    <IconButton
                      icon={Pencil}
                      iconSize={13}
                      label={t('rules.edit')}
                      size="sm"
                      disabled={saving || importing}
                      onClick={() => void edit(rule)}
                    />
                    <IconButton
                      icon={Trash2}
                      iconSize={13}
                      label={t('rules.delete')}
                      size="sm"
                      disabled={saving}
                      onClick={() => void remove(rule)}
                    />
                  </RuleRow>
                )
              })}
            </div>
          </SortableContext>
        </DndContext>
      )}

      <div className="flex items-center gap-2">
        <Button
          leftIcon={Plus}
          disabled={!rules || saving || importing}
          onClick={() => {
            setImportText(null)
            setAdding(true)
          }}
        >
          {t('rules.add')}
        </Button>
        <Button
          variant="secondary"
          leftIcon={Upload}
          disabled={!rules || saving || importing}
          onClick={() => {
            setImportInvalid(false)
            setImportText(importText === null ? '' : null)
          }}
        >
          {t('rules.import')}
        </Button>
      </div>
      {importText !== null && (
        <Form
          className="flex flex-col gap-1"
          onSubmit={(event) => {
            event.preventDefault()
            void importRule()
          }}
        >
          <textarea
            autoFocus
            aria-label={t('rules.importPlaceholder')}
            placeholder={t('rules.importPlaceholder')}
            rows={10}
            spellCheck={false}
            value={importText}
            disabled={importing}
            onChange={(event) => {
              setImportText(event.target.value)
              setImportInvalid(false)
            }}
            className={`w-full resize-y rounded-lg border bg-chats px-2.5 py-2 font-mono text-[0.6875rem] leading-relaxed text-primary placeholder-secondary outline-none transition-colors disabled:cursor-not-allowed disabled:opacity-60 ${
              importInvalid ? 'border-rose-400 focus:border-rose-500' : 'border-border focus:border-accent'
            }`}
          />
          <div className="flex items-center justify-end gap-2">
            {importInvalid && (
              <p role="alert" className="mr-auto text-xs text-rose-500">
                {t('rules.importInvalid')}
              </p>
            )}
            <Button type="submit" disabled={!importText.trim() || importing}>
              {t('common.import')}
            </Button>
          </div>
        </Form>
      )}

      {status.log.length > 0 && (
        <SettingsGroup title={t('rules.activity')}>
          {status.log.slice(0, ACTIVITY_SHOWN).map((entry, at) => (
            <div key={at} className="flex items-baseline justify-between gap-3 px-3.5 py-2 text-xs">
              <span
                className={`min-w-0 truncate ${entry.failed ? 'text-rose-500' : 'text-primary'}`}
                title={entry.detail || undefined}
              >
                {entry.subject || t('rules.activityRun', { count: entry.count })}
              </span>
              <span className="shrink-0 text-secondary">{formatDateTime(new Date(entry.at * 1000))}</span>
            </div>
          ))}
        </SettingsGroup>
      )}
    </div>
  )
}
