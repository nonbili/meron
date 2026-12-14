import type { ComposeDraft, ComposerAttachment } from '../types'

type CloseComposeSession = () => Promise<void>

export type ComposeSession = {
  saveChain: Promise<void>
  pendingEdits: Set<Promise<unknown>>
  saveGeneration: number
  savesStopped: boolean
  /** The draft as its composer last saw it, to tell an edit. */
  seenDraft?: ComposeDraft
  savedAccountId?: string
  savedDraftMessageId?: string
  close?: CloseComposeSession
  /** Closes the tab but keeps the message in Drafts (Esc). */
  closeKeepingDraft?: CloseComposeSession
  closing?: Promise<void>
  savingToClose?: boolean
  setClosingState?: (closing: boolean) => void
  /** A message's attachments on their way into the tab. */
  attachmentFetches: Set<Promise<ComposerAttachment[]>>
}

/** A draft the Esc save wrote, and how to bring its closed tab back. */
export type SavedDraft = { draftMessageId: string; reopen: () => void }

const sessions = new Map<string, ComposeSession>()
const draftSaves = new Map<Promise<SavedDraft | null>, ComposeDraft>()

// The compose tabs with edits made in this browser tab that haven't been saved
// to Drafts yet. Kept through a reload, which restores the edits themselves,
// but not shared with the browser's other tabs, unlike the drafts.
const UNSAVED_KEY = 'meron-unsaved-drafts'
const unsaved = new Set<string>(loadUnsaved())

function loadUnsaved(): string[] {
  try {
    const ids: unknown = JSON.parse(sessionStorage.getItem(UNSAVED_KEY) ?? '[]')
    return Array.isArray(ids) ? ids.filter((id) => typeof id === 'string') : []
  } catch {
    return []
  }
}

export const isDraftUnsaved = (tabId: string) => unsaved.has(tabId)

export function setDraftUnsaved(tabId: string, value: boolean) {
  if (unsaved.has(tabId) === value) return
  if (value) unsaved.add(tabId)
  else unsaved.delete(tabId)
  try {
    sessionStorage.setItem(UNSAVED_KEY, JSON.stringify([...unsaved]))
  } catch {
    // Known until a reload, then.
  }
}

/** Track an Esc save, which outlives its tab. Resolves null when it failed. */
export function trackDraftSave(save: Promise<SavedDraft | null>, draft: ComposeDraft) {
  draftSaves.set(save, draft)
  void save.finally(() => draftSaves.delete(save))
}

/** Whether an Esc save of a draft `matches` picks out is running. */
export function draftSaveRunning(matches: (draft: ComposeDraft) => boolean): boolean {
  return [...draftSaves.values()].some(matches)
}

/**
 * Wait for the Esc saves of the drafts `matches` picks out, and no others: a
 * slow save must not hold up a draft it has nothing to do with.
 */
export async function draftSavesSettled(matches: (draft: ComposeDraft) => boolean): Promise<SavedDraft[]> {
  const pending = [...draftSaves].filter(([, draft]) => matches(draft)).map(([save]) => save)
  const saved = await Promise.all(pending)
  return saved.filter((save) => save !== null)
}

/** Wait for every Esc save running; false when one failed. */
export async function allDraftSavesLanded(): Promise<boolean> {
  return (await Promise.all(draftSaves.keys())).every((save) => save !== null)
}

/** Whether a tab's attachments are still being copied in from its draft. */
export function composeAttachmentsLoading(tabId: string): boolean {
  return (sessions.get(tabId)?.attachmentFetches.size ?? 0) > 0
}

export function getComposeSession(tabId: string): ComposeSession {
  const existing = sessions.get(tabId)
  if (existing) return existing
  const session: ComposeSession = {
    saveChain: Promise.resolve(),
    pendingEdits: new Set(),
    saveGeneration: 0,
    savesStopped: false,
    attachmentFetches: new Set(),
  }
  sessions.set(tabId, session)
  return session
}

export function registerComposeSession(
  tabId: string,
  close: CloseComposeSession,
  closeKeepingDraft?: CloseComposeSession,
  setClosingState?: (closing: boolean) => void,
) {
  const session = getComposeSession(tabId)
  session.close = close
  session.closeKeepingDraft = closeKeepingDraft
  session.setClosingState = setClosingState
  setClosingState?.(!!session.savingToClose)
}

function runClose(session: ComposeSession, close: CloseComposeSession): Promise<void> {
  if (session.closing) return session.closing
  const run = close().finally(() => {
    if (session.closing === run) session.closing = undefined
  })
  session.closing = run
  return run
}

export function closeComposeSession(tabId: string, fallback: CloseComposeSession): Promise<void> {
  const session = getComposeSession(tabId)
  return runClose(session, session.close ?? fallback)
}

/**
 * Esc in a compose tab: close it, keeping the message in Drafts. Only a
 * mounted composer can do that (it owns the last save), so for a tab without
 * one this returns false and leaves the key to others. Shares `closing` with
 * the × so the two never race.
 */
export function closeComposeSessionKeepingDraft(tabId: string): boolean {
  const session = sessions.get(tabId)
  if (!session?.closeKeepingDraft) return false
  void runClose(session, session.closeKeepingDraft)
  return true
}

/** A handoff shares the close lock, so discard, send and window close cannot overtake it. */
export function transferComposeSession(tabId: string, transfer: CloseComposeSession): Promise<void> {
  return runClose(getComposeSession(tabId), transfer)
}

export function forgetComposeSession(tabId: string) {
  sessions.delete(tabId)
}

export function pruneComposeSessions(liveTabIds: Set<string>) {
  for (const tabId of sessions.keys()) {
    if (!liveTabIds.has(tabId)) sessions.delete(tabId)
  }
  for (const tabId of unsaved) if (!liveTabIds.has(tabId)) setDraftUnsaved(tabId, false)
}
