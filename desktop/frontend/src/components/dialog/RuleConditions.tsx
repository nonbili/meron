import { useEffect, useId, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import { Plus, X } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { accounts$, isLocalAccountId, isMailFolderAccount } from '../../states/accounts'
import { mail$ } from '../../states/mail'
import { ensureAccountFolders } from '../../states/mailFolders'
import { loadTagCounts } from '../../states/mailTags'
import {
  addressRuleField,
  listRuleField,
  readsBody,
  RULE_FIELDS,
  textRuleField,
  valuedRuleField,
  type RuleCondition,
  type RuleField,
} from '../../states/mailRules'
import { ruleAddresses } from '../../lib/recipientInput'
import { RecipientInput } from '../composer/RecipientInput'
import { SelectInput } from '../field/Field'
import { inputClass } from '../search/SearchOptions'
import { SegmentedRow } from './AccountSettingsRows'

const FIELD_LABELS: Record<RuleField, string> = {
  from: 'composer.fields.from',
  to: 'composer.fields.to',
  participant: 'rules.field.participant',
  subject: 'composer.fields.subject',
  body: 'rules.field.body',
  subject_or_body: 'rules.field.subjectOrBody',
  attachment_name: 'rules.field.attachmentName',
  folder: 'rules.field.folder',
  words: 'rules.field.words',
  tag: 'rules.field.tag',
  attachment: 'filters.hasAttachment',
  unread: 'filters.unread',
  starred: 'filters.starred',
}

/** A condition as the form holds it: `key` keeps a row's inputs its own while others come and go. */
export type DraftCondition = RuleCondition & { key: number }

let nextKey = 0

export const draftCondition = (
  condition: RuleCondition = { field: 'from', value: '', negate: false },
): DraftCondition => ({
  ...condition,
  key: nextKey++,
})

/**
 * Whether a condition says anything: one left blank is dropped on save. A pattern,
 * a folder or an attachment name stays, for the core to refuse: dropping a rule's
 * only one would make it take all mail.
 */
export const conditionSet = ({ field, value, regex }: RuleCondition) =>
  !valuedRuleField(field) || !!value.trim() || !!regex || field === 'folder' || field === 'attachment_name'

/** A condition as the rule list sums it up. */
export function useConditionSummary() {
  const { t } = useTranslation()
  return (conditions: RuleCondition[], matchAny: boolean) => {
    const parts = conditions.filter(conditionSet).map((condition) => {
      const label = t(FIELD_LABELS[condition.field])
      const value = condition.regex ? `/${condition.value}/` : condition.value.trim()
      // How it reads the text matters as much as what it looks for.
      const options = [
        condition.ignore_accents && t('rules.ignoreAccents'),
        condition.skip_quoted && t('rules.skipQuoted'),
      ].filter(Boolean)
      const text =
        (valuedRuleField(condition.field) ? `${label}: ${value}` : label) +
        (options.length > 0 ? ` (${options.join(', ')})` : '')
      return condition.negate ? t('rules.summary.not', { condition: text }) : text
    })
    if (parts.length === 0) return t('rules.allMail')
    const joined = parts.join(' · ')
    return matchAny && parts.length > 1 ? t('rules.summaryAny', { conditions: joined }) : joined
  }
}

// One row per condition: what to look at, whether it should or shouldn't
// match, and the value, which depends on the field.
export function RuleConditions({
  conditions,
  matchAny,
  sent,
  onChange,
}: {
  conditions: DraftCondition[]
  matchAny: boolean
  /** For mail the user sends, which is acted on before any body is downloaded. */
  sent: boolean
  onChange: (conditions: DraftCondition[], matchAny: boolean) => void
}) {
  const { t } = useTranslation()
  // A tag is picked from those there are, as one mistyped would match nothing,
  // or everything when negated.
  const [tags, setTags] = useState<string[]>([])
  const wantsTags = conditions.some((condition) => condition.field === 'tag')
  useEffect(() => {
    if (!wantsTags) return
    void loadTagCounts().then(
      (counts) => setTags(counts.map(({ tag }) => tag).sort((a, b) => a.localeCompare(b))),
      () => setTags([]),
    )
  }, [wantsTags])
  // A folder is named as the server does: offered from the accounts' lists.
  const accounts = useValue(accounts$)
  const foldersByAccount = useValue(mail$.foldersByAccount)
  const folderListId = useId()
  const wantsFolders = conditions.some((condition) => condition.field === 'folder')
  const folderAccounts = accounts.filter((account) => isMailFolderAccount(account) && !isLocalAccountId(account.id))
  const folderAccountIds = folderAccounts.map((account) => account.id).join('\n')
  useEffect(() => {
    if (!wantsFolders) return
    for (const id of folderAccountIds.split('\n').filter(Boolean)) void ensureAccountFolders(id).catch(() => {})
  }, [wantsFolders, folderAccountIds])
  const folders = wantsFolders
    ? [
        ...new Map(
          folderAccounts
            .flatMap((account) => foldersByAccount?.[account.id] ?? [])
            .filter((folder) => !!folder?.id)
            .map((folder) => [folder.id, folder.name || folder.id] as const),
        ),
      ].sort(([a], [b]) => a.localeCompare(b))
    : []
  const update = (at: number, patch: Partial<RuleCondition>) =>
    onChange(
      conditions.map((condition, index) => (index === at ? { ...condition, ...patch } : condition)),
      matchAny,
    )

  // A value only carries over between fields that take the same kind: text
  // can't become a tag, which has to be one there is.
  const kind = (field: RuleField) =>
    !valuedRuleField(field)
      ? ''
      : addressRuleField(field)
        ? 'address'
        : field === 'tag' || field === 'folder'
          ? field
          : 'text'
  const pickField = (at: number, field: RuleField) => {
    const was = conditions[at]
    const kept = kind(field) !== '' && kind(field) === kind(was.field)
    // A pattern stays one between text fields; options go where they mean nothing.
    const text = textRuleField(field)
    update(at, {
      field,
      value: kept || (text && textRuleField(was.field)) ? was.value : '',
      regex: text ? was.regex : undefined,
      ignore_accents: text ? was.ignore_accents : undefined,
      skip_quoted: readsBody(field) ? was.skip_quoted : undefined,
    })
  }

  const operators = (field: RuleField): [string, string][] =>
    !valuedRuleField(field)
      ? [
          ['is', t('rules.op.yes')],
          ['not', t('rules.op.no')],
        ]
      : field === 'tag' || field === 'folder'
        ? [
            ['is', t('rules.op.is')],
            ['not', t('rules.op.isNot')],
          ]
        : [
            ['is', t('rules.op.contains')],
            ['not', t('rules.op.notContains')],
            ...(textRuleField(field)
              ? ([
                  ['isRe', t('rules.op.matches')],
                  ['notRe', t('rules.op.notMatches')],
                ] as [string, string][])
              : []),
          ]

  return (
    <>
      {conditions.length > 1 && (
        <SegmentedRow
          title={t('rules.match')}
          value={matchAny ? 'any' : 'all'}
          options={[
            { value: 'all', label: t('rules.match.all') },
            { value: 'any', label: t('rules.match.any') },
          ]}
          onChange={(value) => onChange(conditions, value === 'any')}
        />
      )}
      <div className="flex flex-col gap-2 px-3.5 py-2.5">
        {conditions.map((condition, at) => {
          const label = t(FIELD_LABELS[condition.field])
          const operator = `${condition.negate ? 'not' : 'is'}${condition.regex ? 'Re' : ''}`
          const options = [
            textRuleField(condition.field) && {
              key: 'ignore_accents' as const,
              label: t('rules.ignoreAccents'),
            },
            readsBody(condition.field) && { key: 'skip_quoted' as const, label: t('rules.skipQuoted') },
          ].filter((option) => !!option)
          return (
            <div key={condition.key} data-condition={at} className="flex flex-wrap items-center gap-2">
              <SelectInput
                aria-label={t('rules.field')}
                value={condition.field}
                onChange={(event) => pickField(at, event.target.value as RuleField)}
                wrapperClassName="w-36 min-w-28 shrink"
                className="rounded-lg py-1.5 pl-2.5 text-xs"
              >
                {/* A row keeps the field it has, even one no new row is offered. */}
                {[
                  ...RULE_FIELDS.filter((field) => !(sent && (readsBody(field) || field === 'folder'))),
                  ...(RULE_FIELDS.includes(condition.field) ? [] : [condition.field]),
                ].map((field) => (
                  <option key={field} value={field} className="bg-chats text-primary">
                    {t(FIELD_LABELS[field])}
                  </option>
                ))}
              </SelectInput>
              <SelectInput
                aria-label={t('rules.op')}
                value={operator}
                onChange={(event) =>
                  update(at, {
                    negate: event.target.value.startsWith('not'),
                    regex: event.target.value.endsWith('Re') || undefined,
                  })
                }
                wrapperClassName="w-36 min-w-28 shrink"
                className="rounded-lg py-1.5 pl-2.5 text-xs"
              >
                {operators(condition.field).map(([value, text]) => (
                  <option key={value} value={value} className="bg-chats text-primary">
                    {text}
                  </option>
                ))}
              </SelectInput>
              {addressRuleField(condition.field) && !condition.regex ? (
                <label className="flex min-w-40 flex-1">
                  <span className="sr-only">{label}</span>
                  <RecipientInput
                    bare
                    value={condition.value}
                    onChange={(value) => update(at, { value })}
                    rewrite={ruleAddresses}
                    accountId=""
                    className={`${inputClass} w-full`}
                  />
                </label>
              ) : condition.field === 'tag' ? (
                <SelectInput
                  aria-label={label}
                  value={condition.value}
                  onChange={(event) => update(at, { value: event.target.value })}
                  wrapperClassName="min-w-40 flex-1"
                  className="rounded-lg py-1.5 pl-2.5 text-xs"
                >
                  <option value="" disabled className="bg-chats text-secondary">
                    {t('rules.chooseTag')}
                  </option>
                  {/* One the list doesn't have yet stays as it was. */}
                  {(condition.value && !tags.includes(condition.value) ? [condition.value, ...tags] : tags).map(
                    (tag) => (
                      <option key={tag} value={tag} className="bg-chats text-primary">
                        {tag}
                      </option>
                    ),
                  )}
                </SelectInput>
              ) : condition.field === 'folder' ? (
                <div className="flex min-w-40 flex-1">
                  <input
                    aria-label={label}
                    list={folderListId}
                    value={condition.value}
                    placeholder={t('rules.chooseFolder')}
                    onChange={(event) => update(at, { value: event.target.value })}
                    className={`${inputClass} w-full`}
                  />
                </div>
              ) : valuedRuleField(condition.field) ? (
                // Narrow, it takes a line of its own rather than shrinking away.
                <div className="flex min-w-40 flex-1">
                  <input
                    aria-label={label}
                    value={condition.value}
                    spellCheck={condition.regex ? false : undefined}
                    onChange={(event) => update(at, { value: event.target.value })}
                    className={`${inputClass} w-full ${condition.regex ? 'font-mono' : ''}`}
                  />
                </div>
              ) : (
                <span className="flex-1" />
              )}
              <button
                type="button"
                aria-label={t('rules.removeCondition')}
                title={t('rules.removeCondition')}
                onClick={() =>
                  onChange(
                    conditions.filter((_, index) => index !== at),
                    matchAny,
                  )
                }
                className="flex h-6 w-6 shrink-0 cursor-pointer items-center justify-center rounded-md text-secondary transition-colors hover:bg-active hover:text-primary"
              >
                <X size={13} />
              </button>
              {options.length > 0 && (
                <div className="flex basis-full flex-wrap gap-x-4 gap-y-1 pl-1">
                  {options.map(({ key, label: text }) => (
                    <label
                      key={key}
                      className="flex cursor-pointer items-center gap-1.5 text-[0.6875rem] text-secondary"
                    >
                      <input
                        type="checkbox"
                        checked={!!condition[key]}
                        onChange={(event) => update(at, { [key]: event.target.checked || undefined })}
                        className="accent-accent"
                      />
                      {text}
                    </label>
                  ))}
                </div>
              )}
            </div>
          )
        })}
        {wantsFolders && (
          <datalist id={folderListId}>
            {folders.map(([id, name]) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </datalist>
        )}
        <button
          type="button"
          onClick={() => onChange([...conditions, draftCondition()], matchAny)}
          className="flex w-fit cursor-pointer items-center gap-1.5 rounded-md py-1 text-xs font-semibold text-accent hover:underline"
        >
          <Plus size={13} />
          {t('rules.addCondition')}
        </button>
        <p className="text-[0.6875rem] text-secondary">{t('rules.queryHint')}</p>
        {conditions.some(({ field, regex }) => listRuleField(field) && !regex) && (
          <p className="text-[0.6875rem] text-secondary">{t('rules.valuesHint')}</p>
        )}
        {conditions.some(({ field }) => field === 'to') && (
          <p className="text-[0.6875rem] text-secondary">{t('rules.toHint')}</p>
        )}
        {conditions.some(({ field }) => field === 'participant') && (
          <p className="text-[0.6875rem] text-secondary">{t('rules.participantHint')}</p>
        )}
        {conditions.some((condition) => condition.regex) && (
          <p className="text-[0.6875rem] text-secondary">{t('rules.patternHint')}</p>
        )}
      </div>
    </>
  )
}
