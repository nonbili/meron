import { useEffect, useState } from 'react'
import { useTranslation } from '../../lib/i18n'
import { openExternal } from '../../lib/native'
import {
  UnfoldVertical,
  KeyRound,
  Languages,
  MessagesSquare,
  Moon,
  Timer,
  Shrink,
  PanelBottom,
  PanelsTopLeft,
  ExternalLink,
} from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import {
  MARK_AS_READ_CHOICES,
  settings$,
  type ConversationFooter,
  type ConversationLayout,
} from '../../states/settings'
import {
  canShowTranslateAction,
  forgetTranslationPairing,
  launchMeronpan,
  loadTranslationStatus,
  MERONPAN_RELEASES_URL,
  saveMeronpanPort,
  startTranslationPairing,
  translation$,
  type TranslationStatus,
} from '../../states/translation'
import { SegmentedRow, SelectRow, SettingRow, SettingsGroup, ToggleRow } from './AccountSettingsRows'
import { FontSettingsSection } from './FontSettingsSection'
import { ConversationFooterSettings, ConversationToolbarSettings } from './ConversationActionsSettings'
import { TagsSection } from './TagsSection'
import { RemoteSendersDialog } from './RemoteSendersDialog'
import { Form } from '../field/Form'

const CONVERSATION_LAYOUT_OPTIONS = (
  t: ReturnType<typeof useTranslation>['t'],
): { value: ConversationLayout; label: string }[] => [
  { value: 'chat', label: t('settings.appearance.conversationLayoutChat') },
  { value: 'traditional', label: t('settings.appearance.conversationLayoutTraditional') },
]

type LongMessages = 'fold' | 'scroll' | 'full'

const LONG_MESSAGES_OPTIONS = (t: ReturnType<typeof useTranslation>['t']): { value: LongMessages; label: string }[] => [
  { value: 'fold', label: t('settings.appearance.chatLongMessagesFold') },
  { value: 'scroll', label: t('settings.appearance.chatLongMessagesScroll') },
  { value: 'full', label: t('settings.appearance.chatLongMessagesFull') },
]

const CONVERSATION_FOOTER_OPTIONS = (
  t: ReturnType<typeof useTranslation>['t'],
): { value: ConversationFooter; label: string }[] => [
  { value: 'reply', label: t('settings.appearance.conversationFooterReply') },
  { value: 'actions', label: t('settings.appearance.conversationFooterActions') },
  { value: 'none', label: t('settings.appearance.conversationFooterNone') },
]

function meronpanStatusHint(status: TranslationStatus, t: ReturnType<typeof useTranslation>['t']): string {
  switch (status.state) {
    case 'ready':
      return t('settings.messages.meronpanStatusConnected')
    case 'needs_pairing':
      return t('settings.messages.meronpanStatusNeedsPairing')
    case 'pairing':
      return t('settings.messages.meronpanStatusPairing')
    case 'not_running':
      return t('settings.messages.meronpanStatusNotRunning')
    case 'port_in_use':
      return t('settings.messages.meronpanStatusPortInUse')
    case 'incompatible':
      return t('settings.messages.meronpanStatusIncompatible')
    default:
      return t('settings.messages.meronpanStatusNotInstalled')
  }
}

function meronpanPortHint(status: TranslationStatus, t: ReturnType<typeof useTranslation>['t']): string {
  if (status.portSource === 'manual') {
    return `127.0.0.1:${status.port}`
  }
  if (status.portSource === 'app_json') {
    return t('settings.messages.meronpanPortAutoFromApp', { port: status.port })
  }
  return t('settings.messages.meronpanPortAutoDefault', { port: status.port })
}

