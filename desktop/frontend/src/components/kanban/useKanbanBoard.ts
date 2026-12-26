import { useEffect, useRef, useState } from 'react'
import type { DragEndEvent, DragStartEvent } from '@dnd-kit/core'
import { useValue } from '@legendapp/state/react'
import { invoke } from '../../lib/bridge'
import { t } from '../../lib/i18n'
import { mailTransferError } from '../../lib/mailTransferErrors'
import { moveFeed } from '../../states/feeds'
import { setThreadTags } from '../../states/mailTags'
import { deselectBulkThreads, selectedBulkItems, showToast } from '../../states/ui'
import { rememberThreadTransfer } from '../../states/recentThreadTransfers'
import {
  getKanbanColumns,
  kanbanBoardColumnKey,
  kanbanColumnKey,
  kanban$,
  reorderKanbanColumn,
  type KanbanColumn,
} from '../../states/kanban'
import type { Account, Message } from '../../types'
import {
  KANBAN_MOVE_MESSAGES,
  SEARCH_DEBOUNCE_MS,
  isRSSAccount,
  loadKanbanColumn,
  resolveKanbanMove,
  searchTargets,
  subscribeKanbanMailReloads,
  useFoldersByAccount,
} from '../../lib/kanbanData'
import { accountFolderForRole, unifiedFolderRole } from '../../lib/unifiedFolders'
import { isMac } from '../../lib/shortcuts'
import { filterThreads, isAllFeedsThreadId } from '../../lib/threadActions'
import { connectivity$ } from '../../states/connectivity'
import { mail$ } from '../../states/mailState'

/** The modifier that turns a card drag into a copy: Option on macOS, where
 *  Ctrl+click is a right-click, and Ctrl elsewhere — each platform's own
 *  file-manager convention. */
export function isKanbanCopyModifier(event: { ctrlKey: boolean; altKey: boolean }, mac = isMac) {
  return mac ? event.altKey : event.ctrlKey
}

