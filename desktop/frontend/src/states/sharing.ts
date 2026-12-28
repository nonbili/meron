import { invoke } from '../lib/bridge'
import { servedByGateway } from '../lib/gateway'
import { t } from '../lib/i18n'
import { openProfile } from '../lib/profileStorage'
import type { Account } from '../types'
import { accounts$ } from './accounts'
import { loadProfiles } from './profiles'
import { confirmAction, showToast } from './ui'

// Mailboxes on a Meron server shared with its other users (server/sharing.go).
// The server answers for who may do what: the app leaves out what it refuses.

export type SharedPerson = {
  id?: string
  name: string
  owner: boolean
  you: boolean
}
export type SharedInvitation = { id: string; expires: string; path?: string }
export type SharedInfo = {
  id: string
  email: string
  owner: boolean
  permanent_delete: boolean
  max_people: number
  people: SharedPerson[]
  /** Not taken up yet; only the owner sees them. */
  invitations: SharedInvitation[]
}

/** Whether the mailbox is someone else's, whose folders, aliases and servers are theirs to change. */
export function isMemberAccount(account: Account | undefined | null): boolean {
  return account?.shared?.member === true
}

export function isMemberAccountId(accountId: string | undefined | null): boolean {
  return isMemberAccount(accounts$.get().find((account) => account.id === accountId))
}

/** Whether what the user deletes there stays in Trash, which only the owner empties. */
export function keepsTrash(accountId: string | undefined | null): boolean {
  const shared = accounts$.get().find((account) => account.id === accountId)?.shared
  return shared?.member === true && !shared.permanent_delete
}

/** An invitation as a link to send: the page's own server, or the open profile's. */
export async function invitationLink(path: string): Promise<string> {
  if (servedByGateway()) return new URL(path, window.location.origin).href
  const { profiles } = await loadProfiles()
  const server = profiles.find((profile) => profile.id === openProfile())?.url
  if (!server) throw new Error('No server profile is open')
  return new URL(path, server).href
}

const INVITATION = '#join='

/** Offers the mailbox of an invitation the page was opened with (openedInvitation in server/sharing.go). */
export async function offerInvitation() {
  if (!servedByGateway() || !window.location.hash.startsWith(INVITATION)) return
  const token = window.location.hash.slice(INVITATION.length)
  // Out of the address, where a reload or a copied link would offer it again.
  history.replaceState(null, '', window.location.pathname + window.location.search)
  try {
    const offer = await invoke<{ email: string; owner: string }>('shared.invitation', { token })
    const joins = await confirmAction({
      title: t('sharing.joinTitle', { email: offer.email }),
      message: t('sharing.joinMessage', { owner: offer.owner }),
      confirmLabel: t('sharing.join'),
      cancelLabel: t('buttons.cancel'),
    })
    if (!joins) return
    // The server tells the user's pages of the new mailbox, this one too.
    await invoke('shared.join', { token })
    showToast(t('sharing.joined', { email: offer.email }), 'success')
  } catch (error) {
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateSetting'), 'error')
  }
}
