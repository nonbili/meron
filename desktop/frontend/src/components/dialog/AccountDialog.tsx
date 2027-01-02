import { ErrorDetails } from '../toast/ErrorDetails'
import { X, RefreshCw } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { chats$ } from '../../states/chats'
import { ChatSignIn } from '../chats/ChatSignIn'
import { serviceName, useChatLabels } from '../chats/labels'
import { useTranslation } from '../../lib/i18n'
import { Dialog } from './Dialog'
import { FeedSettingsFields } from './FeedSettingsFields'
import { ui$ } from '../../states/ui'
import { accounts$ } from '../../states/accounts'
import { useOnlineAccounts } from '../../states/onlineAccounts'
import { OnlineAccountPicker } from './OnlineAccountPicker'
import { Field } from '../field/Field'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import logo from '../../assets/logo.png'
import { useAccountDialog, type AccountDialogController } from './useAccountDialog'
import { dialogClasses, type DialogClasses } from './accountDialogStyles'
import { AccountDialogOAuth } from './AccountDialogOAuth'
import { AccountDialogCustom } from './AccountDialogCustom'
import { AccountProviderGrid } from './AccountProviderGrid'
import { AccountProviderRail, ChatServiceRail } from './AccountProviderRail'
import { AccountTabs } from './AccountTabs'
import { setupProviders, type AccountTab } from './providerIcons'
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

  // Telegram and the like, in a tab of their own. Not in first-run setup,
  // which is over once there is a mail account.
  const chatLabel = useChatLabels()
  const hasChatServices = useValue(() => chats$.services.get().length > 0)
  const adding = useValue(chats$.adding)
  const returning = useValue(chats$.returning)

  // OAuth providers sign in *and* save in one step (pollProfile saves the account
  // and closes the dialog on success), so the standalone "Save Account" button is
  // never reachable for them — the in-form sign-in button is the only CTA. Manual
  // setups (IMAP, RSS) still need the explicit Save button.
  const isOAuth = mode === 'gmail' || mode === 'outlook'

  const onClose = () => {
    if (isSetup) return
    ui$.reconnectAccountId.set('')
    chats$.assign({ adding: null, returning: false })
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

  // The in-app add-account modal: a tab for each kind of account. In it, a rail
  // on the left to pick a provider where there are several, and the form for it
  // on the right — same shape as the Settings dialog.
  const providers = setupProviders()
  const active = providers.find((p) => p.isActive(mode))
  const mailProviders = providers.filter((p) => p.id !== 'rss')
  const tabs: AccountTab[] = ['mail']
  if (hasChatServices) tabs.push('chat')
  if (mailProviders.length < providers.length) tabs.push('rss')
  const tab: AccountTab = !reconnecting && adding !== null ? 'chat' : mode === 'rss' ? 'rss' : 'mail'
  const chatService = tab === 'chat' ? adding : null
  const selectTab = (next: AccountTab) => {
    if (next === tab) return
    chats$.adding.set(next === 'chat' ? '' : null)
    if (next === 'rss') setMode('rss')
    // Back from chats, the form is as it was left.
    else if (next === 'mail' && mode === 'rss') setMode(mailProviders[0].mode)
  }
  // An account that is already here has its provider.
  const picking = !reconnecting && !(tab === 'chat' && returning)
  const formTitle = chatService ? serviceName(chatService) : active?.label
  // Signing in is done by the panel's own buttons, without a footer. Forms to
  // fill in have Cancel and Save below them.
  const hasSave = tab !== 'chat' && !isOAuth
  const hasTabs = picking && tabs.length > 1
  return (
    <Dialog
      onClose={onClose}
      closeOnBackdrop={false}
      aria-labelledby="account-dialog-title"
      className="@container max-w-[760px] max-h-[92vh] flex flex-col overflow-hidden"
    >
      {/* Header */}
      <div
        className={`flex items-center justify-between gap-4 px-6 shrink-0 ${hasTabs ? 'pt-4 pb-1.5' : 'py-4 border-b border-border/70'}`}
      >
        <h2 id="account-dialog-title" className="text-[0.9375rem] font-bold tracking-tight leading-tight">
          {ctl.editing && !isOAuth
            ? t('accounts.actions.editAccountTitle', { defaultValue: 'Account server settings' })
            : reconnecting
              ? t('accounts.actions.reconnectAccountTitle', { defaultValue: 'Reconnect account' })
              : picking
                ? t('accounts.actions.addAccountTitle')
                : chatLabel('signInAgain')}
        </h2>
        <IconButton icon={X} iconSize={15} label={t('buttons.close')} size="sm" onClick={onClose} />
      </div>

      {hasTabs && <AccountTabs tabs={tabs} active={tab} onSelect={selectTab} />}

      {/* Body: add-account shows provider selection, at one height whichever is
            picked; reconnect already knows the provider, so the active form has
            the full width and the height it needs. Beside the rail, a form
            doesn't fit a narrow dialog: it goes below, and the two scroll as one. */}
      <div
        className={`flex min-h-0 @max-[30rem]:flex-col @max-[30rem]:overflow-y-auto ${picking ? 'h-[500px]' : 'max-h-[500px]'}`}
        {...(hasTabs ? { role: 'tabpanel', id: 'account-tab-panel', 'aria-labelledby': `account-tab-${tab}` } : {})}
      >
        {picking && tab === 'mail' && mailProviders.length > 1 && (
          <AccountProviderRail providers={mailProviders} mode={mode} setMode={setMode} />
        )}
        {picking && tab === 'chat' && <ChatServiceRail />}
        <div className="flex-1 min-w-0 flex flex-col @max-[30rem]:flex-[1_0_auto]">
          <div className="flex-1 min-h-0 overflow-y-auto p-6">
            <div className="flex flex-col gap-4">
              {/* While picking, the rail or the tab names it already. */}
              {!picking && (
                <div>
                  <h3 className="text-[0.8125rem] font-bold tracking-tight leading-tight">{formTitle}</h3>
                  {tab !== 'chat' && active && (
                    <p className="text-[0.65625rem] text-secondary mt-0.5 font-medium">
                      {t(active.descriptionKey, { defaultValue: active.defaultDescription })}
                    </p>
                  )}
                </div>
              )}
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
                ) : tab === 'chat' ? (
                  <p className="text-xs text-secondary">{chatLabel('pickService')}</p>
                ) : (
                  <AccountDialogForm ctl={ctl} classes={classes} isSetup={false} />
                )}
              </div>
              {tab !== 'chat' && <AccountDialogError error={ctl.error} />}
              {tab !== 'chat' && ctl.certPrompt && (
                <CertificateTrustPanel
                  prompt={ctl.certPrompt}
                  onTrust={ctl.trustCertificate}
                  onDismiss={ctl.dismissCertPrompt}
                />
              )}
            </div>
          </div>
          {hasSave && (
            <div className="flex flex-wrap justify-end gap-2 px-6 py-3.5 border-t border-border/70 shrink-0 select-none">
              <Button variant="ghost" onClick={onClose}>
                {t('buttons.cancel')}
              </Button>
              <SaveButton ctl={ctl} isSetup={false} />
            </div>
          )}
        </div>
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
  return (
    <>
      {!ctl.reconnectAccount && <OnlineMailAccounts ctl={ctl} />}
      {mode === 'gmail' || mode === 'outlook' ? (
        <AccountDialogOAuth ctl={ctl} isSetup={isSetup} />
      ) : (
        <AccountDialogCustom ctl={ctl} classes={classes} isSetup={isSetup} />
      )}
    </>
  )
}