// All of the board's data-sync effects: folder watches, the pane reset, the
// debounced search loads, and the mail.synced/newMessages refresh listener.
// Kept out of the view so the component body stays focused on rendering.
export function useKanbanBoardSync(boardId: string, visibleColumns: KanbanColumn[], accounts: Account[]) {
  const searchQuery = useValue(kanban$.searchQuery)
  const searchScope = useValue(kanban$.searchScope)
  const searchFolderScope = useValue(kanban$.searchFolderScope)
  const activeSearchFolderScope = searchQuery.trim() ? searchFolderScope : ''
  const foldersByAccount = useFoldersByAccount()
  const searchedColumnKeysRef = useRef<Set<string>>(new Set())
  const watchedKanbanFoldersRef = useRef<Set<string>>(new Set())
  const coreRestarts = useValue(connectivity$.coreRestarts)

  // A core that was started again watches nothing yet. Before the effect below,
  // which then asks for every folder.
  useEffect(() => {
    if (coreRestarts > 0) watchedKanbanFoldersRef.current.clear()
  }, [coreRestarts])

  useEffect(() => {
    const desired = new Set<string>()
    for (const column of visibleColumns) {
      if (column.accountId === 'unified') {
        const role = unifiedFolderRole(column.folderId)
        if (role === 'inbox' || role === 'starred') continue
        for (const account of accounts) {
          if (account.included_in_unified === false || account.paused || isRSSAccount(account.id, accounts)) continue
          const folder = accountFolderForRole(foldersByAccount[account.id], role)
          if (folder) desired.add(kanbanColumnKey({ accountId: account.id, folderId: folder }))
        }
        continue
      }
      if (column.folderId.toLowerCase() === 'inbox') continue
      const account = accounts.find((item) => item.id === column.accountId)
      if (!account || account.paused || isRSSAccount(column.accountId, accounts)) continue
      // Keyed by folder alone: a saved search shares its folder's watch.
      desired.add(
        kanbanColumnKey({
          accountId: column.accountId,
          folderId: column.folderId,
        }),
      )
    }

    const current = watchedKanbanFoldersRef.current
    for (const key of current) {
      if (desired.has(key)) continue
      const [account, folder] = key.split('\n')
      if (account && folder) void invoke('watch.stop', { account, folder })
      current.delete(key)
    }
    for (const key of desired) {
      if (current.has(key)) continue
      const [account, folder] = key.split('\n')
      if (account && folder) void invoke('watch.start', { account, folder })
      current.add(key)
    }
  }, [accounts, foldersByAccount, visibleColumns, coreRestarts])

  useEffect(() => {
    return () => {
      for (const key of watchedKanbanFoldersRef.current) {
        const [account, folder] = key.split('\n')
        if (account && folder) void invoke('watch.stop', { account, folder })
      }
      watchedKanbanFoldersRef.current.clear()
    }
  }, [])

  useEffect(() => {
    if (searchScope === 'all') return
    if (visibleColumns.some((column) => kanbanColumnKey(column) === searchScope)) return
    kanban$.searchScope.set('all')
  }, [searchScope, visibleColumns])

  useEffect(() => {
    const query = searchQuery.trim()
    const targetColumns = query ? searchTargets(visibleColumns, searchScope) : []
    const targetKeys = new Set(targetColumns.map((column) => kanbanColumnKey(column)))
    const previousKeys = searchedColumnKeysRef.current

    const restoreColumns = visibleColumns.filter((column) => {
      const key = kanbanColumnKey(column)
      return previousKeys.has(key) && !targetKeys.has(key)
    })

    const run = () => {
      for (const column of restoreColumns) {
        void loadKanbanColumn(column, false)
      }
      for (const column of targetColumns) {
        void loadKanbanColumn(column, true, query)
      }
      searchedColumnKeysRef.current = targetKeys
    }

    if (!query) {
      run()
      return
    }

    const timer = window.setTimeout(run, SEARCH_DEBOUNCE_MS)
    return () => window.clearTimeout(timer)
  }, [searchQuery, searchScope, activeSearchFolderScope, visibleColumns])

  // A saved-search column searches whether or not the board search is on, so a
  // scope change reloads it too. Columns the board search covers reload above.
  const previousFolderScopeRef = useRef(searchFolderScope)
  useEffect(() => {
    if (previousFolderScopeRef.current === searchFolderScope) return
    previousFolderScopeRef.current = searchFolderScope
    const query = kanban$.searchQuery.peek().trim()
    const searched = new Set(
      query ? searchTargets(visibleColumns, kanban$.searchScope.peek()).map(kanbanColumnKey) : [],
    )
    for (const column of visibleColumns) {
      if (column.query && !searched.has(kanbanColumnKey(column))) void loadKanbanColumn(column, true)
    }
  }, [searchFolderScope, visibleColumns])

  // Columns serve cached threads; when a background sync finishes — or new mail
  // arrives via IMAP IDLE — pull the freshly-cached threads into any column that
  // shows that account/folder. `mail.synced` covers flag-only refreshes; new
  // arrivals come as `mail.newMessages`, which carries the same account/folder.
  //
  // Mounted once: the folder cache is read at event time (peek) rather than
  // captured as a dependency. Those very events refresh the folder cache, so a
  // dependency would tear this effect down mid-flush — clearing the pending
  // 250ms timer below — and the new mail would never reach the column.
  useEffect(() => {
    const eventsOn = (window as any).runtime?.EventsOn
    if (typeof eventsOn !== 'function') return
    return subscribeKanbanMailReloads(eventsOn)
  }, [])
}

// What one card's drop did; see transferThread.
type KanbanTransfer =
  | { kind: 'noop' }
  | { kind: 'blocked'; reasonKey: string }
  | { kind: 'moved' | 'copied' | 'tagged'; reload: KanbanColumn[] }
  | { kind: 'failed'; error: unknown; messageKey: string; reload: KanbanColumn[] }

