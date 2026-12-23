import { useValue } from '@legendapp/state/react'
import { useEffect, useRef, useState } from 'react'
import type { ChatSignInStep } from '../../generated/protocol'
import { invoke } from '../../lib/bridge'
import { errorMessage } from '../../lib/errors'
import { loadChatAccounts, loadChats, openChats } from '../../states/chats'
import { Button } from '../button/Button'
import { QrCode } from '../dialog/QrCode'
import { Field } from '../field/Field'
import { Form } from '../field/Form'
import { serviceName, useChatLabels, type ChatLabel } from './labels'

const POLL_MS = 1_000

const step = (params: Record<string, string>) => invoke<ChatSignInStep>('chat.signIn', params)
const giveUp = (attempt: string) => void step({ input: 'cancel', attempt }).catch(console.error)

/** What each answer is called, and what to say if the service asks for it again. */
const FIELDS: Record<string, { label: ChatLabel; wrong: ChatLabel; type: string }> = {
  phone: { label: 'phone', wrong: 'wrongPhone', type: 'tel' },
  code: { label: 'code', wrong: 'wrongCode', type: 'text' },
  password: { label: 'password', wrong: 'wrongPassword', type: 'password' },
}

const CODE_NOTES: Record<string, ChatLabel> = { app: 'codeApp', sms: 'codeSms', call: 'codeCall', email: 'codeEmail' }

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
  // Bumped to begin again.
  const [round, setRound] = useState(0)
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
  }

  useEffect(() => {
    let closed = false
    setCurrent(null)
    setError('')
    setBroken(false)
    setValue('')
    step({ input: 'start', service }).then(
      (next) => (closed ? giveUp(next.attempt) : advance(next)),
      (failure) => !closed && setError(errorMessage(failure, '')),
    )
    return () => {
      closed = true
      if (attempt.current) giveUp(attempt.current)
      attempt.current = ''
    }
  }, [service, round])

  // Whether the code on screen was scanned; it is also replaced now and then.
  const polling = current?.kind === 'qr' ? current : null
  useEffect(() => {
    if (!polling || error) return
    let closed = false
    const timer = setTimeout(() => {
      step({ input: 'poll', attempt: polling.attempt }).then(
        (next) => !closed && advance(next),
        (failure) => !closed && setError(errorMessage(failure, '')),
      )
    }, POLL_MS)
    return () => {
      closed = true
      clearTimeout(timer)
    }
  }, [polling, error])

  const answer = async (input: string, typed: string) => {
    if (!current || busy) return
    const from = attempt.current
    setBusy(true)
    setError('')
    setBroken(false)
    try {
      const next = await step({ input, attempt: from, value: typed })
      if (attempt.current !== from) return
      if (next.kind === current.kind) setError(label(FIELDS[next.kind]?.wrong ?? 'unsupportedStep'))
      else setValue('')
      advance(next)
    } catch (failure) {
      if (attempt.current !== from) return
      setError(errorMessage(failure, ''))
      setBroken(true)
    } finally {
      setBusy(false)
    }
  }

  const field = current && FIELDS[current.kind]
  const note =
    current?.kind === 'phone'
      ? label('phoneHint')
      : current?.kind === 'code'
        ? label(CODE_NOTES[current.detail] ?? 'codeOther')
        : current?.kind === 'password'
          ? [
              label('passwordNote', { service: name }),
              current.detail && label('passwordHint', { hint: current.detail }),
            ]
              .filter(Boolean)
              .join(' ')
          : ''

  return (
    <div>
      {!current && !error && (
        <p role="status" className="py-8 text-center text-xs text-secondary">
          {label('connecting', { service: name })}
        </p>
      )}
      {current?.kind === 'qr' && (
        <div className="mt-4 flex flex-col items-center gap-4">
          <p className="text-xs leading-relaxed text-secondary">
            {label(service === 'signal' ? 'qrSignal' : 'qrTelegram')}
          </p>
          <QrCode value={current.detail} size={208} label={label('useQr')} />
        </div>
      )}
      {field && (
        <Form
          className="mt-4 flex flex-col gap-3"
          onSubmit={(event) => {
            event.preventDefault()
            void answer(current.kind, value)
          }}
        >
          <p className="text-xs leading-relaxed text-secondary">{note}</p>
          <Field
            key={current.kind}
            label={label(field.label)}
            type={field.type}
            value={value}
            onChange={setValue}
            disabled={busy}
          />
          <Button type="submit" disabled={busy || !value.trim()}>
            {label('next')}
          </Button>
        </Form>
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
