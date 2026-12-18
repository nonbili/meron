import { useMemo, useRef, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import { Check, ChevronDown, ExternalLink, Languages, Loader2, Search, ShieldCheck, X } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { openExternal } from '../../lib/native'
import { Dialog } from '../dialog/Dialog'
import {
  cancelMessageTranslation,
  cancelTranslationPairing,
  chooseMessageTranslationLanguage,
  confirmTranslationOptIn,
  dismissTranslationOptIn,
  dismissTranslationSetupPrompt,
  firstAvailableCloudBackend,
  formatPairingCode,
  formatPrintf1,
  launchMeronpan,
  loadTranslationStatus,
  MERONPAN_RELEASES_URL,
  requestMessageTranslation,
  requestMessageTranslationWithBackend,
  startTranslationPairing,
  toggleMessageTranslation,
  translation$,
  type MailTranslationLanguage,
  type MessageTranslationState,
  type TranslationProblem,
} from '../../states/translation'
import type { Message } from '../../types'

function problemMessage(problem: TranslationProblem | null, t: ReturnType<typeof useTranslation>['t']): string {
  switch (problem) {
    case 'agent_not_found':
      return t('chat.translation.agentNotFound')
    case 'agent_auth':
      return t('chat.translation.agentAuth')
    case 'unknown_language':
      return t('chat.translation.unknownLanguage')
    case 'unsupported_language':
      return t('chat.translation.unsupportedLanguage')
    case 'offline':
      return t('chat.translation.offlineDownload')
    case 'download_failed':
      return t('chat.translation.downloadFailed')
    case 'too_long':
      return t('chat.translation.tooLong')
    case 'timeout':
      return t('chat.translation.timeout')
    case 'bad_output':
      return t('chat.translation.badOutput')
    default:
      return t('chat.translation.failed')
  }
}

export function MessageTranslationBar({
  message,
  state,
  html,
  className = '',
}: {
  message: Message
  state: MessageTranslationState
  /** Whether the view shows the message's HTML body, which a translation
   *  keeps when the engine can. */
  html: boolean
  className?: string
}) {
  const { t } = useTranslation()
  const [pickerOpen, setPickerOpen] = useState(false)
  const translationStatus = useValue(translation$.status)
  const fallbackCloudAgent =
    state.failed && state.problem === 'unsupported_language' ? firstAvailableCloudBackend(translationStatus) : null

  const downloadPct =
    state.loading && state.progress && state.progress.total > 0
      ? Math.min(99, Math.max(1, Math.round((state.progress.progress / state.progress.total) * 100)))
      : null

  const note = state.loading
    ? null
    : state.failed
      ? problemMessage(state.problem, t)
      : state.result?.unchanged
        ? formatPrintf1(t('chat.translation.alreadyIn'), state.result.target.name)
        : null

  return (
    <div
      className={`mt-2 border-t border-border/30 pt-1.5 text-xs text-secondary select-none ${className}`}
      data-testid="message-translation-bar"
    >
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        {state.target && (
          <button
            type="button"
            onClick={() => setPickerOpen(true)}
            aria-label={`${t('chat.translation.language')}: ${state.target.name}`}
            className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 font-medium text-accent hover:bg-hover cursor-pointer transition-colors"
          >
            <Languages size={13} />
            <span>{state.target.name}</span>
            <ChevronDown size={12} />
          </button>
        )}

        {state.loading ? (
          <>
            <span className="inline-flex items-center gap-1 text-secondary" role="status" aria-live="polite">
              <Loader2 size={12} className="animate-spin" />
              {downloadPct !== null
                ? `${t('chat.translation.downloading')} ${downloadPct}%`
                : t('chat.translation.loading')}
            </span>
            <button
              type="button"
              onClick={() => cancelMessageTranslation(message)}
              className="rounded-md px-1.5 py-0.5 font-medium text-secondary hover:bg-hover hover:text-primary cursor-pointer transition-colors"
            >
              {t('buttons.cancel')}
            </button>
          </>
        ) : state.failed ? (
          <>
            {fallbackCloudAgent && (
              <button
                type="button"
                onClick={() => requestMessageTranslationWithBackend(message, state.target, fallbackCloudAgent, html)}
                className="rounded-md px-1.5 py-0.5 font-medium text-accent hover:bg-hover cursor-pointer transition-colors"
              >
                {t('chat.translation.translateWithAgent', { backend: fallbackCloudAgent.name })}
              </button>
            )}
            <button
              type="button"
              onClick={() => requestMessageTranslation(message, state.target, html)}
              className="rounded-md px-1.5 py-0.5 font-medium text-accent hover:bg-hover cursor-pointer transition-colors"
            >
              {t('chat.retry')}
            </button>
            <button
              type="button"
              onClick={() => cancelMessageTranslation(message)}
              className="rounded-md px-1.5 py-0.5 font-medium text-secondary hover:bg-hover hover:text-primary cursor-pointer transition-colors"
            >
              {t('buttons.cancel')}
            </button>
          </>
        ) : state.result && !state.result.unchanged ? (
          <button
            type="button"
            onClick={() => toggleMessageTranslation(message, html)}
            className="rounded-md px-1.5 py-0.5 font-medium text-accent hover:bg-hover cursor-pointer transition-colors"
          >
            {state.showOriginal ? t('chat.translation.showTranslation') : t('chat.actions.showOriginal')}
          </button>
        ) : null}

        {state.result && !state.loading && (
          <span className="ml-auto text-[0.6875rem] text-secondary/80">
            {state.result.onDevice
              ? t('chat.translation.onDevicePrivacy')
              : t('chat.translation.translatedBy', { backend: state.result.backendName })}
          </span>
        )}
      </div>

      {note && (
        <div className="mt-1 px-1.5 text-[0.6875rem] text-secondary" role="status" aria-live="polite">
          {note}
        </div>
      )}

      {pickerOpen && (
        <TranslationLanguageDialog
          languages={state.languages}
          selected={state.target}
          onSelect={(lang) => {
            setPickerOpen(false)
            if (lang.tag !== state.target?.tag || state.failed) {
              chooseMessageTranslationLanguage(message, lang, html)
            }
          }}
          onDismiss={() => setPickerOpen(false)}
        />
      )}
    </div>
  )
}

export function TranslationLanguageDialog({
  languages,
  selected,
  onSelect,
  onDismiss,
}: {
  languages: MailTranslationLanguage[]
  selected: MailTranslationLanguage | null
  onSelect: (language: MailTranslationLanguage) => void
  onDismiss: () => void
}) {
  const { t } = useTranslation()
  const [query, setQuery] = useState('')
  const inputRef = useRef<HTMLInputElement>(null)

  const shown = useMemo(() => {
    const needle = query.trim().toLowerCase()
    if (!needle) return languages
    return languages.filter((lang) => lang.name.toLowerCase().includes(needle) || lang.tag.toLowerCase() === needle)
  }, [languages, query])

  return (
    <Dialog
      onClose={onDismiss}
      initialFocusRef={inputRef}
      aria-label={t('chat.translation.language')}
      className="w-full max-w-sm border-border/80 bg-chats p-0 overflow-hidden shadow-xl"
    >
      <div className="flex items-center justify-between border-b border-border/60 px-4 py-3">
        <h3 className="text-sm font-semibold text-primary">{t('chat.translation.language')}</h3>
        <button
          type="button"
          onClick={onDismiss}
          aria-label={t('buttons.close')}
          className="flex h-6 w-6 items-center justify-center rounded-md text-secondary hover:bg-hover hover:text-primary cursor-pointer"
        >
          <X size={14} />
        </button>
      </div>
      <div className="p-3">
        <div className="relative">
          <Search size={14} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-secondary" />
          <input
            ref={inputRef}
            type="text"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={t('chat.translation.searchLanguages')}
            className="w-full rounded-lg border border-border/70 bg-raised py-1.5 pl-8 pr-3 text-xs text-primary placeholder:text-secondary/70 focus:border-accent focus:outline-none"
          />
        </div>
        <div className="mt-2 max-h-72 overflow-y-auto divide-rows-border/20">
          {shown.map((lang) => {
            const current = lang.tag === selected?.tag
            return (
              <button
                key={lang.tag}
                type="button"
                role="option"
                aria-selected={current}
                onClick={() => onSelect(lang)}
                className={`flex w-full items-center justify-between px-2.5 py-2 text-left text-xs rounded-md cursor-pointer transition-colors ${
                  current ? 'bg-accent/10 font-semibold text-accent' : 'text-primary hover:bg-hover'
                }`}
              >
                <span>{lang.name}</span>
                {current && <Check size={14} className="shrink-0 text-accent" />}
              </button>
            )
          })}
        </div>
      </div>
      <div className="flex justify-end border-t border-border/60 px-4 py-2.5">
        <button
          type="button"
          onClick={onDismiss}
          className="rounded-lg px-3 py-1.5 text-xs font-medium text-secondary hover:bg-hover hover:text-primary cursor-pointer"
        >
          {t('buttons.cancel')}
        </button>
      </div>
    </Dialog>
  )
}

export function TranslationOptInDialog() {
  const { t } = useTranslation()
  const pending = useValue(translation$.pendingOptIn)
  const setup = useValue(translation$.setupPrompt)

  if (pending) {
    return (
      <Dialog
        role="alertdialog"
        onClose={dismissTranslationOptIn}
        aria-label={t('chat.translation.optInTitle', { backend: pending.backend.name })}
        className="w-full max-w-sm border-border/80 bg-chats p-5 shadow-xl"
      >
        <div className="flex items-start gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent/12 text-accent">
            <Languages size={18} />
          </div>
          <div className="min-w-0 flex-1">
            <h3 className="text-sm font-semibold text-primary">
              {t('chat.translation.optInTitle', { backend: pending.backend.name })}
            </h3>
            <p className="mt-1.5 text-xs leading-relaxed text-secondary">
              {t('chat.translation.optInBody', { backend: pending.backend.name })}
            </p>
          </div>
        </div>
        <div className="mt-5 flex justify-end gap-2">
          <button
            type="button"
            onClick={dismissTranslationOptIn}
            className="rounded-lg px-3 py-1.5 text-xs font-medium text-secondary hover:bg-hover hover:text-primary cursor-pointer"
          >
            {t('buttons.cancel')}
          </button>
          <button
            type="button"
            onClick={confirmTranslationOptIn}
            className="rounded-lg bg-accent px-3 py-1.5 text-xs font-semibold text-white hover:opacity-90 cursor-pointer"
          >
            {t('chat.actions.translate')}
          </button>
        </div>
      </Dialog>
    )
  }

  if (!setup) return null

  if (setup.kind === 'not_installed') {
    return (
      <Dialog
        role="alertdialog"
        onClose={dismissTranslationSetupPrompt}
        aria-label={t('chat.translation.needsMeronpanTitle')}
        className="w-full max-w-sm border-border/80 bg-chats p-5 shadow-xl"
      >
        <div className="flex items-start gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent/12 text-accent">
            <Languages size={18} />
          </div>
          <div className="min-w-0 flex-1">
            <h3 className="text-sm font-semibold text-primary">{t('chat.translation.needsMeronpanTitle')}</h3>
            <p className="mt-1.5 text-xs leading-relaxed text-secondary">{t('chat.translation.needsMeronpanBody')}</p>
          </div>
        </div>
        <div className="mt-5 flex justify-end gap-2">
          <button
            type="button"
            onClick={dismissTranslationSetupPrompt}
            className="rounded-lg px-3 py-1.5 text-xs font-medium text-secondary hover:bg-hover hover:text-primary cursor-pointer"
          >
            {t('buttons.cancel')}
          </button>
          <button
            type="button"
            onClick={() => {
              openExternal(MERONPAN_RELEASES_URL)
              dismissTranslationSetupPrompt()
            }}
            className="inline-flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-xs font-semibold text-white hover:opacity-90 cursor-pointer"
          >
            <span>{t('chat.translation.getMeronpan')}</span>
            <ExternalLink size={12} />
          </button>
        </div>
      </Dialog>
    )
  }

  if (setup.kind === 'port_in_use') {
    return (
      <Dialog
        role="alertdialog"
        onClose={dismissTranslationSetupPrompt}
        aria-label={t('chat.translation.meronpanPortInUseTitle')}
        className="w-full max-w-sm border-border/80 bg-chats p-5 shadow-xl"
      >
        <div className="flex items-start gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-rose-500/12 text-rose-500">
            <Languages size={18} />
          </div>
          <div className="min-w-0 flex-1">
            <h3 className="text-sm font-semibold text-primary">{t('chat.translation.meronpanPortInUseTitle')}</h3>
            <p className="mt-1.5 text-xs leading-relaxed text-secondary">
              {t('chat.translation.meronpanPortInUseBody', { port: setup.port ?? 43828 })}
            </p>
          </div>
        </div>
        <div className="mt-5 flex justify-end gap-2">
          <button
            type="button"
            onClick={dismissTranslationSetupPrompt}
            className="rounded-lg px-3 py-1.5 text-xs font-medium text-secondary hover:bg-hover hover:text-primary cursor-pointer"
          >
            {t('buttons.cancel')}
          </button>
          <button
            type="button"
            onClick={() => {
              const msg = setup.pendingMessage
              const tgt = setup.pendingTarget ?? null
              dismissTranslationSetupPrompt()
              if (msg) requestMessageTranslation(msg, tgt)
              else void loadTranslationStatus()
            }}
            className="rounded-lg bg-accent px-3 py-1.5 text-xs font-semibold text-white hover:opacity-90 cursor-pointer"
          >
            {t('chat.retry')}
          </button>
        </div>
      </Dialog>
    )
  }

  if (setup.kind === 'not_running') {
    return (
      <Dialog
        role="alertdialog"
        onClose={dismissTranslationSetupPrompt}
        aria-label={t('chat.translation.meronpanNotRunningTitle')}
        className="w-full max-w-sm border-border/80 bg-chats p-5 shadow-xl"
      >
        <div className="flex items-start gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent/12 text-accent">
            <Languages size={18} />
          </div>
          <div className="min-w-0 flex-1">
            <h3 className="text-sm font-semibold text-primary">{t('chat.translation.meronpanNotRunningTitle')}</h3>
            <p className="mt-1.5 text-xs leading-relaxed text-secondary">
              {setup.isMAS
                ? t('chat.translation.meronpanNotRunningBodyMAS')
                : t('chat.translation.meronpanNotRunningBody')}
            </p>
            {setup.error && <p className="mt-2 text-xs text-red-400">{setup.error}</p>}
          </div>
        </div>
        <div className="mt-5 flex justify-end gap-2">
          <button
            type="button"
            onClick={dismissTranslationSetupPrompt}
            className="rounded-lg px-3 py-1.5 text-xs font-medium text-secondary hover:bg-hover hover:text-primary cursor-pointer"
          >
            {t('buttons.cancel')}
          </button>
          {setup.isMAS ? (
            <button
              type="button"
              onClick={() => {
                const msg = setup.pendingMessage
                const tgt = setup.pendingTarget ?? null
                dismissTranslationSetupPrompt()
                if (msg) requestMessageTranslation(msg, tgt)
                else void loadTranslationStatus()
              }}
              className="rounded-lg bg-accent px-3 py-1.5 text-xs font-semibold text-white hover:opacity-90 cursor-pointer"
            >
              {t('chat.retry')}
            </button>
          ) : (
            <button
              type="button"
              disabled={setup.busy}
              onClick={() => void launchMeronpan()}
              className="inline-flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-xs font-semibold text-white hover:opacity-90 disabled:opacity-50 cursor-pointer"
            >
              {setup.busy && <Loader2 size={12} className="animate-spin" />}
              <span>{t('chat.translation.openMeronpan')}</span>
            </button>
          )}
        </div>
      </Dialog>
    )
  }

  if (setup.kind === 'incompatible') {
    return (
      <Dialog
        role="alertdialog"
        onClose={dismissTranslationSetupPrompt}
        aria-label={t('chat.translation.updateMeronpanTitle')}
        className="w-full max-w-sm border-border/80 bg-chats p-5 shadow-xl"
      >
        <div className="flex items-start gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent/12 text-accent">
            <Languages size={18} />
          </div>
          <div className="min-w-0 flex-1">
            <h3 className="text-sm font-semibold text-primary">{t('chat.translation.updateMeronpanTitle')}</h3>
            <p className="mt-1.5 text-xs leading-relaxed text-secondary">{t('chat.translation.updateMeronpanBody')}</p>
          </div>
        </div>
        <div className="mt-5 flex justify-end gap-2">
          <button
            type="button"
            onClick={dismissTranslationSetupPrompt}
            className="rounded-lg px-3 py-1.5 text-xs font-medium text-secondary hover:bg-hover hover:text-primary cursor-pointer"
          >
            {t('buttons.cancel')}
          </button>
          <button
            type="button"
            onClick={() => {
              openExternal(MERONPAN_RELEASES_URL)
              dismissTranslationSetupPrompt()
            }}
            className="inline-flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-xs font-semibold text-white hover:opacity-90 cursor-pointer"
          >
            <span>{t('chat.translation.getMeronpan')}</span>
            <ExternalLink size={12} />
          </button>
        </div>
      </Dialog>
    )
  }

  // Pairing dialog with large 6-digit verification code
  return (
    <Dialog
      role="alertdialog"
      onClose={cancelTranslationPairing}
      aria-label={t('chat.translation.pairTitle')}
      className="w-full max-w-sm border-border/80 bg-chats p-5 shadow-xl"
    >
      <div className="flex items-start gap-3">
        <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent/12 text-accent">
          <ShieldCheck size={18} />
        </div>
        <div className="min-w-0 flex-1">
          <h3 className="text-sm font-semibold text-primary">{t('chat.translation.pairTitle')}</h3>
          <p className="mt-1.5 text-xs leading-relaxed text-secondary">{t('chat.translation.pairBody')}</p>
          {setup.code ? (
            <div
              data-testid="meronpan-pairing-code"
              className="mt-3 rounded-xl border border-border/80 bg-app px-4 py-3 text-center font-mono text-2xl font-bold tracking-widest text-accent select-all"
            >
              {formatPairingCode(setup.code)}
            </div>
          ) : setup.busy ? (
            <div className="mt-3 flex items-center justify-center gap-2 rounded-xl border border-border/80 bg-app px-4 py-3 text-xs text-secondary">
              <Loader2 size={14} className="animate-spin text-accent" />
              <span>{t('chat.translation.pairWaiting')}</span>
            </div>
          ) : null}
          {setup.error && <p className="mt-2 text-xs text-red-400">{setup.error}</p>}
        </div>
      </div>
      <div className="mt-5 flex justify-end gap-2">
        <button
          type="button"
          onClick={cancelTranslationPairing}
          className="rounded-lg px-3 py-1.5 text-xs font-medium text-secondary hover:bg-hover hover:text-primary cursor-pointer"
        >
          {t('buttons.cancel')}
        </button>
        {!setup.busy && (
          <button
            type="button"
            onClick={() => void startTranslationPairing(setup.pendingMessage ?? null, setup.pendingTarget ?? null)}
            className="rounded-lg bg-accent px-3 py-1.5 text-xs font-semibold text-white hover:opacity-90 cursor-pointer"
          >
            {t('chat.retry')}
          </button>
        )}
      </div>
    </Dialog>
  )
}
