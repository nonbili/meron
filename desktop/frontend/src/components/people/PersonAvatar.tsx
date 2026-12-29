import type { Account } from '../../types'
import { AccountAvatar } from '../avatar/AccountAvatar'
import { Avatar } from '../avatar/Avatar'

/** Someone's picture, with the account's in its corner if one is given. */
export function PersonAvatar({
  person,
  account,
  size,
}: {
  person: { name: string; addr: string }
  account?: Account
  size: number
}) {
  return (
    <span className="relative shrink-0">
      <Avatar name={person.name || person.addr} email={person.addr} size={size} />
      {account && (
        <span className="absolute -bottom-1 -left-1 overflow-hidden rounded-full ring-2 ring-chats">
          <AccountAvatar
            accountId={account.id}
            name={account.display_name || account.email}
            src={account.avatar_url}
            size={size < 36 ? 12 : 16}
          />
        </span>
      )}
    </span>
  )
}
