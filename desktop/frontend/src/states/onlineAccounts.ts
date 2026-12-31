import { useEffect, useState } from 'react'
import { invoke } from '../lib/bridge'
import { onMeronServer } from '../lib/gateway'
import type { MailSecurity } from '../components/dialog/accountSecurity'

type OnlineDav = { server: string; username: string }

/** An account of the desktop's own (GNOME Online Accounts), as
 * `onlineAccounts.list` gives it: what a setup form needs but the password,
 * which the bridge reads by the account's id as it connects. */
export type OnlineAccount = {
  id: string
  name: string
  provider: string
  mail?: {
    email: string
    sender_name: string
    username: string
    imap_host: string
    imap_port: number
    imap_security: MailSecurity
    smtp_host: string
    smtp_port: number
    smtp_security: MailSecurity
  }
  calendar?: OnlineDav
  contacts?: OnlineDav
}

/** The desktop's accounts; none where it keeps none, or lets no app see them. */
export function useOnlineAccounts() {
  const [accounts, setAccounts] = useState<OnlineAccount[]>([])
  useEffect(() => {
    // A Meron server connects its own accounts, not this computer's.
    if (onMeronServer()) return
    let live = true
    invoke<{ accounts?: OnlineAccount[] }>('onlineAccounts.list')
      .then((res) => live && setAccounts(res?.accounts ?? []))
      .catch(() => {})
    return () => {
      live = false
    }
  }, [])
  return accounts
}

const address = (server: string) => {
  try {
    const url = new URL(server.includes('://') ? server : `https://${server}`)
    return `${url.origin}${url.pathname.replace(/\/*$/, '/')}`
  } catch {
    return server.trim()
  }
}

const origin = (address: string) => address.replace(/^(https?:\/\/[^/]*\/).*$/, '$1')

/** Whether a calendar or contacts account is connected here already. One may
 * be by the server's bare address and the other by its DAV path; two paths on
 * a host are different services. */
export const sameDavAccount = (dav: OnlineDav, server: string, username: string) => {
  const [a, b] = [address(dav.server), address(server)]
  return (
    dav.username.trim().toLowerCase() === username.trim().toLowerCase() &&
    (a === b || a === origin(b) || b === origin(a))
  )
}
