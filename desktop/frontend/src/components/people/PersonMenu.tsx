import { Archive, Copy, MailOpen, ShieldAlert, SquarePen, Trash2, Users } from 'lucide-react'
import type { Correspondent } from '../../generated/protocol'
import { useTranslation } from '../../lib/i18n'
import { formatContact } from '../../lib/contacts'
import { copyText } from '../../lib/native'
import { openComposeTab } from '../../states/compose'
import { openContact } from '../../states/contacts'
import { viewFoldersOf } from '../../states/customViews'
import { markPeopleRead } from '../../states/mailFlags'
import { movePerson, type PersonTarget } from '../../states/personMoves'
import { ui$ } from '../../states/ui'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { MenuItem } from '../menu/MenuItem'
import { MenuSection, MenuSections } from '../menu/MenuSections'

export type PersonMenuAt = { x: number; y: number; person: Correspondent }

/** The right-click menu of a person in the list. What moves mail takes theirs
 *  in the smart folder's own folders, and leaves the rest of the conversation. */
export function PersonMenu({ at: { x, y, person }, onClose }: { at: PersonMenuAt; onClose: () => void }) {
  const { t } = useTranslation()
  const { name, addr } = person
  const item = (label: string, Icon: typeof Copy, action: () => void) => (
    <MenuItem
      icon={<Icon size={13} className="text-accent" />}
      label={label}
      onClick={() => {
        onClose()
        action()
      }}
    />
  )
  const move = (target: PersonTarget) => {
    onClose()
    void movePerson(ui$.selectedAccount.peek(), person, target)
  }
  return (
    <FloatingContextMenu
      x={x}
      y={y}
      onClose={onClose}
      overlay
      overlayClassName="fixed inset-0 z-[60]"
      className="fixed z-[61] min-w-[180px] bg-header shadow-xl"
    >
      <MenuSections>
        <MenuSection>
          {person.unread > 0 &&
            item(
              t('threads.actions.markAsRead'),
              MailOpen,
              () => void markPeopleRead(ui$.selectedAccount.peek(), { person }),
            )}
        </MenuSection>
        <MenuSection>
          {item(t('composer.actions.newMessage'), SquarePen, () =>
            openComposeTab({
              accountId: person.account_id ?? viewFoldersOf(ui$.selectedAccount.peek())[0]?.accountId,
              to: formatContact(person),
            }),
          )}
          {item(t('contacts.open'), Users, () => openContact({ name, addr }))}
          {item(t('chat.copyEmailAddress'), Copy, () => void copyText(addr).catch(() => undefined))}
        </MenuSection>
        {person.placed > 0 && (
          <MenuSection>
            <MenuItem
              icon={<Archive size={13} className="text-secondary" />}
              label={t('chats.archive')}
              onClick={() => move('archive')}
            />
            <MenuItem
              icon={<ShieldAlert size={13} className="text-secondary" />}
              label={t('threads.actions.markAsSpam')}
              onClick={() => move('junk')}
            />
          </MenuSection>
        )}
        {person.placed > 0 && (
          <MenuSection>
            <MenuItem
              danger
              icon={<Trash2 size={13} />}
              label={t('threads.actions.moveToTrash')}
              onClick={() => move('trash')}
            />
          </MenuSection>
        )}
      </MenuSections>
    </FloatingContextMenu>
  )
}
