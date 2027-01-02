import { useCallback, useEffect, useLayoutEffect, useRef, useState, type MouseEvent } from 'react'
import { useValue } from '@legendapp/state/react'
import {
  Archive,
  Bell,
  BellOff,
  ExternalLink,
  SquareDashedMousePointer,
  ChevronRight,
  Download,
  FolderInput,
  Mail,
  MailOpen,
  MessageSquare,
  Pencil,
  ShieldAlert,
  Star,
  Trash2,
} from 'lucide-react'
import { openThreadWindow } from '../../lib/threadWindow'
import { useTranslation } from '../../lib/i18n'
import { accountFolderForRole } from '../../lib/unifiedFolders'
import { moveFeed, openFeedEdit } from '../../states/feeds'
import { FolderMenuTree } from '../menu/FolderMenuTree'
import { settings$ } from '../../states/settings'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { MenuItem } from '../menu/MenuItem'
import { AddMailToTasksMenu } from '../tasks/AddMailToTasksMenu'
import { markThreadRead, markThreadUnread, starThread } from '../../states/mailFlags'
import { mail$ } from '../../states/mail'
import { setThreadMuted, threadMuted } from '../../states/mailMute'
import { deletesForever, ensureAccountFolders, isDraftFolder } from '../../states/mailFolders'
import { archiveThread, deleteThread, moveThreadToFolder } from '../../states/mailMoves'
import { exportThreadsAsEml } from '../../states/emlExport'
import { accounts$, isLocalAccountId } from '../../states/accounts'
import { isAllFeedsThreadId, isRssAccount } from '../../lib/threadActions'
import type { Account, Folder, Message } from '../../types'
import { targetWithin, useDismissOnOutside } from '../menu/useDismissOnOutside'
import { MessageContextMenu } from '../chat/MessageContextMenu'
import { AccountFolderItem, FolderListStatus, ThreadMoveCopyItems, flyoutClass } from './ThreadMoveCopyItems'
import { ThreadTagItem } from './ThreadTagItem'

export type ThreadMenuState =
  | {
      kind: 'feed'
      x: number
      y: number
      threadId: string
      accountId: string
      subject: string
      name: string
      url?: string
      unread: boolean
      message: Message
      // In the kanban view the controller is shared across columns; this marks
      // which column opened the menu so only that column renders it.
      ownerKey?: string
    }
  | {
      kind: 'mail'
      x: number
      y: number
      threadId: string
      subject: string
      accountId: string
      folderId: string
      unread: boolean
      starred: boolean
      ownerKey?: string
    }

export type ThreadContextAction =
  'mark-read' | 'mark-unread' | 'star' | 'unstar' | 'archive' | 'move' | 'copy' | 'delete' | 'open-tab' | 'edit-feed'

export type ThreadContextMenuController = {
  menu: ThreadMenuState | null
  close: () => void
  isOpen: (thread: Message, ownerKey?: string) => boolean
  // `ownerKey` scopes the menu to a single kanban column when the controller is
  // shared across columns; omit it in single-list views (e.g. the chat view).
  open: (event: MouseEvent, thread: Message, ownerKey?: string) => void
}

export type ThreadContextActionDetail = {
  targetAccountId?: string
  targetFolderId?: string
}

function isRssThread(thread: Message, accounts: Account[]) {
  const threadAccount = accounts.find((acc) => acc.id === thread.account_id)
  return threadAccount?.provider === 'rss' || threadAccount?.auth_type === 'rss' || thread.account_id.startsWith('rss-')
}

