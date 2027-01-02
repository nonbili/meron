import { batch } from '@legendapp/state'
import type { Message } from '../types'
import type { TagCount, TagCounts, TagReplacement, TagsSet } from '../generated/protocol'
import { editableRule, type Rule } from './mailRules'
import { invoke } from '../lib/bridge'
import { columnReadsTags, loadKanbanColumn } from '../lib/kanbanData'
import {
  getKanbanColumns,
  kanban$,
  kanbanBoardColumnKey,
  kanbanColumnKey,
  kanbanColumnQueries,
  renameKanbanColumnQueries,
} from './kanban'
import { loadThreads, mail$ } from './mail'
import { isSavedSearchAccount, reloadCustomViews, savedSearchQuery } from './customViews'
import { deselectBulkThreads, selectedBulkItems, showToast, ui$ } from './ui'

export type { TagCount }

/** The tags of each of some threads. */
export type TagsByThread = Map<string, string[]>

export function openTagDialog(threadIds: string[]) {
  ui$.tagThreadIds.set(threadIds)
}

// What some threads are tagged with right now, from whichever view holds each: a
// list row, or its open messages, any one of which may carry a given tag. Those
// no view holds are left out.
function loadedTags(threadIds: string[]): TagsByThread {
  const wanted = new Set(threadIds)
  const rows = new Map<string, string[]>()
  for (const threads of [mail$.threads.peek(), ...Object.values(kanban$.threads.peek())]) {
    for (const { thread_id: id, tags } of threads) if (wanted.has(id) && !rows.has(id)) rows.set(id, tags ?? [])
  }
  const found = new Map([...rows].map(([id, tags]) => [id, new Set(tags)]))
  for (const { thread_id: id, tags } of mail$.messages.peek()) {
    if (wanted.has(id)) found.set(id, new Set([...(found.get(id) ?? []), ...(tags ?? [])]))
  }
  return new Map([...found].map(([id, tags]) => [id, [...tags].sort()]))
}

export function tagsByThread(threadIds: string[]): TagsByThread {
  const loaded = loadedTags(threadIds)
  return new Map(threadIds.map((id) => [id, loaded.get(id) ?? []]))
}

/** How many of the threads have each tag, the most shared tags first. */
export function tagUse(tags: TagsByThread): Map<string, number> {
  const use = new Map<string, number>()
  for (const tag of [...tags.values()].flat()) use.set(tag, (use.get(tag) ?? 0) + 1)
  return new Map([...use].sort(([a, m], [b, n]) => n - m || (a < b ? -1 : 1)))
}

// The core saves a tag without touching the network and rejects one it cannot
// store, so views update from its answer rather than optimistically.
export async function setThreadTags(threadId: string, add: string[], remove: string[]): Promise<string[]> {
  const { saved, error } = await setThreadsTags([threadId], add, remove)
  if (error !== undefined) throw error
  return saved.get(threadId) ?? []
}

/** The tags of the threads a change was saved for, and why it wasn't for the
 *  first of any others. */
export type TagChange = { saved: TagsByThread; error?: unknown }

// One change at a time, each from what the one before it left: a batch shows
// its answers once it has them all, which must not undo a newer change.
let tagChanges: Promise<unknown> = Promise.resolve()

function queueTagChange(change: () => Promise<TagChange>): Promise<TagChange> {
  const done = tagChanges.then(change)
  tagChanges = done.catch(() => {})
  return done
}

/** The same change to several threads, leaving their other tags alone. */
export function setThreadsTags(threadIds: string[], add: string[], remove: string[]): Promise<TagChange> {
  return queueTagChange(() => saveThreadsTags(threadIds, add, remove))
}

async function saveThreadsTags(threadIds: string[], add: string[], remove: string[]): Promise<TagChange> {
  const results = await Promise.allSettled(
    threadIds.map(async (id) => {
      const { tags } = await invoke<TagsSet>('mail.setTags', { thread_id: id, add, remove })
      return [id, tags] as const
    }),
  )
  const saved: TagsByThread = new Map(
    results.flatMap((result) => (result.status === 'fulfilled' ? [result.value] : [])),
  )
  if (saved.size > 0) showThreadTags(saved, [...add, ...remove].map(canonicalTag))
  const failure = results.find((result) => result.status === 'rejected')
  return { saved, error: failure && (failure.reason ?? new Error('mail.setTags failed')) }
}

function showThreadTags(saved: TagsByThread, changed: string[]) {
  const tagged = (message: Message): Message => {
    const tags = saved.get(message.thread_id)
    return tags ? { ...message, tags } : message
  }
  batch(() => {
    mail$.threads.set(mail$.threads.get().map(tagged))
    mail$.messages.set(mail$.messages.get().map(tagged))
    for (const [key, threads] of Object.entries(kanban$.threads.get())) {
      if (threads.some((thread) => saved.has(thread.thread_id))) kanban$.threads[key].set(threads.map(tagged))
    }
  })
  const reloads = reloadTagColumns()
  // A search for one of the tags may no longer list a thread, and a background
  // refresh of a search keeps rows it does not find: read it fresh. Any other
  // search lists what it did, and keeps the pages scrolled in so far.
  const searched = searchedTags(`${ui$.query.peek()} ${savedSearchQuery(ui$.selectedAccount.peek())}`)
  if (changed.some((tag) => searched.includes(tag))) reloads.push(loadThreads(true))
  if (reloads.length === 0) return
  // As each view shows its new rows: another one, or the server's part of a
  // search, can take long after that.
  const stops = [mail$.threads.onChange(deselectGoneThreads), kanban$.threads.onChange(deselectGoneThreads)]
  void Promise.allSettled(reloads).then(() => stops.forEach((stop) => stop()))
}

