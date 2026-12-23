import { X, RefreshCw } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { chats$ } from '../../states/chats'
import { ChatSignIn } from '../chats/ChatSignIn'
import { serviceName, useChatLabels } from '../chats/labels'
import { useTranslation } from '../../lib/i18n'
import { Dialog } from './Dialog'
import { FeedSettingsFields } from './FeedSettingsFields'
import { ui$ } from '../../states/ui'
import { Field } from '../field/Field'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import logo from '../../assets/logo.png'
import { useAccountDialog, type AccountDialogController } from './useAccountDialog'
import { dialogClasses, type DialogClasses } from './accountDialogStyles'
import { AccountDialogOAuth } from './AccountDialogOAuth'
import { AccountDialogCustom } from './AccountDialogCustom'
import { AccountProviderGrid } from './AccountProviderGrid'
import { AccountProviderRail } from './AccountProviderRail'
import { setupProviders } from './providerIcons'
import { CertificateTrustPanel } from './CertificateTrustPanel'
import { SignOutButton } from './SignOutButton'

type AccountDialogProps = {
  variant?: 'dialog' | 'setup'
}

export function AccountDialog({ variant = 'dialog' }: AccountDialogProps) {
  const { t } = useTranslation()
  const isSetup = variant === 'setup'
  const ctl = useAccountDialog()
  const { mode, setMode } = ctl
  // Both reuse the existing-account layout (no provider rail); only the wording
  // differs — see `editing` in useAccountDialog.
  const reconnecting = !!ctl.reconnectAccount
  const classes = dialogClasses(isSetup)
  // A Meron server with mail servers of its own offers one way only.
  const choice = setupProviders().length > 1

  // Telegram and the like, in the rail beside the kinds of mail account. Not in
  // first-run setup, which is over once there is a mail account.
  const chatLabel = useChatLabels()
  const hasChatServices = useValue(() => chats$.services.get().length > 0)
  const adding = useValue(chats$.adding)
  const chatService = isSetup || reconnecting ? '' : adding

  // OAuth providers sign in *and* save in one step (pollProfile saves the account
  // and closes the dialog on success), so the standalone "Save Account" button is
  // never reachable for them — the in-form sign-in button is the only CTA. Manual
  // setups (IMAP, RSS) still need the explicit Save button.
  const isOAuth = mode === 'gmail' || mode === 'outlook'

  const onClose = () => {
    if (isSetup) return
    ui$.reconnectAccountId.set('')
    chats$.adding.set('')
    ui$.setupOpen.set(false)
  }

  // The full-screen first-run onboarding: provider cards stacked above the form.
  if (isSetup) {
    return (
      <div className={classes.panelClass}>
        <div>
          <div className="w-16 h-16 mb-4">
            <img src={logo} alt={t('app.logoAlt')} className="w-full h-full object-contain" />
          </div>
          <h2 className="text-[1.625rem] max-[640px]:text-2xl font-bold tracking-tight leading-tight">
            {t('accounts.setup.connectMailAccount')}
          </h2>
          {choice && (
            <p className="mt-2 text-[0.9375rem] leading-6 text-secondary">{t('accounts.setup.chooseProvider')}</p>
          )}
        </div>

        {choice && <AccountProviderGrid mode={mode} setMode={setMode} isSetup />}

        <div className={classes.scrollClass}>
          <AccountDialogForm ctl={ctl} classes={classes} isSetup />
        </div>

        <AccountDialogError error={ctl.error} />
        {ctl.certPrompt && (
          <CertificateTrustPanel
            prompt={ctl.certPrompt}
            onTrust={ctl.trustCertificate}
            onDismiss={ctl.dismissCertPrompt}
          />
        )}

        {!isOAuth && (
          <div className="flex gap-2 mt-1 select-none justify-stretch">
            <SaveButton ctl={ctl} isSetup />
          </div>
        )}

        {/* Before any account, settings can't be opened: sign out from here. */}
        <SignOutButton className="self-center text-xs text-secondary hover:text-primary hover:underline cursor-pointer" />
      </div>
    )
  }

  // The in-app add-account modal: a provider rail on the left, the form for the
  // selected provider on the right — same shape as the Settings dialog.
  const active = setupProviders().find((p) => p.isActive(mode))
  return (
    <Dialog
      onClose={onClose}
      closeOnBackdrop={false}
      aria-labelledby="account-dialog-title"
      className="max-w-[760px] max-h-[92vh] flex flex-col overflow-hidden"
    >
      {/* Header */}
      <div className="flex items-center justify-between gap-4 px-6 py-4 border-b border-border/70 shrink-0">
        <h2 id="account-dialog-title" className="text-[0.9375rem] font-bold tracking-tight leading-tight">
          {ctl.editing
            ? t('accounts.actions.editAccountTitle', { defaultValue: 'Account server settings' })
            : reconnecting
              ? t('accounts.actions.reconnectAccountTitle', { defaultValue: 'Reconnect account' })
              : t('accounts.actions.addAccountTitle')}
        </h2>
        <IconButton icon={X} iconSize={15} label={t('buttons.close')} size="sm" onClick={onClose} />
      </div>

      {/* Body: add-account shows provider selection; reconnect already knows
            the provider, so it uses the full width for the active form. */}
      <div className="flex h-[500px] min-h-0">
        {!reconnecting && (choice || hasChatServices) && <AccountProviderRail mode={mode} setMode={setMode} />}
        <div className="flex-1 min-w-0 overflow-y-auto p-5 flex flex-col gap-4">
          <div>
            <h3 className="text-[0.8125rem] font-bold tracking-tight leading-tight">
              {chatService ? serviceName(chatService) : active?.label}
            </h3>
            <p className="text-[0.65625rem] text-secondary mt-0.5 font-medium">
              {chatService
                ? chatLabel('messenger')
                : active
                  ? t(active.descriptionKey, { defaultValue: active.defaultDescription })
                  : null}
            </p>
          </div>
          <div className="flex flex-col gap-3.5">
            {chatService ? (
              <ChatSignIn
                key={chatService}
                service={chatService}
                onDone={() => {
                  onClose()
                  ui$.settingsOpen.set(false)
                }}
              />
            ) : (
              <AccountDialogForm ctl={ctl} classes={classes} isSetup={false} />
            )}
          </div>
          {!chatService && <AccountDialogError error={ctl.error} />}
          {!chatService && ctl.certPrompt && (
            <CertificateTrustPanel
              prompt={ctl.certPrompt}
              onTrust={ctl.trustCertificate}
              onDismiss={ctl.dismissCertPrompt}
            />
          )}
        </div>
      </div>

      {/* Footer */}
      <div className="flex justify-end gap-2 px-6 py-4 border-t border-border/70 shrink-0 select-none">
        <Button variant="ghost" onClick={onClose}>
          {t('buttons.cancel')}
        </Button>
        {!isOAuth && !chatService && <SaveButton ctl={ctl} isSetup={false} />}
      </div>
    </Dialog>
  )
}

