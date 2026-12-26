import { useValue } from '@legendapp/state/react'
import { LoaderCircle } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import type { ChatSignInStep } from '../../generated/protocol'
import { invoke } from '../../lib/bridge'
import { errorMessage, plainError } from '../../lib/errors'
import { onMeronServer } from '../../lib/gateway'
import { openExternal } from '../../lib/native'
import { loadChatAccounts, loadChats, openChats } from '../../states/chats'
import { Button } from '../button/Button'
import { QrCode } from '../dialog/QrCode'
import { Field } from '../field/Field'
import { Form } from '../field/Form'
import { chatText, serviceName, useChatLabels, type ChatLabel } from './labels'

const POLL_MS = 1_000

const step = (params: Record<string, string>) => invoke<ChatSignInStep>('chat.signIn', params)
const giveUp = (attempt: string) => void step({ input: 'cancel', attempt }).catch(console.error)

/** What each answer is called, and what to say if the service asks for it again. */
const FIELDS: Record<string, { label: ChatLabel; wrong: ChatLabel; type: string }> = {
  server: { label: 'server', wrong: 'wrongServer', type: 'text' },
  username: { label: 'username', wrong: 'wrongUsername', type: 'text' },
  browser: { label: 'callback', wrong: 'wrongCallback', type: 'text' },
  phone: { label: 'phone', wrong: 'wrongPhone', type: 'tel' },
  code: { label: 'code', wrong: 'wrongCode', type: 'text' },
  password: { label: 'password', wrong: 'wrongPassword', type: 'password' },
}

/** Asked for as a code, which it isn't to the user. It may be left out. */
const RECOVERY = 'recovery'
const RECOVERY_FIELD = { label: 'recovery', wrong: 'wrongRecovery', type: 'password' } as const

const fieldFor = (step: ChatSignInStep) =>
  step.kind === 'code' && step.detail === RECOVERY ? RECOVERY_FIELD : FIELDS[step.kind]

const CODE_NOTES: Record<string, ChatLabel> = {
  app: 'codeApp',
  sms: 'codeSms',
  call: 'codeCall',
  email: 'codeEmail',
  recovery: 'recoveryHint',
}

/** What a service's names for the failures people meet here mean. */
const FAILURES: [string, ChatLabel][] = [
  ['CODE_EXPIRED', 'codeExpired'],
  ['SEND_CODE_UNAVAILABLE', 'noOtherCode'],
  ['FLOOD', 'tooManyTries'],
  ['NUMBER_BANNED', 'numberBanned'],
]

function failureText(failure: unknown): string {
  const message = errorMessage(failure, '')
  const known = FAILURES.find(([name]) => message.includes(name))
  return known ? chatText(known[1]) : plainError(message)
}

/** Asks for another code, once the service would send one. */
function ResendButton({ after, disabled, onClick }: { after: number; disabled: boolean; onClick: () => void }) {
  const label = useChatLabels()
  const [left, setLeft] = useState(after)
  useEffect(() => {
    if (left <= 0) return
    const timer = setTimeout(() => setLeft(left - 1), 1_000)
    return () => clearTimeout(timer)
  }, [left])
  return (
    <Button variant="ghost" disabled={disabled || left > 0} onClick={onClick}>
      {left > 0 ? label('resendCodeIn', { seconds: left }) : label('resendCode')}
    </Button>
  )
}

/** Signs in to an account on `service`: the add-account dialog's panel for it.
 *  Mounted anew for each service; leaving it gives the attempt up. */