// Manages the open/close state of a thread's right-click menu and resolves the
// clicked thread into either a feed or mail menu. Auto-closes on outside click,
// scroll (outside the menu) and resize.
export function useThreadContextMenu(accounts: Account[]): ThreadContextMenuController {
  const [menu, setMenu] = useState<ThreadMenuState | null>(null)
  // open/close keep their identity across renders, so memoized rows (kanban
  // cards) handed them don't all re-render whenever the menu opens or closes.
  const accountsRef = useRef(accounts)
  accountsRef.current = accounts
  const close = useCallback(() => setMenu(null), [])
  const open = useCallback((event: MouseEvent, thread: Message, ownerKey?: string) => {
    event.preventDefault()
    if (isRssThread(thread, accountsRef.current)) {
      setMenu({
        kind: 'feed',
        x: event.clientX,
        y: event.clientY,
        threadId: thread.thread_id,
        accountId: thread.account_id,
        subject: thread.subject || '(no subject)',
        name: thread.from_name || thread.subject || 'this feed',
        url: thread.feed_url,
        unread: thread.unread,
        message: thread,
        ownerKey,
      })
      return
    }

    setMenu({
      kind: 'mail',
      x: event.clientX,
      y: event.clientY,
      threadId: thread.thread_id,
      subject: thread.subject || '(no subject)',
      accountId: thread.account_id,
      folderId: thread.folder_id,
      unread: thread.unread,
      starred: thread.starred,
      ownerKey,
    })
  }, [])

  useDismissOnOutside(menu !== null, (target) => targetWithin(target, '[data-thread-context-menu]'), close)

  return {
    menu,
    close,
    isOpen: (thread, ownerKey) =>
      menu !== null &&
      menu.ownerKey === ownerKey &&
      menu.accountId === thread.account_id &&
      (menu.kind === 'feed' ? menu.message.id === thread.id : menu.threadId === thread.thread_id),
    open,
  }
}