// The mode-specific form fields, shared by both layouts.
function AccountDialogForm({
  ctl,
  classes,
  isSetup,
}: {
  ctl: AccountDialogController
  classes: DialogClasses
  isSetup: boolean
}) {
  const { t } = useTranslation()
  const { mode, form, setForm } = ctl
  if (mode === 'rss') {
    return (
      <>
        <Field
          label={t('accounts.fields.accountName')}
          value={form.display_name}
          onChange={(display_name) => setForm((f) => ({ ...f, display_name }))}
          inputClassName={classes.inputClass}
          labelClassName={classes.fieldLabelClass}
        />
        <Field
          label={t('accounts.fields.firstFeedUrl')}
          value={form.feed_url}
          onChange={(feed_url) => setForm((f) => ({ ...f, feed_url }))}
          inputClassName={classes.inputClass}
          labelClassName={classes.fieldLabelClass}
        />
        <p className="text-[0.6875rem] text-secondary px-1 -mt-1">{t('accounts.setup.feedAccountHint')}</p>
        {form.feed_url.trim() && (
          <FeedSettingsFields
            settings={form.feedSettings}
            onChange={(feedSettings) => setForm((value) => ({ ...value, feedSettings }))}
            disabled={ctl.loading}
            collapsible
            inputClassName={classes.inputClass}
            labelClassName={classes.fieldLabelClass}
          />
        )}
      </>
    )
  }
  if (mode === 'gmail' || mode === 'outlook') {
    return <AccountDialogOAuth ctl={ctl} isSetup={isSetup} />
  }
  return <AccountDialogCustom ctl={ctl} classes={classes} isSetup={isSetup} />
}

function AccountDialogError({ error }: { error: string }) {
  if (!error) return null
  return (
    <p className="rounded-xl bg-red-50 dark:bg-red-950/20 border border-red-200 dark:border-red-900/50 p-3 text-[0.6875rem] leading-relaxed text-red-600 dark:text-red-400 font-medium">
      {error}
    </p>
  )
}

function SaveButton({ ctl, isSetup }: { ctl: AccountDialogController; isSetup: boolean }) {
  const { t } = useTranslation()
  const { save, saveDisabled, loading, reconnectAccount, editing } = ctl
  return (
    <button
      onClick={save}
      disabled={saveDisabled}
      className={`${isSetup ? 'w-full rounded-2xl py-4 text-[1.125rem]' : 'rounded-xl px-4.5 py-2 text-xs'} font-bold transition-all flex items-center justify-center gap-1.5 cursor-pointer ${
        saveDisabled
          ? isSetup
            ? 'bg-hover text-secondary/70 cursor-not-allowed border border-transparent shadow-none'
            : 'bg-hover text-secondary/70 cursor-not-allowed shadow-none border border-transparent'
          : isSetup
            ? 'border border-accent bg-accent text-accent-label hover:bg-accent-hover hover:text-accent-hover-label hover:border-accent-hover active:scale-[0.99] shadow-md shadow-accent/15'
            : 'bg-accent hover:bg-accent-hover text-accent-label hover:text-accent-hover-label shadow-md shadow-accent/15 hover:shadow-lg hover:shadow-accent/20 active:scale-98'
      }`}
    >
      {loading && <RefreshCw size={11} className="animate-spin" />}
      <span>
        {editing
          ? t('buttons.save')
          : reconnectAccount
            ? t('accounts.actions.reconnectAccount', { defaultValue: 'Reconnect' })
            : t('accounts.actions.saveAccount')}
      </span>
    </button>
  )
}
