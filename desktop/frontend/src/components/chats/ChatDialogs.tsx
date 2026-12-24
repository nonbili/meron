import { useValue } from '@legendapp/state/react'
import { clsx } from '../../lib/utils'
import { X } from 'lucide-react'
import { useEffect, useRef, useState, type ReactNode } from 'react'
import type { ChatAccount, ChatVerifyStep } from '../../generated/protocol'
import { invoke } from '../../lib/bridge'
import { errorMessage } from '../../lib/errors'
import { canCompare, chats$, joinChat, listedAccount } from '../../states/chats'
import { showToast } from '../../states/ui'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { Dialog } from '../dialog/Dialog'
import { Field, SelectInput } from '../field/Field'
import { Form } from '../field/Form'
import { serviceName, useChatLabels } from './labels'

const POLL_MS = 1_000

function Shell({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const label = useChatLabels()
  return (
    <Dialog
      onClose={onClose}
      aria-label={title}
      backdropClassName="z-[100] bg-black/35"
      className="flex max-w-sm flex-col gap-4 p-6"
    >
      <div className="flex items-center justify-between gap-4">
        <h2 className="text-[0.9375rem] font-bold">{title}</h2>
        <IconButton icon={X} iconSize={15} size="sm" label={label('close')} onClick={onClose} />
      </div>
      {children}
    </Dialog>
  )
}

const Problem = ({ children }: { children: string }) =>
  children && (
    <p role="alert" className="text-xs break-words text-rose-500">
      {children}
    </p>
  )

function JoinDialog() {
  const label = useChatLabels()
  const accounts = useValue(chats$.accounts).filter((account) => account.can_join)
  const [account, setAccount] = useState(() => listedAccount()?.id ?? '')
  const [address, setAddress] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const one = accounts.find(({ id }) => id === account) ?? accounts[0]
  const chosen = one?.id
  const hint = {
    telegram: label('hintTelegram'),
    signal: label('hintSignal'),
    matrix: label('hintMatrix'),
  }[one?.service ?? '']
  const close = () => chats$.joining.set(false)

  const join = async () => {
    if (!chosen || busy || !address.trim()) return
    setBusy(true)
    setError('')
    try {
      if (!(await joinChat(chosen, address))) showToast(label('joinedSpace'))
      close()
    } catch (failure) {
      setError(errorMessage(failure, ''))
      setBusy(false)
    }
  }

  return (
    <Shell title={label('joinChat')} onClose={close}>
      <Form
        className="flex flex-col gap-3"
        onSubmit={(event) => {
          event.preventDefault()
          void join()
        }}
      >
        <p className="text-xs leading-relaxed text-secondary">{label('joinHint')}</p>
        {accounts.length > 1 && (
          <SelectInput
            aria-label={label('account')}
            value={chosen}
            disabled={busy}
            onChange={(event) => setAccount(event.target.value)}
          >
            {accounts.map(({ id, name, service }) => (
              <option key={id} value={id}>
                {`${name} (${serviceName(service)})`}
              </option>
            ))}
          </SelectInput>
        )}
        <Field label={label('address')} value={address} onChange={setAddress} disabled={busy} />
        {hint && <p className="text-[0.6875rem] leading-relaxed text-secondary">{hint}</p>}
        <Problem>{error}</Problem>
        <Button type="submit" disabled={busy || !address.trim()}>
          {label('join')}
        </Button>
      </Form>
    </Shell>
  )
}

/** Has other devices, and other people's, trust this one. */
function VerifyDialog({ account }: { account: ChatAccount }) {
  const label = useChatLabels()
  const [step, setStep] = useState<ChatVerifyStep>({ kind: 'idle', detail: '', emoji: [] })
  const [recovery, setRecovery] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  // Counts what was sent, so that a late answer to an earlier one is dropped.
  const sent = useRef(0)
  const close = () => chats$.verifying.set('')
  const running = ['waiting', 'compare', 'confirming'].includes(step.kind)
  const active = useRef(false)
  active.current = running || (busy && step.kind !== 'done')

  const send = async (input: string, value = '') => {
    const turn = ++sent.current
    if (input !== 'poll') setBusy(true)
    try {
      const next = await invoke<ChatVerifyStep>('chat.verify', { account_id: account.id, input, value })
      if (turn !== sent.current) return
      setStep(next)
      setError('')
    } catch (failure) {
      if (turn === sent.current) setError(errorMessage(failure, ''))
    } finally {
      if (turn === sent.current) setBusy(false)
    }
  }

  useEffect(() => {
    if (!running || busy) return
    let closed = false
    let timer: ReturnType<typeof setTimeout>
    const poll = () => {
      timer = setTimeout(async () => {
        await send('poll')
        if (!closed) poll()
      }, POLL_MS)
    }
    poll()
    return () => {
      closed = true
      clearTimeout(timer)
    }
  }, [running, busy])
  useEffect(
    () => () => {
      sent.current++
      // The other device shouldn't be left waiting.
      if (active.current)
        void invoke('chat.verify', { account_id: account.id, input: 'cancel', value: '' }).catch(console.error)
    },
    [],
  )

  const decline = () => {
    // Closing tells the other device.
    active.current = true
    close()
  }

  const text = 'text-xs leading-relaxed text-secondary'
  // Kept, as entering the key changes it.
  const [comparing] = useState(() => canCompare(account))
  const choosing = ['idle', 'cancelled', 'wrong_key', 'unlocked'].includes(step.kind)
  return (
    <Shell title={label(comparing ? 'verify' : 'unlock')} onClose={close}>
      {step.kind === 'cancelled' && <Problem>{label('verifyCancelled', { reason: step.detail })}</Problem>}
      {step.kind === 'unlocked' && (
        <p role="status" className={text}>
          {label('verifyUnlocked')}
        </p>
      )}
      {choosing && (
        <>
          {comparing && (
            <>
              <p className={text}>{label(account.trust === 'asked' ? 'verifyAnswer' : 'verifyStart')}</p>
              <Button disabled={busy} onClick={() => void send('start')}>
                {label('compare')}
              </Button>
            </>
          )}
          {account.trust === 'asked' && (
            <Button variant="secondary" disabled={busy} onClick={decline}>
              {label('decline')}
            </Button>
          )}
          <Form
            className={clsx('flex flex-col gap-3', comparing && 'border-t border-border/60 pt-4')}
            onSubmit={(event) => {
              event.preventDefault()
              if (!busy && recovery.trim()) void send('key', recovery)
            }}
          >
            <p className={text}>{label(comparing ? 'orRecovery' : 'unlockHint')}</p>
            <Field label={label('recovery')} type="password" value={recovery} onChange={setRecovery} disabled={busy} />
            {step.kind === 'wrong_key' && <Problem>{label('wrongRecovery')}</Problem>}
            <Button type="submit" variant="secondary" disabled={busy || !recovery.trim()}>
              {label('useRecovery')}
            </Button>
          </Form>
        </>
      )}
      {(step.kind === 'waiting' || step.kind === 'confirming') && (
        <p role="status" className={text}>
          {label(step.kind === 'waiting' ? 'verifyWaiting' : 'verifyConfirming')}
        </p>
      )}
      {step.kind === 'compare' && (
        <>
          <p className={text}>{label('verifyCompare')}</p>
          <ol className="flex flex-wrap justify-center gap-3">
            {step.emoji.map(({ symbol, name }, index) => (
              <li key={index} className="flex w-16 flex-col items-center gap-1 text-center">
                <span className="text-3xl leading-none">{symbol}</span>
                <span className="text-[0.6875rem] text-secondary">{name}</span>
              </li>
            ))}
          </ol>
          <div className="flex justify-center gap-2">
            <Button variant="secondary" disabled={busy} onClick={() => void send('different')}>
              {label('noMatch')}
            </Button>
            <Button disabled={busy} onClick={() => void send('same')}>
              {label('match')}
            </Button>
          </div>
        </>
      )}
      {step.kind === 'done' && (
        <>
          <p role="status" className={text}>
            {label('verifyDone')}
          </p>
          <Button onClick={close}>{label('close')}</Button>
        </>
      )}
      <Problem>{error}</Problem>
    </Shell>
  )
}

/** The dialogs about chat accounts that any screen can open. */
export function ChatDialogs() {
  const joining = useValue(chats$.joining)
  const verifying = useValue(chats$.verifying)
  const account = useValue(chats$.accounts).find(({ id }) => id === verifying)
  return (
    <>
      {joining && <JoinDialog />}
      {account && <VerifyDialog key={account.id} account={account} />}
    </>
  )
}