export function ThreadContextMenu({
  controller,
  onAfterAction,
  onMove,
  onOpenThread,
  onSelectThread,
}: {
  controller: ThreadContextMenuController
  onAfterAction?: (
    action: ThreadContextAction,
    threadId: string,
    detail?: ThreadContextActionDetail,
  ) => void | Promise<void>
  // When provided, the "Move to…" action delegates the whole move to the caller
  // (e.g. the kanban view's optimistic move-and-revert) instead of running the
  // default backend move + onAfterAction reload.
  onMove?: (threadId: string, targetAccountId: string, targetFolderId: string) => void
  // Required so every view that mounts the menu wires up "Open in new tab" — the
  // item renders whenever conversation tabs are on, so a missing handler would
  // be a dead button.
  onOpenThread: (threadId: string) => void
  onSelectThread?: (threadId: string) => void
}) {
  const { t } = useTranslation()
  const { menu, close } = controller
  const accounts = useValue(accounts$)
  const junkFolderId = useValue(() => {
    if (menu?.kind !== 'mail' || isLocalAccountId(menu.accountId)) return
    const folders = mail$.foldersByAccount[menu.accountId].get()
    return folders?.find((folder) => folder.special_use === 'junk')?.id ?? accountFolderForRole(folders, 'junk')
  })
  const rssAccounts = accounts.filter((account) => isRssAccount(account, account.id))
  // The feed menu's "Move to" flyout; a mail thread's is ThreadMoveCopyItems'.
  const [moveOpen, setMoveOpen] = useState(false)
  const moveAnchorRef = useRef<HTMLDivElement | null>(null)
  const [moveFlyoutPosition, setMoveFlyoutPosition] = useState<{ x: number; y: number } | null>(null)
  // The RSS account whose folders the feed flyout has open, with several.
  const [moveAccountId, setMoveAccountId] = useState<string | null>(null)
  const foldersByAccount = useValue(mail$.foldersByAccount)
  const feedMenu = menu?.kind === 'feed'
  const tasksEnabled = useValue(settings$.tasksEnabled)
  const muted = useValue(() => menu?.kind === 'mail' && threadMuted(menu.threadId))
  // With conversation tabs off a conversation opens in Current, as a click does.
  const conversationTabs = useValue(settings$.conversationTabs)

  // Reset the flyout each time the menu (re)opens.
  useEffect(() => {
    setMoveOpen(false)
    setMoveAccountId(null)
  }, [menu?.threadId])

  // The feed flyout lists each RSS account's folders, and whether "Move to"
  // shows at all depends on them: read them as soon as a feed's menu opens.
  const feedMenuThreadId = feedMenu ? menu.threadId : ''
  useEffect(() => {
    if (!feedMenuThreadId) return
    for (const account of rssAccounts) void ensureAccountFolders(account.id, { refreshIfBootstrapOnly: true })
  }, [feedMenuThreadId])

  useLayoutEffect(() => {
    if (!moveOpen) {
      setMoveFlyoutPosition(null)
      return
    }

    const anchor = moveAnchorRef.current
    if (!anchor) return

    const gap = 4
    const flyoutWidth = 230
    const rect = anchor.getBoundingClientRect()
    const x = rect.right + gap + flyoutWidth > window.innerWidth ? rect.left - flyoutWidth - gap : rect.right + gap
    const y = rect.top

    setMoveFlyoutPosition((current) => {
      if (current?.x === x && current.y === y) return current
      return { x, y }
    })
  }, [moveOpen])

  if (!menu) return null

  const after = async (action: ThreadContextAction, threadId: string, detail?: ThreadContextActionDetail) => {
    await onAfterAction?.(action, threadId, detail)
  }

  if (menu.kind === 'feed') {
    // Starred RSS results are individual articles: their id includes the item
    // key while threadId identifies the whole subscription. Keep article
    // actions item-scoped instead of offering feed edit/move/read operations.
    if (menu.message.id !== menu.threadId) {
      return <MessageContextMenu state={{ x: menu.x, y: menu.y, message: menu.message }} isRSS onClose={close} />
    }
    // The "All" card is no feed of its own: nothing to edit or move.
    const allFeeds = isAllFeedsThreadId(menu.threadId)
    // Like a mail thread's, its own account first, then the others.
    // The folder the feed is in stays listed, just not pickable.
    const currentFolder = menu.message.folder_id || 'inbox'
    const excludedFolders = (accountId: string) => (accountId === menu.accountId ? [currentFolder] : [])
    // Its own account is offered only while it has another folder to go to (or
    // its folders are still to be read); every other account has its All feeds.
    const ownAccountHasTarget = () => {
      const folders = foldersByAccount[menu.accountId] ?? []
      return folders.length === 0 || folders.some((folder) => folder.id !== currentFolder)
    }
    const targetAccounts = allFeeds
      ? []
      : [
          ...rssAccounts.filter((account) => account.id === menu.accountId && ownAccountHasTarget()),
          ...rssAccounts.filter((account) => account.id !== menu.accountId),
        ]
    // Only the feed's own folders go without their account's name: picking one
    // of another account's must say it moves the feed there.
    const inlineAccount =
      targetAccounts.length === 1 && targetAccounts[0].id === menu.accountId ? targetAccounts[0] : undefined
    const moveFeedTo = (targetAccountId: string, folder: Folder) => {
      const threadId = menu.threadId
      close()
      // The Inbox ("All feeds") files the feed in no folder.
      const filed = folder.role === 'inbox' ? '' : folder.id
      void moveFeed(threadId, targetAccountId, { folder: filed }).then(() =>
        after('move', threadId, { targetAccountId, targetFolderId: folder.id }),
      )
    }
    return (
      <FloatingContextMenu
        x={menu.x}
        y={menu.y}
        className="fixed z-50 min-w-[160px] shadow-xl"
        dataAttribute="data-thread-context-menu"
        onClick={(event) => event.stopPropagation()}
        onContextMenu={(event) => event.preventDefault()}
      >
        {conversationTabs && (
          <MenuItem
            icon={<MessageSquare size={13} className="text-secondary" />}
            label={t('threads.actions.openInNewTab')}
            onClick={() => {
              const threadId = menu.threadId
              close()
              onOpenThread(threadId)
              void after('open-tab', threadId)
            }}
          />
        )}
        <MenuItem
          icon={<ExternalLink size={13} className="text-secondary" />}
          label={t('threads.actions.openInNewWindow')}
          onClick={() => {
            const threadId = menu.threadId
            const reference = menu.message
            close()
            void openThreadWindow(threadId, reference)
          }}
        />
        <MenuItem
          icon={
            menu.unread ? (
              <MailOpen size={13} className="text-secondary" />
            ) : (
              <Mail size={13} className="text-secondary" />
            )
          }
          label={menu.unread ? t('threads.actions.markAsRead') : t('threads.actions.markAsUnread')}
          onClick={() => {
            const action = menu.unread ? 'mark-read' : 'mark-unread'
            const work = menu.unread ? markThreadRead(menu.threadId) : markThreadUnread(menu.threadId)
            const threadId = menu.threadId
            close()
            void work.then(() => after(action, threadId))
          }}
        />
        {!allFeeds && (
          <MenuItem
            icon={<Pencil size={13} className="text-secondary" />}
            label={t('buttons.edit')}
            onClick={() => {
              openFeedEdit({
                threadId: menu.threadId,
                name: menu.name,
                title: menu.message.from_name ?? '',
                url: menu.url,
                folder: menu.message.folder_id === 'inbox' ? '' : (menu.message.folder_id ?? ''),
              })
              close()
              void after('edit-feed', menu.threadId)
            }}
          />
        )}
        {targetAccounts.length > 0 && (
          <div
            ref={moveAnchorRef}
            onMouseEnter={() => setMoveOpen(true)}
            onMouseLeave={() => {
              setMoveOpen(false)
              setMoveAccountId(null)
            }}
          >
            <MenuItem
              icon={<FolderInput size={13} className="text-secondary" />}
              label={t('threads.actions.moveTo')}
              submenuOpen={moveOpen}
              trailing={<ChevronRight size={13} className="text-secondary" />}
              onClick={() => setMoveOpen((open) => !open)}
            />
            {moveOpen && moveFlyoutPosition && (
              <FloatingContextMenu
                x={moveFlyoutPosition.x}
                y={moveFlyoutPosition.y}
                className={`${flyoutClass} min-w-[230px]`}
                dataAttribute="data-thread-context-menu"
              >
                {inlineAccount ? (
                  <>
                    {(foldersByAccount[inlineAccount.id] ?? []).length === 0 && <FolderListStatus loading />}
                    <FolderMenuTree
                      folders={foldersByAccount[inlineAccount.id] ?? []}
                      excludedFolderIds={excludedFolders(inlineAccount.id)}
                      feeds
                      onPick={(folder) => moveFeedTo(inlineAccount.id, folder)}
                    />
                  </>
                ) : (
                  targetAccounts.map((account) => (
                    <AccountFolderItem
                      key={account.id}
                      account={account}
                      folders={foldersByAccount[account.id] ?? []}
                      excludedFolderIds={excludedFolders(account.id)}
                      loading={(foldersByAccount[account.id] ?? []).length === 0}
                      open={moveAccountId === account.id}
                      setOpen={(open) =>
                        setMoveAccountId((current) => (open ? account.id : current === account.id ? null : current))
                      }
                      feeds
                      onPick={(folder) => moveFeedTo(account.id, folder)}
                    />
                  ))
                )}
              </FloatingContextMenu>
            )}
          </div>
        )}
      </FloatingContextMenu>
    )
  }

  const inTrash = deletesForever(menu.accountId, menu.folderId)
  const inDrafts = isDraftFolder(menu.folderId, menu.accountId)

  return (
    <FloatingContextMenu
      x={menu.x}
      y={menu.y}
      className="fixed z-50 min-w-[190px] shadow-xl"
      dataAttribute="data-thread-context-menu"
      onClick={(event) => event.stopPropagation()}
      onContextMenu={(event) => event.preventDefault()}
    >
      <MenuItem
        icon={
          menu.unread ? (
            <MailOpen size={13} className="text-secondary" />
          ) : (
            <Mail size={13} className="text-secondary" />
          )
        }
        label={menu.unread ? t('threads.actions.markAsRead') : t('threads.actions.markAsUnread')}
        onClick={() => {
          const action = menu.unread ? 'mark-read' : 'mark-unread'
          const work = menu.unread ? markThreadRead(menu.threadId) : markThreadUnread(menu.threadId)
          const threadId = menu.threadId
          close()
          void work.then(() => after(action, threadId))
        }}
      />
      <MenuItem
        icon={<Star size={13} className={menu.starred ? 'fill-amber-500 text-amber-500' : 'text-secondary'} />}
        label={menu.starred ? t('chat.unstar') : t('chat.star')}
        onClick={() => {
          const action = menu.starred ? 'unstar' : 'star'
          const starred = !menu.starred
          const threadId = menu.threadId
          close()
          void starThread(threadId, starred).then(() => after(action, threadId))
        }}
      />
      {tasksEnabled && (
        <AddMailToTasksMenu
          key={menu.threadId}
          title={menu.subject}
          account={menu.accountId}
          threadId={menu.threadId}
          onAdded={close}
        />
      )}
      <ThreadTagItem key={menu.threadId} threadIds={[menu.threadId]} close={close} />
      {!isLocalAccountId(menu.accountId) && (
        <MenuItem
          icon={
            muted ? <Bell size={13} className="text-secondary" /> : <BellOff size={13} className="text-secondary" />
          }
          label={t(muted ? 'chats.unmute' : 'chats.mute')}
          onClick={() => {
            const { threadId } = menu
            close()
            void setThreadMuted(threadId, !muted)
          }}
        />
      )}
      <div className="my-1 border-t border-border" />
      {conversationTabs && (
        <MenuItem
          icon={<MessageSquare size={13} className="text-secondary" />}
          label={t('threads.actions.openInNewTab')}
          onClick={() => {
            const threadId = menu.threadId
            close()
            onOpenThread(threadId)
            void after('open-tab', threadId)
          }}
        />
      )}
      <MenuItem
        icon={<ExternalLink size={13} className="text-secondary" />}
        label={t('threads.actions.openInNewWindow')}
        onClick={() => {
          const threadId = menu.threadId
          close()
          void openThreadWindow(threadId)
        }}
      />
      {onSelectThread && (
        <MenuItem
          icon={<SquareDashedMousePointer size={13} className="text-secondary" />}
          label={t('buttons.select', { defaultValue: 'Select' })}
          onClick={() => {
            const threadId = menu.threadId
            close()
            onSelectThread(threadId)
          }}
        />
      )}
      <div className="my-1 border-t border-border" />
      <MenuItem
        icon={<Download size={13} className="text-secondary" />}
        label={t('chat.actions.saveAsEml')}
        onClick={() => {
          const { threadId, folderId, subject } = menu
          close()
          void exportThreadsAsEml([{ threadId, folderId }], subject)
        }}
      />
      {!isLocalAccountId(menu.accountId) && (
        <MenuItem
          icon={<Archive size={13} className="text-secondary" />}
          label={t('threads.actions.archiveThread')}
          onClick={() => {
            const threadId = menu.threadId
            close()
            void archiveThread(threadId).then(() => after('archive', threadId))
          }}
        />
      )}
      {junkFolderId && junkFolderId !== menu.folderId && !inDrafts && (
        <MenuItem
          icon={<ShieldAlert size={13} className="text-secondary" />}
          label={t('threads.actions.markAsSpam')}
          onClick={() => {
            const { accountId, threadId } = menu
            close()
            void moveThreadToFolder(threadId, junkFolderId).then((moved) => {
              if (moved) return after('move', threadId, { targetAccountId: accountId, targetFolderId: junkFolderId })
            })
          }}
        />
      )}
      <ThreadMoveCopyItems
        threadId={menu.threadId}
        accountId={menu.accountId}
        folderId={menu.folderId}
        close={close}
        onMove={onMove}
        onMoved={(targetAccountId, targetFolderId) => after('move', menu.threadId, { targetAccountId, targetFolderId })}
        onCopied={(targetAccountId, targetFolderId) =>
          after('copy', menu.threadId, { targetAccountId, targetFolderId })
        }
      />
      <div className="my-1 border-t border-border" />
      <MenuItem
        danger
        icon={<Trash2 size={13} />}
        label={
          inTrash
            ? t('threads.actions.deleteForever')
            : inDrafts
              ? t('threads.actions.discardDraft')
              : t('threads.actions.moveToTrash')
        }
        onClick={() => {
          const threadId = menu.threadId
          close()
          void deleteThread(threadId, { permanent: inTrash }).then(() => after('delete', threadId))
        }}
      />
    </FloatingContextMenu>
  )
}