// How received mail is shown and handled: layout, rendering, the reader's
// actions, message typography, and whose remote content loads.
export function SettingsMessagesSection() {
  const { t } = useTranslation()
  const [remoteSendersOpen, setRemoteSendersOpen] = useState(false)
  const remoteImageSenders = useValue(settings$.remoteImageSenders)
  const markAsReadAfter = useValue(settings$.markAsReadAfter)
  const conversationLayout = useValue(settings$.conversationLayout)
  const chatFullMessages = useValue(settings$.chatFullMessages)
  const chatScrollLongMessages = useValue(settings$.chatScrollLongMessages)
  const longMessages: LongMessages = chatFullMessages ? 'full' : chatScrollLongMessages ? 'scroll' : 'fold'
  const darkMessageBodies = useValue(settings$.darkMessageBodies)
  const autoFitMessages = useValue(settings$.autoFitMessages)
  const conversationFooter = useValue(settings$.conversationFooter)
  const conversationTabs = useValue(settings$.conversationTabs)
  const detectOneTimeCodes = useValue(settings$.detectOneTimeCodes)
  const translationStatus = useValue(translation$.status)
  const translationBackend = useValue(settings$.translationBackend)
  const availableBackends = translationStatus.backends.filter((b) => b.available)

  const [portInput, setPortInput] = useState(String(translationStatus.port))
  const [portError, setPortError] = useState<string | null>(null)
  const [savingPort, setSavingPort] = useState(false)
  const [launching, setLaunching] = useState(false)

  useEffect(() => {
    void loadTranslationStatus()
  }, [])

  useEffect(() => {
    setPortInput(String(translationStatus.port))
  }, [translationStatus.port])

  const handleSavePort = async (event: React.FormEvent) => {
    event.preventDefault()
    const parsed = Number.parseInt(portInput.trim(), 10)
    if (!Number.isFinite(parsed) || parsed < 1024 || parsed > 65535) {
      setPortError(t('settings.messages.meronpanPortInvalid'))
      return
    }
    setSavingPort(true)
    setPortError(null)
    const { error } = await saveMeronpanPort(parsed)
    setSavingPort(false)
    if (error) setPortError(error)
  }

  const handleResetPort = async () => {
    setSavingPort(true)
    setPortError(null)
    const { error } = await saveMeronpanPort(0)
    setSavingPort(false)
    if (error) setPortError(error)
  }

  const handleLaunch = async () => {
    setLaunching(true)
    await launchMeronpan()
    setLaunching(false)
  }

  return (
    <div className="flex flex-col gap-4">
      <SettingsGroup title={t('settings.pages.appearance')}>
        <SegmentedRow
          icon={<MessagesSquare size={15} />}
          title={t('settings.appearance.conversationLayout')}
          hint={t('settings.appearance.conversationLayoutHint')}
          value={conversationLayout}
          options={CONVERSATION_LAYOUT_OPTIONS(t)}
          onChange={(value) => settings$.conversationLayout.set(value)}
        />
        <SelectRow
          icon={<Timer size={15} />}
          title={t('settings.messages.markAsReadAfter')}
          value={String(markAsReadAfter)}
          options={MARK_AS_READ_CHOICES.map((seconds) => ({
            value: String(seconds),
            label:
              seconds === 0
                ? t('settings.messages.markAsReadImmediately')
                : seconds === -1
                  ? t('settings.messages.markAsReadNever')
                  : t('settings.messages.markAsReadSeconds', { count: seconds }),
          }))}
          onChange={(value) => settings$.markAsReadAfter.set(Number(value))}
        />
        <ToggleRow
          icon={<PanelsTopLeft size={15} />}
          title={t('settings.messages.conversationTabs')}
          hint={t('settings.messages.conversationTabsHint')}
          checked={conversationTabs}
          onChange={() => settings$.conversationTabs.set(!conversationTabs)}
        />
        {conversationLayout === 'chat' && (
          <SegmentedRow
            icon={<UnfoldVertical size={15} />}
            title={t('settings.appearance.chatLongMessages')}
            hint={t('settings.appearance.chatLongMessagesHint')}
            value={longMessages}
            options={LONG_MESSAGES_OPTIONS(t)}
            onChange={(value) => {
              // Two settings, so versions that know only the first still
              // show full messages to a reader who chose them.
              settings$.chatFullMessages.set(value === 'full')
              if (value !== 'full') settings$.chatScrollLongMessages.set(value === 'scroll')
            }}
          />
        )}
        <ToggleRow
          icon={<Moon size={15} />}
          title={t('settings.appearance.darkMessageBodies')}
          hint={t('settings.appearance.darkMessageBodiesHint')}
          checked={darkMessageBodies}
          onChange={() => settings$.darkMessageBodies.set(!darkMessageBodies)}
        />
        <ToggleRow
          icon={<Shrink size={15} />}
          title={t('settings.appearance.autoFitMessages')}
          hint={t('settings.appearance.autoFitMessagesHint')}
          checked={autoFitMessages}
          onChange={() => settings$.autoFitMessages.set(!autoFitMessages)}
        />
        <SegmentedRow
          icon={<PanelBottom size={15} />}
          title={t('settings.appearance.conversationFooter')}
          hint={t('settings.appearance.conversationFooterHint')}
          value={conversationFooter}
          options={CONVERSATION_FOOTER_OPTIONS(t)}
          onChange={(value) => settings$.conversationFooter.set(value)}
        />
      </SettingsGroup>

      {conversationFooter === 'actions' && <ConversationFooterSettings />}
      <ConversationToolbarSettings />

      <SettingsGroup title={t('settings.sections.typography')}>
        <FontSettingsSection part="message" />
      </SettingsGroup>

      <TagsSection />

      {canShowTranslateAction(translationStatus) && (
        <SettingsGroup title={t('settings.messages.translation')}>
          <SettingRow
            icon={<Languages size={15} />}
            title={t('settings.messages.meronpan')}
            control={
              <div className="flex items-center gap-2">
                <span
                  className={`text-[0.6875rem] font-medium ${
                    translationStatus.state === 'ready'
                      ? 'text-accent'
                      : translationStatus.state === 'port_in_use'
                        ? 'text-rose-600 dark:text-rose-400'
                        : 'text-secondary'
                  }`}
                >
                  {meronpanStatusHint(translationStatus, t)}
                </span>
                {translationStatus.state === 'ready' ? (
                  <>
                    <button
                      type="button"
                      onClick={() => void startTranslationPairing()}
                      className="px-2.5 py-1.5 rounded-xl bg-hover hover:bg-active text-primary font-bold text-[0.625rem] cursor-pointer transition-colors"
                    >
                      {t('settings.messages.meronpanPairAgain')}
                    </button>
                    <button
                      type="button"
                      onClick={() => void forgetTranslationPairing()}
                      className="px-2.5 py-1.5 rounded-xl bg-hover hover:bg-active text-secondary hover:text-primary font-bold text-[0.625rem] cursor-pointer transition-colors"
                    >
                      {t('settings.messages.meronpanForgetPairing')}
                    </button>
                  </>
                ) : translationStatus.state === 'needs_pairing' || translationStatus.state === 'pairing' ? (
                  <button
                    type="button"
                    onClick={() => void startTranslationPairing()}
                    className="px-2.5 py-1.5 rounded-xl bg-accent text-white font-bold text-[0.625rem] hover:opacity-90 cursor-pointer transition-opacity"
                  >
                    {t('settings.messages.meronpanPair')}
                  </button>
                ) : translationStatus.state === 'port_in_use' ? (
                  <button
                    type="button"
                    onClick={() => void loadTranslationStatus()}
                    className="px-2.5 py-1.5 rounded-xl bg-hover hover:bg-active text-primary font-bold text-[0.625rem] cursor-pointer transition-colors"
                  >
                    {t('chat.retry')}
                  </button>
                ) : translationStatus.state === 'not_running' ? (
                  translationStatus.isMAS ? (
                    <button
                      type="button"
                      onClick={() => void loadTranslationStatus()}
                      className="px-2.5 py-1.5 rounded-xl bg-hover hover:bg-active text-primary font-bold text-[0.625rem] cursor-pointer transition-colors"
                    >
                      {t('chat.retry')}
                    </button>
                  ) : (
                    <button
                      type="button"
                      disabled={launching}
                      onClick={() => void handleLaunch()}
                      className="px-2.5 py-1.5 rounded-xl bg-accent text-white font-bold text-[0.625rem] hover:opacity-90 disabled:opacity-50 cursor-pointer transition-opacity"
                    >
                      {t('chat.translation.openMeronpan')}
                    </button>
                  )
                ) : (
                  <button
                    type="button"
                    onClick={() => openExternal(MERONPAN_RELEASES_URL)}
                    className="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-xl bg-accent text-white font-bold text-[0.625rem] hover:opacity-90 cursor-pointer transition-opacity"
                  >
                    <span>{t('chat.translation.getMeronpan')}</span>
                    <ExternalLink size={11} />
                  </button>
                )}
              </div>
            }
          />
          {translationStatus.state === 'port_in_use' && (
            <div className="px-3.5 pb-2.5 -mt-1 text-[0.6875rem] leading-relaxed text-rose-600 dark:text-rose-400">
              {t('chat.translation.meronpanPortInUseBody', { port: translationStatus.port })}
            </div>
          )}

          <div className="px-3.5 py-2.5">
            <div className="flex items-center justify-between gap-3">
              <div className="min-w-0">
                <div className="text-[0.8125rem] font-medium text-primary">{t('settings.messages.meronpanPort')}</div>
                <div
                  className={`mt-0.5 text-[0.6875rem] ${
                    portError ? 'text-rose-600 dark:text-rose-400' : 'text-secondary'
                  }`}
                >
                  {portError ?? meronpanPortHint(translationStatus, t)}
                </div>
              </div>
              <Form onSubmit={handleSavePort} className="flex shrink-0 items-center gap-1.5">
                {translationStatus.portSource === 'manual' && (
                  <button
                    type="button"
                    disabled={savingPort}
                    onClick={() => void handleResetPort()}
                    className="px-2.5 py-1.5 rounded-xl bg-hover hover:bg-active text-secondary hover:text-primary font-bold text-[0.625rem] disabled:opacity-50 cursor-pointer transition-colors"
                  >
                    {t('settings.messages.meronpanPortUseAutomatic')}
                  </button>
                )}
                <input
                  type="number"
                  aria-label={t('settings.messages.meronpanPort')}
                  min={1024}
                  max={65535}
                  value={portInput}
                  onChange={(event) => {
                    setPortInput(event.target.value)
                    setPortError(null)
                  }}
                  className="w-20 rounded-xl border border-border/70 bg-raised px-2.5 py-1 text-right font-mono text-[0.6875rem] text-primary focus:border-accent focus:outline-none"
                />
                <button
                  type="submit"
                  disabled={savingPort}
                  className="px-2.5 py-1.5 rounded-xl bg-hover hover:bg-active text-primary font-bold text-[0.625rem] disabled:opacity-50 cursor-pointer transition-colors"
                >
                  {t('buttons.save')}
                </button>
              </Form>
            </div>
          </div>

          {translationStatus.state === 'ready' && availableBackends.length > 0 && (
            <SelectRow
              title={t('settings.messages.translationBackend')}
              hint={t('settings.messages.translationBackendHint')}
              value={translationBackend}
              options={[
                { value: '', label: t('settings.messages.translationBackendAuto') },
                ...availableBackends.map((backend) => ({ value: backend.id, label: backend.name })),
              ]}
              onChange={(value) => settings$.translationBackend.set(value)}
            />
          )}
        </SettingsGroup>
      )}

      <SettingsGroup title={t('settings.sections.privacy')}>
        <SettingRow
          title={t('settings.privacy.remoteSenders')}
          hint={t('settings.privacy.remoteSendersHint')}
          control={
            <button
              onClick={() => setRemoteSendersOpen(true)}
              className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl bg-hover hover:bg-active text-primary font-bold text-[0.625rem] cursor-pointer transition-colors"
            >
              {remoteImageSenders.length > 0
                ? t('settings.privacy.remoteSendersCount', { count: remoteImageSenders.length })
                : t('settings.privacy.remoteSendersNone')}
            </button>
          }
        />
        <ToggleRow
          icon={<KeyRound size={15} />}
          title={t('settings.privacy.detectCodes')}
          hint={t('settings.privacy.detectCodesHint')}
          checked={detectOneTimeCodes}
          onChange={() => settings$.detectOneTimeCodes.set(!detectOneTimeCodes)}
        />
      </SettingsGroup>
      {remoteSendersOpen && <RemoteSendersDialog onClose={() => setRemoteSendersOpen(false)} />}
    </div>
  )
}