// Threads that lost the tag their view lists are no longer on screen, and a later
// bulk move or delete must not take them along.
function deselectGoneThreads() {
  const board = kanban$.activeBoardId.peek()
  const columns = getKanbanColumns(board)
  const shown = new Map<string, Set<string>>()
  const gone = selectedBulkItems().filter(({ surface, groupKey, threadId }) => {
    if (!shown.has(groupKey)) {
      const column = columns.find((column) => groupKey === `kanban:${kanbanBoardColumnKey(board, column)}`)
      const rows =
        surface === 'thread-list' ? mail$.threads.peek() : column && kanban$.threads[kanbanColumnKey(column)].peek()
      shown.set(groupKey, new Set((rows ?? []).map((thread) => thread.thread_id)))
    }
    return !shown.get(groupKey)!.has(threadId)
  })
  if (gone.length > 0) deselectBulkThreads(gone)
}

/** The tags a search asks for, as `tag:name`. */
const searchedTags = (query: string) =>
  [...query.matchAll(/(?:^|[\s(-])tag:("[^"]*"|[^\s)]+)/gi)].map(([, tag]) => canonicalTag(tag.replaceAll('"', '')))

/** A tag as the core spells it: see `normalize_tag`. */
const canonicalTag = (input: string) => input.trim().replace(/^#+/, '').trim().split(/\s+/).join('-').toLowerCase()

// The threads without a tag. A column reload can take a thread out of every view
// while a menu or dialog for it stays open, so `shown` is that one's own latest
// answer, for when no view can say.
function threadsWithout(threadIds: string[], tag: string, shown: () => TagsByThread): string[] {
  const loaded = loadedTags(threadIds)
  return threadIds.filter((id) => !(loaded.get(id) ?? shown().get(id) ?? []).includes(tag))
}

/** Give a tag to the threads that lack it. One that has it may have it on only
 *  some of its messages, and is left so, unless there is no other to give it to. */
export function addThreadsTag(threadIds: string[], tag: string, shown: () => TagsByThread): Promise<TagChange> {
  return queueTagChange(() => {
    const without = threadsWithout(threadIds, canonicalTag(tag), shown)
    return saveThreadsTags(without.length > 0 ? without : threadIds, [tag], [])
  })
}

// Flip one tag on some threads, answering with their tags as far as known: off
// when all of them have it, else on for the ones that don't. Quick clicks on a
// tag must cancel out, however many menus came and went.
export async function toggleThreadTags(
  threadIds: string[],
  tag: string,
  shown: () => TagsByThread,
): Promise<TagsByThread> {
  const { saved, error } = await queueTagChange(() => {
    const without = threadsWithout(threadIds, tag, shown)
    return without.length > 0 ? saveThreadsTags(without, [tag], []) : saveThreadsTags(threadIds, [], [tag])
  })
  if (error !== undefined) showToast(error instanceof Error ? error.message : String(error), 'error')
  return tagsAfter(threadIds, saved)
}

/** What a menu or dialog shows after a change: those left out of it too, as a
 *  change queued earlier may have reached them since it opened. */
export function tagsAfter(threadIds: string[], saved: TagsByThread): TagsByThread {
  return new Map([...loadedTags(threadIds), ...saved])
}

// A tag column may gain or lose threads, which no folder sync announces. With
// `every`, the rest load too, which supersedes any read from before a change.
function reloadTagColumns(every = false): Promise<void>[] {
  const reloads: Promise<void>[] = []
  const query = kanban$.searchQuery.peek().trim()
  const scope = kanban$.searchScope.peek()
  for (const column of getKanbanColumns(kanban$.activeBoardId.peek())) {
    if (!every && !columnReadsTags({ ...column, query: `${column.query ?? ''} ${query}` })) continue
    reloads.push(loadKanbanColumn(column, false, scope === 'all' || scope === kanbanColumnKey(column) ? query : ''))
  }
  return reloads
}

// Rename a tag everywhere, or delete it with no `to`. The core handles mail and
// rules, answering with the name it kept and the rules as they now stand; boards
// live here, so their saved searches go through it to be rewritten; views are
// the core's, which rewrites their queries itself. Whatever is
// on screen follows, as no sync announces this either.
export async function replaceTag(tag: string, to?: string): Promise<Rule[]> {
  const queries = kanbanColumnQueries()
  const result = await invoke<TagReplacement>('mail.replaceTag', {
    tag,
    to,
    queries,
  })
  const next = result.tag ?? undefined
  const swap = <T extends { tags?: string[] }>(item: T): T => {
    if (!item.tags?.includes(tag)) return item
    const tags = item.tags.flatMap((name) => (name !== tag ? [name] : next ? [next] : []))
    return { ...item, tags: [...new Set(tags)].sort() }
  }
  mail$.threads.set(mail$.threads.get().map(swap))
  mail$.messages.set(mail$.messages.get().map(swap))
  kanban$.threads.set(
    Object.fromEntries(Object.entries(kanban$.threads.get()).map(([key, threads]) => [key, threads.map(swap)])),
  )
  renameKanbanColumnQueries(new Map(queries.map((query, at) => [query, result.queries?.[at] ?? query])))
  reloadTagColumns(true)
  // The core rewrote saved search views itself; one on screen reloads when read.
  void reloadCustomViews().catch(console.error)
  // Read the list again, which also supersedes a read from before this change. A
  // search may gain or lose results, so it runs fresh: a background refresh keeps
  // rows it does not find.
  void loadThreads(ui$.query.peek().trim() !== '' || isSavedSearchAccount(ui$.selectedAccount.peek()))
  return (result.rules ?? []).map(editableRule)
}

export async function loadTagCounts(): Promise<TagCount[]> {
  const { tags } = await invoke<TagCounts>('mail.tagList', {})
  return tags ?? []
}
