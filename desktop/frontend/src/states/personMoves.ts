import { batch } from '@legendapp/state'
import type { Correspondent } from '../generated/protocol'
import { invoke } from '../lib/bridge'
import { t } from '../lib/i18n'
import { mailTransferError } from '../lib/mailTransferErrors'
import { viewFoldersOf } from './customViews'
import { loadThreads } from './mail'
import { afterPendingInboxReads, reloadBoardColumns } from './mailFlags'
import { applyMutationFolderUnreads, refreshAccountFoldersCache, type MutationResult } from './mailFolders'
import { closePerson, countPeopleUnread, hidePerson, people$, person$, personKey, personPaneShown } from './people'
import { confirmAction, showToast, showUndoToast, ui$ } from './ui'

/** Where someone's mail goes, by the role of the folder. */
export type PersonTarget = 'archive' | 'junk' | 'trash'

type Move = { account_id: string; folder_id: string; target_folder_id?: string | null; target_uids?: number[] | null }
type MoveResult = MutationResult & { moved?: number; moves?: Move[]; failures?: Array<{ message: string }> }

/** Show what the core has of mail that moved in these accounts. */
async function reload(viewAccount: string, accounts: string[]) {
  await Promise.all(accounts.map((accountId) => refreshAccountFoldersCache(accountId, false)))
  reloadBoardColumns((column) => column.accountId === 'unified' || accounts.includes(column.accountId))
  await loadThreads(false)
  if (ui$.selectedAccount.peek() !== viewAccount) await countPeopleUnread(viewAccount)
}

/** Archive, report as spam or move to Trash the mail with someone that is in
 *  the folders of the smart folder `viewAccount`. That takes them out of its
 *  list, until they write again. */
export async function movePerson(viewAccount: string, person: Correspondent, target: PersonTarget) {
  // Usually it is the one message of a stranger, which can be undone.
  if (target !== 'archive' && person.placed > 1) {
    const label = t(target === 'junk' ? 'threads.actions.markAsSpam' : 'threads.actions.moveToTrash')
    const confirmed = await confirmAction({
      title: label,
      message: t('people.moveConfirm', { name: person.name || person.addr, count: person.placed }),
      confirmLabel: label,
      tone: 'danger',
    })
    if (!confirmed) return
  }
  const accounts = [...new Set(viewFoldersOf(viewAccount).map((folder) => folder.accountId))]
  const row = personKey(person)
  const show = hidePerson(viewAccount, person)
  batch(() => {
    const open = person$.account.peek() === viewAccount ? person$.open.peek() : null
    if (open && personKey(open) === row) {
      if (personPaneShown()) ui$.mobilePane.set('threads')
      closePerson()
    }
    if (!people$.key.peek().startsWith(`${viewAccount}\n`)) return
    const listed = people$.list.peek().find((item) => personKey(item) === row)
    if (!listed) return
    people$.list.set(people$.list.peek().filter((item) => item !== listed))
    people$.unread[viewAccount].set(Math.max(0, (people$.unread[viewAccount].peek() ?? 0) - listed.unread))
  })
  // A mark on its way names the messages by where they are now.
  await afterPendingInboxReads(accounts, async () => {
    try {
      const result = await invoke<MoveResult>('mail.movePerson', {
        account_id: viewAccount,
        addr: person.addr,
        only_account: person.account_id,
        target_role: target,
        // Mail that came in since hasn't been seen, nor asked about.
        placed_key: person.placed_key,
      })
      // Those of the accounts that didn't fail.
      applyMutationFolderUnreads(result)
      const moves = result.moves ?? []
      const failure = result.failures?.length
        ? mailTransferError(
            new Error(result.failures.map((failed) => failed.message).join('; ')),
            t('mail.toast.moveFailed'),
          )
        : ''
      if (moves.length) {
        // Of several accounts, some can have failed.
        const moved = [t('common.movedTo', { place: t(`folders.roles.${target}`) }), failure].filter(Boolean).join('. ')
        // Only where every copy is known can all of it go back.
        if (moves.every((move) => move.target_folder_id && move.target_uids?.length))
          showUndoToast(moved, () => void moveBack(viewAccount, accounts, moves))
        else showToast(moved, failure ? 'error' : undefined)
      } else if (failure) showToast(failure, 'error')
      else if (target === 'archive') showToast(t('mail.toast.alreadyArchived'))
    } catch (error) {
      console.error('movePerson failed:', error)
      showToast(mailTransferError(error, t('mail.toast.moveFailed')), 'error')
    } finally {
      show()
    }
    await reload(viewAccount, accounts)
  })
}

async function moveBack(viewAccount: string, accounts: string[], moves: Move[]) {
  let failure: unknown
  for (const { account_id, folder_id, target_folder_id, target_uids } of moves) {
    const uids = (target_uids ?? []).map(String)
    // One account out of reach leaves the others to go back.
    try {
      const result = await invoke<MutationResult>('mail.move', {
        thread_id: `${account_id}#${target_folder_id}#${uids[0]}`,
        target_folder_id: folder_id,
        message_ids: uids,
      })
      applyMutationFolderUnreads(result)
    } catch (error) {
      failure ??= error
    }
  }
  if (failure) showToast(mailTransferError(failure, t('mail.toast.moveFailed')), 'error')
  await reload(viewAccount, accounts)
}
