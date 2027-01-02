import { useEffect, useRef, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import { Lock } from 'lucide-react'
import { clockOptions, dateLocale, formatDateTime } from '../../lib/dateLocale'
import { accounts$ } from '../../states/accounts'
import { invoke } from '../../lib/bridge'
import { useTranslation } from '../../lib/i18n'
import type { Rule } from '../../states/mailRules'
import { Dialog } from './Dialog'
import { useConditionSummary } from './RuleConditions'
import { useRuleActionSummary } from './RuleFolderPicker'

type Approval = {
  id: string
  client: string
  account: string
  tool: string
  expires_at: string
  preview: {
    kind: 'send' | 'delete' | 'run_rule'
    /** The address it goes from, when the client chose one. */
    from?: string
    to?: string
    cc?: string
    bcc?: string
    subject?: string
    body?: string
    in_reply_to?: string
    references?: string
    /** Answers encrypted mail: the core sends it encrypted. */
    encrypted?: boolean
    selection?: { folder: string; messages: { uid: number; subject: string; from: string; date: number }[] }
    /** For run_rule: the rule as it will run, and what it takes among mail already here. */
    rule?: Rule
    count?: number
    without_body?: number
    folders?: { account: string; folder: string; count: number }[]
    messages?: { account: string; folder: string; uid: number; subject: string; from: string; date: number }[]
  }
}

export function McpApprovalDialog() {
  const { t } = useTranslation()
  const accounts = useValue(accounts$)
  const conditionSummary = useConditionSummary()
  const { actions: actionSummary } = useRuleActionSummary()
  const [pending, setPending] = useState<Approval[]>([])
  const [busy, setBusy] = useState(false)
  // A failed operation is no longer pending, so its report cannot live on the
  // request itself: the next poll would drop the prompt and the reason with it.
  const [failure, setFailure] = useState<{ client: string; tool: string; message: string } | null>(null)
  const revision = useRef(0)
  const changing = useRef(false)
  const refreshPending = useRef<() => Promise<void>>(undefined)
  const rejectButton = useRef<HTMLButtonElement>(null)
  const closeButton = useRef<HTMLButtonElement>(null)
  const current = failure ? undefined : pending[0]

  useEffect(() => {
    let active = true
    const refresh = async () => {
      if (changing.current) return
      const version = revision.current
      try {
        const result = await invoke<Approval[]>('mcp.pending')
        if (active && version === revision.current && Array.isArray(result)) {
          setPending(result.sort((a, b) => a.expires_at.localeCompare(b.expires_at) || a.id.localeCompare(b.id)))
        }
      } catch {
        // An unavailable backend cannot authorize anything. Clear stale prompts.
        if (active && version === revision.current) setPending([])
      }
    }
    refreshPending.current = refresh
    void refresh()
    // The backend announces every change to the pending set, so an idle Meron
    // asks it nothing. Polling remains only where events are unavailable.
    const eventsOn = (window as any).runtime?.EventsOn
    const unsubscribe = typeof eventsOn === 'function' ? eventsOn('mcp.approvals', () => void refresh()) : undefined
    // A Meron server's events go unheard while its stream is down.
    const offOpened =
      typeof eventsOn === 'function' ? eventsOn('gateway.streamOpened', () => void refresh()) : undefined
    const timer = unsubscribe ? undefined : setInterval(() => void refresh(), 1500)
    return () => {
      active = false
      if (timer !== undefined) clearInterval(timer)
      if (typeof unsubscribe === 'function') unsubscribe()
      if (typeof offOpened === 'function') offOpened()
    }
  }, [])

  // A request that nobody answers expires on its own; drop the prompt when it
  // does rather than leaving a dead dialog on screen.
  useEffect(() => {
    if (!current) return
    const remaining = new Date(current.expires_at).getTime() - Date.now()
    const timer = setTimeout(() => void refreshPending.current?.(), Math.max(remaining, 0) + 250)
    return () => clearTimeout(timer)
  }, [current?.id, current?.expires_at])

  async function resolve(approve: boolean) {
    if (!current || changing.current) return
    const request = current
    changing.current = true
    revision.current++
    setBusy(true)
    try {
      const result = await invoke<{ status: string; error?: string }>('mcp.resolve', { id: request.id, approve })
      if (result.status === 'failed') {
        setFailure({ client: request.client, tool: request.tool, message: result.error || t('mcp.operationFailed') })
      }
      setPending((items) => items.filter((item) => item.id !== request.id))
    } catch (err) {
      setFailure({ client: request.client, tool: request.tool, message: String(err) })
      setPending((items) => items.filter((item) => item.id !== request.id))
    } finally {
      changing.current = false
      setBusy(false)
    }
  }
  if (failure) {
    return (
      <Dialog
        key="failure"
        onClose={() => setFailure(null)}
        closeOnBackdrop={false}
        initialFocusRef={closeButton}
        backdropClassName="z-[130] bg-black/50 dark:bg-black/50 backdrop-blur-none"
        role="alertdialog"
        aria-labelledby="mcp-failure-title"
        className="flex max-w-md flex-col gap-3 rounded-2xl p-5"
      >
        <h2 id="mcp-failure-title" className="font-bold text-rose-500">
          {t('mcp.failed')}
        </h2>
        <p className="break-words text-sm select-text">{failure.message}</p>
        <p className="break-all text-xs text-secondary">
          {failure.client} · {failure.tool}
        </p>
        <div className="flex justify-end">
          <button ref={closeButton} onClick={() => setFailure(null)} className="rounded-lg bg-hover px-4 py-2 text-sm">
            {t('buttons.close')}
          </button>
        </div>
      </Dialog>
    )
  }
  if (!current) return null
  const deleting = current.preview.kind === 'delete'
  const running = current.preview.kind === 'run_rule'
  const selection = current.preview.selection
  const accountLabel = (id: string) => accounts.find((a) => a.id === id)?.email || id
  const rule = current.preview.rule

  return (
    <Dialog
      key={current.id}
      onClose={() => void resolve(false)}
      dismissible={!busy}
      closeOnBackdrop={false}
      initialFocusRef={rejectButton}
      backdropClassName="z-[130] bg-black/50 dark:bg-black/50 backdrop-blur-none"
      role="alertdialog"
      aria-labelledby="mcp-approval-title"
      className="flex max-h-[85vh] max-w-2xl flex-col gap-3 rounded-2xl p-5"
    >
      <h2 id="mcp-approval-title" className="font-bold">
        {deleting ? t('mcp.approveDeleteTitle') : running ? t('mcp.approveRunRuleTitle') : t('mcp.approveSendTitle')}
      </h2>
      <p className="text-sm">
        {t('mcp.requestingClient')}: <strong>{current.client}</strong>
      </p>
      {current.account && (
        <p className="break-all text-sm">
          {t('settings.account.account')}: {accountLabel(current.account)}
        </p>
      )}
      <p className="text-xs text-secondary">
        {t('accounts.certificate.expires')}:{' '}
        {new Date(current.expires_at).toLocaleTimeString(dateLocale(), clockOptions())}
      </p>
      <div tabIndex={0} className="min-h-0 overflow-y-auto rounded-lg border border-border p-3 text-sm select-text">
        {running ? (
          <>
            {rule && (
              <>
                {rule.name && (
                  <p className="break-words">
                    {t('rules.name')}: {rule.name}
                  </p>
                )}
                <p className="break-words">
                  {t('rules.when')}: {conditionSummary(rule.conditions ?? [], !!rule.match_any)}
                </p>
                <p className="break-words font-semibold">
                  {t('rules.then')}: {actionSummary(rule).join(' · ')}
                </p>
              </>
            )}
            <p className="mt-3">
              {t('mcp.messageCount')}: {current.preview.count ?? 0}
            </p>
            {current.preview.folders?.map((folder) => (
              <p key={`${folder.account}\n${folder.folder}`} className="break-all text-secondary">
                {accountLabel(folder.account)} / {folder.folder}: {folder.count}
              </p>
            ))}
            {!!current.preview.without_body && (
              <p className="text-secondary">{t('rules.runWithoutBody', { count: current.preview.without_body })}</p>
            )}
            <ul className="mt-3 stack-y-3">
              {current.preview.messages?.map((message) => (
                <li key={`${message.account}\n${message.folder}\n${message.uid}`}>
                  <p className="break-words font-semibold">{message.subject || t('threads.noSubject')}</p>
                  <p className="break-all text-secondary">
                    {message.from} · {formatDateTime(new Date(message.date * 1000))}
                  </p>
                </li>
              ))}
            </ul>
          </>
        ) : deleting ? (
          <>
            <p className="mb-3 font-semibold text-rose-500">{t('mcp.irreversible')}</p>
            <p>
              {t('mcp.folder')}: {selection?.folder}
            </p>
            <p>
              {t('mcp.messageCount')}: {selection?.messages.length ?? 0}
            </p>
            <ul className="mt-3 stack-y-3">
              {selection?.messages.map((message) => (
                <li key={message.uid}>
                  <p className="break-words font-semibold">{message.subject || t('threads.noSubject')}</p>
                  <p className="break-all text-secondary">
                    {message.from} · {formatDateTime(new Date(message.date * 1000))} · UID {message.uid}
                  </p>
                </li>
              ))}
            </ul>
          </>
        ) : (
          <>
            {current.preview.from && <p className="break-all">From: {current.preview.from}</p>}
            <p className="break-all">To: {current.preview.to}</p>
            {current.preview.cc && <p className="break-all">Cc: {current.preview.cc}</p>}
            {current.preview.bcc && <p className="break-all">Bcc: {current.preview.bcc}</p>}
            {current.preview.encrypted && (
              <p className="mt-3 flex items-center gap-1.5 text-xs text-secondary">
                <Lock size={13} className="shrink-0" />
                {t('mcp.sendsEncrypted')}
              </p>
            )}
            <p className="my-3 break-words font-semibold">{current.preview.subject || t('threads.noSubject')}</p>
            <pre className="whitespace-pre-wrap break-words font-sans">{current.preview.body}</pre>
            {current.preview.in_reply_to && (
              <p className="mt-3 break-all text-xs text-secondary">In-Reply-To: {current.preview.in_reply_to}</p>
            )}
          </>
        )}
      </div>
      <div className="flex justify-end gap-2">
        <button
          ref={rejectButton}
          disabled={busy}
          onClick={() => void resolve(false)}
          className="rounded-lg bg-hover px-4 py-2 text-sm disabled:opacity-50"
        >
          {t('mcp.reject')}
        </button>
        <button
          disabled={busy}
          onClick={() => void resolve(true)}
          className="rounded-lg bg-accent px-4 py-2 text-sm text-accent-label disabled:opacity-50"
        >
          {busy
            ? t('settings.storage.working')
            : deleting
              ? t('mcp.approveDelete')
              : running
                ? t('mcp.approveRunRule')
                : t('mcp.approveSend')}
        </button>
      </div>
    </Dialog>
  )
}