/** The desktop's mail accounts not in Meron yet. */
function OnlineMailAccounts({ ctl }: { ctl: AccountDialogController }) {
  const here = new Set(useValue(accounts$).map((account) => account.email.trim().toLowerCase()))
  const online = useOnlineAccounts().filter(({ mail }) => mail && !here.has(mail.email.trim().toLowerCase()))
  return (
    <OnlineAccountPicker
      accounts={online}
      pickedId={ctl.onlineAccountId}
      disabled={ctl.loading}
      onPick={ctl.pickOnlineAccount}
    />
  )
}

function AccountDialogError({ error }: { error: string }) {
  if (!error) return null
  return (
    <p className="rounded-xl bg-red-50 dark:bg-red-950/20 border border-red-200 dark:border-red-900/50 p-3 text-[0.6875rem] leading-relaxed text-red-600 dark:text-red-400 font-medium">
      {error}
      <ErrorDetails message={error} />
    </p>
  )
}

function SaveButton({ ctl, isSetup }: { ctl: AccountDialogController; isSetup: boolean }) {
  const { t } = useTranslation()
  const { save, saveDisabled, loading, reconnectAccount, editing } = ctl
  const content = (
    <>
      {loading && <RefreshCw size={11} className="shrink-0 animate-spin" />}
      <span className="min-w-0 leading-tight whitespace-normal">
        {editing
          ? t('buttons.save')
          : reconnectAccount
            ? t('accounts.actions.reconnectAccount', { defaultValue: 'Reconnect' })
            : t('accounts.actions.saveAccount')}
      </span>
    </>
  )
  if (!isSetup)
    return (
      <Button onClick={save} disabled={saveDisabled} className="h-auto! min-h-9 max-w-full py-1.5">
        {content}
      </Button>
    )
  return (
    <button
      onClick={save}
      disabled={saveDisabled}
      className={`w-full rounded-2xl py-4 text-[1.125rem] font-bold transition-all flex items-center justify-center gap-1.5 cursor-pointer border ${
        saveDisabled
          ? 'bg-hover text-secondary/70 cursor-not-allowed border-transparent shadow-none'
          : 'border-accent bg-accent text-accent-label hover:bg-accent-hover hover:text-accent-hover-label hover:border-accent-hover active:scale-[0.99] shadow-md shadow-accent/15'
      }`}
    >
      {content}
    </button>
  )
}
