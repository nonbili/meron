import { invoke } from '../lib/bridge'

import type {
  Rule as ProtocolRule,
  RuleCondition as ProtocolCondition,
  RuleCount,
  RuleList,
  RuleSource,
  RuleStatus,
} from '../generated/protocol'

export type { RuleLogEntry, RuleStatus, RuleTrigger } from '../generated/protocol'

export type RuleMove = '' | 'archive' | 'trash' | 'folder'

/**
 * From, To, Any participant, Subject and Attachment name take comma-separated
 * alternatives; the last three take no value. Any participant is From, To, Cc or
 * Bcc. Body and Subject or body wait for the message to be
 * downloaded. Folder is the folder the mail is in. Words is search text, where a
 * rule from before rows keeps what no row could say.
 */
export type RuleField =
  | 'from'
  | 'to'
  | 'participant'
  | 'subject'
  | 'body'
  | 'subject_or_body'
  | 'attachment_name'
  | 'folder'
  | 'words'
  | 'tag'
  | 'attachment'
  | 'unread'
  | 'starred'

/** The fields a new row may take: Words only ever comes from an older rule. */
export const RULE_FIELDS: RuleField[] = [
  'from',
  'to',
  'participant',
  'subject',
  'body',
  'subject_or_body',
  'attachment_name',
  'folder',
  'tag',
  'attachment',
  'unread',
  'starred',
]

/** Whether a field takes addresses, which the editor completes from contacts. */
export const addressRuleField = (field: RuleField) => ['from', 'to', 'participant'].includes(field)

/** Whether a field takes several values, separated by commas, any of which will do. */
export const listRuleField = (field: RuleField) =>
  ['from', 'to', 'participant', 'subject', 'attachment_name'].includes(field)

/** Whether a field reads the body, which a rule for sent mail can't. */
export const readsBody = (field: RuleField) => field === 'body' || field === 'subject_or_body'

export const valuedRuleField = (field: RuleField) => !['attachment', 'unread', 'starred'].includes(field)

/** Whether a field reads text, which can be a pattern or read without accents. */
export const textRuleField = (field: RuleField) =>
  ['from', 'to', 'participant', 'subject', 'body', 'subject_or_body', 'attachment_name'].includes(field)

// The editor narrows the two free-form strings to its supported choices.
// Drafts can omit timing and action fields that the core fills on save.
export type RuleCondition = ProtocolCondition & { field: RuleField }
type DraftDefaults = 'trigger' | 'delay_seconds' | 'forward_to' | 'sent'
export type Rule = Omit<ProtocolRule, 'conditions' | 'move_to' | DraftDefaults> &
  Partial<Pick<ProtocolRule, DraftDefaults>> & {
    conditions: RuleCondition[]
    move_to: RuleMove
  }

/** A rule as the core answers it, narrowed to what the editor offers. */
export function editableRule(rule: ProtocolRule): Rule {
  return {
    ...rule,
    conditions: (rule.conditions ?? []).map((condition) => ({ ...condition, field: condition.field as RuleField })),
    match_any: !!rule.match_any,
    move_to: rule.move_to as RuleMove,
  }
}

/** The folders besides the Inbox a run over existing mail looks in: those its folder conditions name. */
export const ruleRunFolders = (rule: Rule) => [
  ...new Set(
    rule.conditions
      .filter((condition) => condition.field === 'folder' && !condition.negate && condition.value.trim())
      .map((condition) => condition.value.trim())
      .filter((folder) => folder.toLowerCase() !== 'inbox'),
  ),
]

/** How many messages already in the Inbox, or in Sent for a rule for sent mail, a saved rule would run on. */
export async function ruleMatches(rule: Rule): Promise<{ count: number; withoutBody: number }> {
  const { count, without_body } = await invoke<RuleCount>('mail.ruleMatches', {
    id: rule.id,
    expected_rule: rule,
  })
  return { count, withoutBody: without_body ?? 0 }
}

/** Runs a saved rule on the mail already in the Inbox; the work goes on in the background. */
export async function runRule(rule: Rule): Promise<number> {
  const { count } = await invoke<RuleCount>('mail.runRule', { id: rule.id, expected_rule: rule })
  return count
}

export async function loadRuleStatus(): Promise<RuleStatus> {
  const status = await invoke<RuleStatus>('mail.ruleStatus', {})
  return { log: status.log ?? [], running: status.running ?? {} }
}

/** Drops what is left of a rule run by hand; what is done stays done. */
export async function stopRule(id: string): Promise<void> {
  await invoke('mail.stopRule', { id })
}

export async function loadRules(): Promise<Rule[]> {
  const { rules } = await invoke<RuleList>('mail.rules', {})
  return (rules ?? []).map(editableRule)
}

/** A saved rule as indented text to share, which `parseRuleSource` reads back. */
export async function ruleSource(rule: Rule): Promise<string> {
  const { source } = await invoke<RuleSource>('mail.ruleSource', { rule })
  return source
}

export async function parseRuleSource(source: string): Promise<Rule> {
  const { rules } = await invoke<RuleList>('mail.parseRule', { source })
  return editableRule(rules[0])
}

// The core normalizes what it keeps and refuses a rule that could never apply.
export async function saveRules(rules: Rule[], expected_rules: Rule[]): Promise<{ rules: Rule[]; conflict?: boolean }> {
  const saved = await invoke<RuleList>('mail.setRules', { rules, expected_rules })
  return { ...saved, rules: saved.rules.map(editableRule) }
}
