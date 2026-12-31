import { useTranslation } from '../../lib/i18n'
import type { OnlineAccount } from '../../states/onlineAccounts'
import { Button } from '../button/Button'
import { SettingsGroup } from './AccountSettingsRows'

/** The desktop's accounts, each to fill in the setup form with. Nothing is
 * added until that form is saved. Renders nothing without any. */
export function OnlineAccountPicker({
  accounts,
  pickedId,
  disabled,
  onPick,
}: {
  accounts: OnlineAccount[]
  pickedId?: string
  disabled?: boolean
  onPick: (account: OnlineAccount) => void
}) {
  const { t } = useTranslation()
  if (accounts.length === 0) return null
  return (
    <SettingsGroup title="GNOME Online Accounts">
      {accounts.map((account) => (
        <div key={account.id} className="flex items-center gap-3 px-3.5 py-2.5">
          <span className="flex min-w-0 flex-1 flex-col">
            <span className="truncate text-xs font-semibold text-primary" title={account.name}>
              {account.name}
            </span>
            <span className="truncate text-[0.6875rem] text-secondary">{account.provider}</span>
          </span>
          <Button
            variant="secondary"
            size="sm"
            disabled={disabled || account.id === pickedId}
            aria-label={`${t('accounts.online.use')}: ${account.name}`}
            onClick={() => onPick(account)}
          >
            {t('accounts.online.use')}
          </Button>
        </div>
      ))}
    </SettingsGroup>
  )
}