export function ChatSignIn({ service, onDone }: { service: string; onDone: () => void }) {
  const label = useChatLabels()
  const name = serviceName(service)
  const [current, setCurrent] = useState<ChatSignInStep | null>(null)
  const [value, setValue] = useState('')
  const [error, setError] = useState('')
  // Whether the error is more than a wrong answer, and may stay.
  const [broken, setBroken] = useState(false)
  const [busy, setBusy] = useState(false)
  // Whether another way to sign in was picked, waited for in place of the step.
  const [switching, setSwitching] = useState(false)
  // Bumped to begin again.
  const [round, setRound] = useState(0)
  // Counts the steps, for what each starts anew.
  const [steps, setSteps] = useState(0)
  const attempt = useRef('')

  const advance = (next: ChatSignInStep) => {
    if (next.kind === 'done') {
      attempt.current = ''
      void loadChatAccounts()
      void loadChats()
      onDone()
      openChats(next.attempt)
      return
    }
    attempt.current = next.attempt
    setCurrent(next)
    setSteps((count) => count + 1)
  }

  useEffect(() => {
    let closed = false
    setCurrent(null)
    setError('')
    setBroken(false)
    setValue('')
    step({ input: 'start', service }).then(
      (next) => (closed ? giveUp(next.attempt) : advance(next)),
      (failure) => !closed && setError(failureText(failure)),
    )
    return () => {
      closed = true
      if (attempt.current) giveUp(attempt.current)
      attempt.current = ''
    }
  }, [service, round])

  // The page to sign in on opens by itself, once.
  const page = current?.kind === 'browser' ? current.detail : ''
  useEffect(() => {
    if (page) openExternal(page)
  }, [page])

  // Whether the code on screen was scanned, or the page is done with; a code is
  // also replaced now and then.
  const polling = current && !busy && ['qr', 'browser'].includes(current.kind) ? current : null
  useEffect(() => {
    if (!polling || broken) return
    let closed = false
    const timer = setTimeout(() => {
      step({ input: 'poll', attempt: polling.attempt }).then(
        (next) => {
          if (closed) return
          // What was typed was for this step.
          if (next.kind !== polling.kind) {
            setValue('')
            setError('')
          }
          advance(next)
        },
        (failure) => {
          if (closed) return
          setError(failureText(failure))
          setBroken(true)
        },
      )
    }, POLL_MS)
    return () => {
      closed = true
      clearTimeout(timer)
    }
  }, [polling, broken])

  const answer = async (input: string, typed: string) => {
    if (!current || busy) return
    const from = attempt.current
    setBusy(true)
    setSwitching(input === 'qr' || input === 'browser')
    setError('')
    setBroken(false)
    try {
      const next = await step({ input, attempt: from, value: typed })
      if (attempt.current !== from) return
      if (input !== 'resend' && next.kind === current.kind && fieldFor(next) === fieldFor(current))
        setError(label(fieldFor(next)?.wrong ?? 'unsupportedStep'))
      else setValue('')
      advance(next)
    } catch (failure) {
      if (attempt.current !== from) return
      setError(failureText(failure))
      setBroken(true)
    } finally {
      setBusy(false)
      setSwitching(false)
    }
  }

  const field = current && fieldFor(current)
  const recovering = field === RECOVERY_FIELD
  const HINTS: Record<string, ChatLabel> = {
    phone: 'phoneHint',
    server: 'serverHint',
    username: 'usernameHint',
    browser: 'callbackHint',
  }
  const note =
    current && HINTS[current.kind]
      ? label(HINTS[current.kind])
      : current?.kind === 'code'
        ? label(CODE_NOTES[current.detail] ?? 'codeOther')
        : current?.kind === 'password'
          ? [
              label(service === 'matrix' ? 'plainPassword' : 'passwordNote', { service: name }),
              current.detail && label('passwordHint', { hint: current.detail }),
            ]
              .filter(Boolean)
              .join(' ')
          : ''

  if (switching || (!current && !error))
    return (
      <p role="status" className="flex items-center justify-center gap-2 py-8 text-xs text-secondary">
        <LoaderCircle size={14} aria-hidden className="shrink-0 animate-spin" />
        {label('connecting', { service: name })}
      </p>
    )

  return (
    <div>
      {current?.kind === 'qr' && (
        <div className="mt-4 flex flex-col items-center gap-4">
          <p className="text-xs leading-relaxed text-secondary">
            {label(service === 'signal' ? 'qrSignal' : 'qrTelegram')}
          </p>
          <QrCode value={current.detail} size={208} label={label('useQr')} />
        </div>
      )}
      {page && (
        <div className="mt-4 flex flex-col items-start gap-3">
          <p className="text-xs leading-relaxed text-secondary">{label('browserNote')}</p>
          <Button variant="secondary" onClick={() => openExternal(page)}>
            {label('openBrowser')}
          </Button>
        </div>
      )}
      {field && (
        <Form
          className="mt-4 flex flex-col gap-3"
          onSubmit={(event) => {
            event.preventDefault()
            void answer(current.kind === 'browser' ? 'callback' : current.kind, value)
          }}
        >
          <p className="text-xs leading-relaxed text-secondary">{note}</p>
          <Field
            key={recovering ? RECOVERY : current.kind}
            label={label(field.label)}
            type={field.type}
            value={value}
            onChange={setValue}
            disabled={busy}
          />
          <Button type="submit" disabled={busy || !value.trim()} aria-busy={busy}>
            {busy && <LoaderCircle size={14} aria-hidden className="shrink-0 animate-spin" />}
            {label('next')}
          </Button>
        </Form>
      )}
      {current && onMeronServer() && (
        <p className="mt-3 text-xs leading-relaxed text-secondary">{label('keptOnServer')}</p>
      )}
      {current && !field && current.kind !== 'qr' && (
        <p className="py-6 text-center text-xs text-secondary">{label('unsupportedStep')}</p>
      )}
      {error && (
        <p role="alert" className="mt-3 text-xs break-words text-rose-500">
          {error}
        </p>
      )}
      <div className="mt-3 flex justify-center">
        {recovering && (
          <Button variant="ghost" disabled={busy} onClick={() => void answer('code', '')}>
            {label('skipRecovery')}
          </Button>
        )}
        {current?.browser && (
          <Button variant="ghost" disabled={busy} onClick={() => void answer('browser', '')}>
            {label('useBrowser')}
          </Button>
        )}
        {current?.resend_after != null && (
          <ResendButton
            key={steps}
            after={current.resend_after}
            disabled={busy}
            onClick={() => void answer('resend', '')}
          />
        )}
        {current?.kind === 'phone' && (
          <Button variant="ghost" disabled={busy} onClick={() => void answer('qr', '')}>
            {label('useQr')}
          </Button>
        )}
        {current?.kind === 'qr' && service === 'telegram' && !error && (
          <Button variant="ghost" onClick={() => setRound(round + 1)}>
            {label('usePhone')}
          </Button>
        )}
        {error && broken && field && (
          <Button variant="secondary" disabled={busy} onClick={() => setRound(round + 1)}>
            {label('startOver')}
          </Button>
        )}
        {error && (!current || current.kind === 'qr') && (
          <Button variant="secondary" onClick={() => setRound(round + 1)}>
            {label('retry')}
          </Button>
        )}
      </div>
    </div>
  )
}