// Thread/column drag-and-drop: the optimistic cross-column move plus the dnd-kit
// drag start/end handlers and the drag-overlay preview state.
export function useKanbanDnd(boardId: string, accounts: Account[]) {
  const [dragPreview, setDragPreview] = useState<{
    thread: Message
    column: KanbanColumn
    /** Every card carried, the dragged one first: its column's selection when
     *  the card is part of it, otherwise the card alone. */
    threads: Message[]
  } | null>(null)
  // The carried cards, for the drop.
  const carriedRef = useRef<Message[]>([])
  // Threads a drop is still working through: a batch takes a while, and its
  // cards stay on the board meanwhile, so a second drop could copy them twice.
  const inFlightRef = useRef(new Set<string>())
  // Whether the copy modifier is held, followed for the length of a card drag
  // so pressing or releasing it mid-drag switches between move and copy.
  const [copyDrag, setCopyDrag] = useState(false)
  const copyDragRef = useRef(false)
  const setCopy = (value: boolean) => {
    if (copyDragRef.current === value) return
    copyDragRef.current = value
    setCopyDrag(value)
  }
  const dragging = !!dragPreview
  useEffect(() => {
    if (!dragging) return
    // Pointer moves carry the modifiers too, catching a key pressed or let go
    // between the press and the drag starting (the 6px activation distance),
    // before these listeners were attached.
    const sync = (event: KeyboardEvent | PointerEvent) => setCopy(isKanbanCopyModifier(event))
    // A window losing focus mid-drag never sees the key go up.
    const reset = () => setCopy(false)
    window.addEventListener('keydown', sync, true)
    window.addEventListener('keyup', sync, true)
    window.addEventListener('pointermove', sync, true)
    window.addEventListener('blur', reset)
    return () => {
      window.removeEventListener('keydown', sync, true)
      window.removeEventListener('keyup', sync, true)
      window.removeEventListener('pointermove', sync, true)
      window.removeEventListener('blur', reset)
    }
  }, [dragging])

  const queryForColumn = (column: KanbanColumn) => {
    const query = kanban$.searchQuery.peek().trim()
    const scope = kanban$.searchScope.peek()
    const key = kanbanColumnKey(column)
    return query && (scope === 'all' || scope === key) ? query : ''
  }
  const reloadColumns = (columns: KanbanColumn[]) => {
    const unique = new Map(columns.map((column) => [kanbanColumnKey(column), column]))
    return Promise.all([...unique.values()].map((column) => loadKanbanColumn(column, false, queryForColumn(column))))
  }

  // One card's move, copy or tag, with its optimistic update and the rollback
  // of a failure, but no toast and no reload: the caller says what happened
  // once, for one card or for several, and reloads the columns it touched.
  // A batch hands in the card as it was when picked up: the column can reload
  // under a batch (a search or filter change) and drop it, and the card is what
  // says where the thread really lives.
  async function transferThread(
    threadId: string,
    source: KanbanColumn,
    target: KanbanColumn,
    copy: boolean,
    card?: Message,
  ): Promise<KanbanTransfer> {
    // Carried along with a selection, an RSS account's "All" card stays put:
    // it is no feed to move.
    if (isAllFeedsThreadId(threadId)) return { kind: 'noop' }
    const sourceKey = kanbanColumnKey(source)
    const targetKey = kanbanColumnKey(target)
    const sourceBefore = kanban$.threads[sourceKey].peek() ?? []
    const targetBefore = kanban$.threads[targetKey].peek() ?? []
    const movedThread = card ?? sourceBefore.find((thread) => thread.thread_id === threadId)
    const resolution = resolveKanbanMove(source, target, movedThread, accounts, copy)
    if (resolution.kind === 'noop') return { kind: 'noop' }
    if (resolution.kind === 'blocked') return { kind: 'blocked', reasonKey: resolution.reasonKey }
    if (resolution.kind === 'tag') {
      const { add, remove } = resolution
      kanban$.movingThread.set(threadId)
      try {
        await setThreadTags(threadId, add ? [add] : [], remove ? [remove] : [])
        return { kind: 'tagged', reload: [source, target] }
      } catch (error) {
        return { kind: 'failed', error, messageKey: KANBAN_MOVE_MESSAGES.failed, reload: [source, target] }
      } finally {
        kanban$.movingThread.set('')
      }
    }
    const origin = resolution.origin
    // The account's own column may also be on the board; it shows the same
    // mailbox the thread just left, so it needs the reload too.
    const reloadAll = [source, target, origin]
    if (resolution.kind === 'copy') {
      // Nothing optimistic: the copy is a new thread the target column only
      // learns the id of from its reload, and the source keeps its card.
      kanban$.movingThread.set(threadId)
      try {
        const result = await invoke<{ copied?: number }>('mail.copy', {
          thread_id: threadId,
          target_account_id: target.accountId,
          target_folder_id: target.folderId,
        })
        if (typeof result?.copied === 'number' && result.copied <= 0) {
          throw new Error(t(KANBAN_MOVE_MESSAGES.noMatchingMessages))
        }
        rememberThreadTransfer({
          action: 'copy',
          sourceAccountId: origin.accountId,
          targetAccountId: target.accountId,
          targetFolderId: target.folderId,
        })
        return { kind: 'copied', reload: [target] }
      } catch (error) {
        return { kind: 'failed', error, messageKey: 'mail.toast.copyFailed', reload: [target] }
      } finally {
        kanban$.movingThread.set('')
      }
    }
    const showMoved = () => {
      if (!movedThread) return
      kanban$.threads[sourceKey].set(
        (kanban$.threads[sourceKey].peek() ?? []).filter((thread) => thread.thread_id !== threadId),
      )
      kanban$.threads[targetKey].set([
        {
          ...movedThread,
          account_id: target.accountId,
          folder_id: target.folderId,
        },
        ...(kanban$.threads[targetKey].peek() ?? []).filter((thread) => thread.thread_id !== threadId),
      ])
    }
    const rollback = () => {
      kanban$.threads[sourceKey].set(sourceBefore)
      kanban$.threads[targetKey].set(targetBefore)
    }
    // Feed↔mail mismatches were already refused above, so both flags agreeing is
    // the only way either is true here.
    if (isRSSAccount(origin.accountId, accounts) && isRSSAccount(target.accountId, accounts)) {
      kanban$.movingThread.set(threadId)
      try {
        showMoved()
        // The drop files the feed in the column's folder (the Inbox column's,
        // none), in its own account or the one it moves to, in one write.
        const folder = target.folderId.toLowerCase() === 'inbox' ? '' : target.folderId
        await moveFeed(threadId, target.accountId, { quiet: true, folder })
        // The feed leaves one folder's list and All card for another's, which
        // may be a column of either account: every one of both is read again.
        const accountColumns = getKanbanColumns(kanban$.activeBoardId.peek()).filter(
          (column) => column.accountId === origin.accountId || column.accountId === target.accountId,
        )
        return { kind: 'moved', reload: [...reloadAll, ...accountColumns] }
      } catch (error) {
        rollback()
        // Reloaded: a starred column shows a feed as one card per item.
        return { kind: 'failed', error, messageKey: 'feeds.toast.failedToMove', reload: [source, target] }
      } finally {
        kanban$.movingThread.set('')
      }
    }

    kanban$.movingThread.set(threadId)
    try {
      // First, while the thread id still names it: the move gives it a new one.
      if (resolution.removeTag) await setThreadTags(threadId, [], [resolution.removeTag])
      showMoved()
      const result = await invoke<{ moved?: number }>('mail.move', {
        thread_id: threadId,
        target_account_id: target.accountId,
        target_folder_id: target.folderId,
      })
      if (typeof result?.moved === 'number' && result.moved <= 0) {
        throw new Error(t(KANBAN_MOVE_MESSAGES.noMatchingMessages))
      }
      rememberThreadTransfer({
        action: 'move',
        sourceAccountId: origin.accountId,
        targetAccountId: target.accountId,
        targetFolderId: target.folderId,
      })
      return { kind: 'moved', reload: reloadAll }
    } catch (error) {
      // A drop that failed changes nothing, tag included.
      if (resolution.removeTag) await setThreadTags(threadId, [resolution.removeTag], []).catch(() => undefined)
      rollback()
      return { kind: 'failed', error, messageKey: KANBAN_MOVE_MESSAGES.failed, reload: reloadAll }
    } finally {
      kanban$.movingThread.set('')
    }
  }

  async function moveThread(threadId: string, source: KanbanColumn, target: KanbanColumn, copy = false) {
    const outcome = await transferThread(threadId, source, target, copy)
    if (outcome.kind === 'noop') return
    if (outcome.kind === 'blocked') {
      showToast(t(outcome.reasonKey), 'error')
      return
    }
    if (outcome.kind === 'failed') {
      showToast(mailTransferError(outcome.error, t(outcome.messageKey)), 'error')
    } else if (outcome.kind === 'copied') {
      showToast(t('mail.toast.threadCopied'))
    } else if (outcome.kind === 'moved') {
      showToast(t(isRSSAccount(target.accountId, accounts) ? 'feeds.toast.feedMoved' : KANBAN_MOVE_MESSAGES.moved))
    }
    await reloadColumns(outcome.reload)
  }

  // Several cards of one column dropped at once, one at a time as the bulk
  // bar's move does. Each card resolves on its own, so a drop that suits only
  // some of them moves those and reports the rest; the first failure stops it.
  async function moveThreads(cards: Message[], source: KanbanColumn, target: KanbanColumn, copy = false) {
    const inFlight = inFlightRef.current
    const unique = [...new Map(cards.map((card) => [card.thread_id, card])).values()].filter(
      (card) => !inFlight.has(card.thread_id),
    )
    unique.forEach((card) => inFlight.add(card.thread_id))
    try {
      if (unique.length === 1) await moveThread(unique[0].thread_id, source, target, copy)
      else if (unique.length > 1) await transferThreads(unique, source, target, copy)
    } finally {
      unique.forEach((card) => inFlight.delete(card.thread_id))
    }
  }

  async function transferThreads(unique: Message[], source: KanbanColumn, target: KanbanColumn, copy: boolean) {
    const sourceKey = kanbanColumnKey(source)
    const targetKey = kanbanColumnKey(target)
    const kinds = new Map(
      unique.map((card) => [card.thread_id, resolveKanbanMove(source, target, card, accounts, copy).kind]),
    )
    const acting = new Set(
      unique.map((card) => card.thread_id).filter((id) => kinds.get(id) !== 'noop' && kinds.get(id) !== 'blocked'),
    )
    // Every card the drop moves goes over at once, rather than each as its turn
    // in the batch comes; transferThread's own optimistic step then finds it
    // already there.
    const leaving = unique.filter((card) => kinds.get(card.thread_id) === 'move')
    const leavingIds = new Set(leaving.map((card) => card.thread_id))
    if (leaving.length) {
      const notLeaving = (thread: Message) => !leavingIds.has(thread.thread_id)
      kanban$.threads[sourceKey].set((kanban$.threads[sourceKey].peek() ?? []).filter(notLeaving))
      kanban$.threads[targetKey].set([
        ...leaving.map((card) => ({ ...card, account_id: target.accountId, folder_id: target.folderId })),
        ...(kanban$.threads[targetKey].peek() ?? []).filter(notLeaving),
      ])
    }
    // The cards the drop acts on leave the selection now, so the column is out
    // of selection mode as they go; cards turned away stay selected. A failure
    // brings its cards back unselected, as the bulk bar's move does.
    const groupKey = `kanban:${kanbanBoardColumnKey(boardId, source)}`
    const taken = selectedBulkItems().filter((item) => item.groupKey === groupKey && acting.has(item.threadId))
    if (taken.length) deselectBulkThreads(taken)

    const reload: KanbanColumn[] = []
    const done: string[] = []
    const blocked: string[] = []
    let copied = 0
    let tagged = 0
    let failure: Extract<KanbanTransfer, { kind: 'failed' }> | undefined
    for (const card of unique) {
      const id = card.thread_id
      const outcome = await transferThread(id, source, target, copy, card)
      if (outcome.kind === 'noop') continue
      if (outcome.kind === 'blocked') {
        blocked.push(outcome.reasonKey)
        continue
      }
      reload.push(...outcome.reload)
      if (outcome.kind === 'failed') {
        failure = outcome
        break
      }
      // Feeds have no copies: a copy drag still moves them.
      if (outcome.kind === 'copied') copied++
      if (outcome.kind === 'tagged') tagged++
      done.push(id)
    }
    if (failure) {
      // The cards not yet moved go back; the reload below settles the rest.
      const undone = (id: string) => !done.includes(id)
      const back = leaving.filter((card) => undone(card.thread_id))
      if (back.length) {
        const backIds = new Set(back.map((card) => card.thread_id))
        kanban$.threads[targetKey].set(
          (kanban$.threads[targetKey].peek() ?? []).filter((thread) => !backIds.has(thread.thread_id)),
        )
        kanban$.threads[sourceKey].set([
          ...back,
          ...(kanban$.threads[sourceKey].peek() ?? []).filter((thread) => !backIds.has(thread.thread_id)),
        ])
      }
      const message = mailTransferError(failure.error, t(failure.messageKey))
      showToast(
        done.length
          ? `${message} ${t('mail.transferError.bulkProgress', { completed: done.length, total: acting.size })}`
          : message,
        'error',
      )
    } else if (done.length) {
      // A tag drop says nothing, as one card's doesn't: the card shows the tag.
      const moved = done.length - copied - tagged
      const summary = [
        copied ? t('mail.toast.copiedCount', { count: copied }) : '',
        moved ? t('mail.toast.movedCount', { count: moved }) : '',
        blocked.length ? t('kanban.drop.skipped', { count: blocked.length }) : '',
      ].filter(Boolean)
      if (summary.length) showToast(summary.join(' · '))
    } else if (blocked.length) {
      showToast(t(blocked[0]), 'error')
    }
    await reloadColumns(reload)
  }

  function handleDragStart(event: DragStartEvent) {
    const data = event.active.data.current
    if (data?.type !== 'thread') {
      setDragPreview(null)
      return
    }
    const source = data.source as KanbanColumn | undefined
    const threadId = String(data.threadId ?? event.active.id)
    if (!source) {
      setDragPreview(null)
      return
    }
    const sourceKey = kanbanColumnKey(source)
    const columnThreads = kanban$.threads[sourceKey].peek() ?? []
    const thread = columnThreads.find((item) => item.thread_id === threadId)
    // Only the cards the column shows, as KanbanBoardColumn filters them: a
    // selected card a filter has since hidden isn't seen going.
    const shown = filterThreads(
      columnThreads,
      kanban$.filters[sourceKey].peek() ?? kanban$.globalFilter.peek(),
      undefined,
      mail$.readThreads.peek(),
      kanban$.attachmentsOnly[sourceKey].peek() ?? kanban$.globalAttachmentsOnly.peek(),
    )
    // A selected card carries the selection with it, which lives in one column;
    // an unselected one goes alone and leaves the selection as it is.
    const groupKey = `kanban:${kanbanBoardColumnKey(boardId, source)}`
    const selectedIds = new Set(
      data.selected
        ? selectedBulkItems()
            .filter((item) => item.groupKey === groupKey)
            .map((item) => item.threadId)
        : [],
    )
    selectedIds.delete(threadId)
    // A thread can show as several cards (starred feed items): carry it once.
    const others = new Map(
      shown.filter((item) => selectedIds.has(item.thread_id)).map((item) => [item.thread_id, item] as const),
    )
    const threads = thread ? [thread, ...others.values()] : []
    carriedRef.current = threads
    kanban$.carrying.set(threads.length > 1 ? kanbanBoardColumnKey(boardId, source) : '')
    setDragPreview(thread ? { thread, column: source, threads } : null)
    const activator = event.activatorEvent as Partial<MouseEvent> | null
    setCopy(
      isKanbanCopyModifier({
        ctrlKey: !!activator?.ctrlKey,
        altKey: !!activator?.altKey,
      }),
    )
  }

  function cancelDrag() {
    setDragPreview(null)
    setCopy(false)
    kanban$.carrying.set('')
    carriedRef.current = []
  }

  function handleDragEnd(event: DragEndEvent) {
    const copy = copyDragRef.current
    const carried = carriedRef.current
    cancelDrag()
    const activeData = event.active.data.current
    const overData = event.over?.data.current

    // Reordering a column: move the dragged column into the over column's slot.
    if (activeData?.type === 'column') {
      const active = activeData.column as KanbanColumn
      const over = overData?.column as KanbanColumn | undefined
      if (over && kanbanColumnKey(over) !== kanbanColumnKey(active)) {
        reorderKanbanColumn(boardId, active, over)
      }
      return
    }

    // Otherwise it's a thread being moved between columns.
    const source = activeData?.source as KanbanColumn | undefined
    const target = overData?.column as KanbanColumn | undefined
    if (!source || !target) return
    // Starred feed cards drag under their message id, so take the thread id from
    // the payload the card set rather than from the draggable's id.
    if (carried.length) void moveThreads(carried, source, target, copy)
    else void moveThread(String(activeData?.threadId ?? event.active.id), source, target, copy)
  }

  return {
    dragPreview,
    copyDrag,
    cancelDrag,
    moveThread,
    moveThreads,
    handleDragStart,
    handleDragEnd,
  }
}
