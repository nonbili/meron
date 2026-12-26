import { t } from './i18n'

// Wails can reject backend calls with a plain string, not an Error, so callers
// should normalize unknown failures before showing them in the UI.
export function errorMessage(err: unknown, fallback: string): string {
  if (err instanceof Error && err.message) return err.message
  if (typeof err === 'string' && err.trim()) return err
  if (
    err &&
    typeof err === 'object' &&
    'message' in err &&
    typeof (err as { message?: unknown }).message === 'string'
  ) {
    return (err as { message: string }).message
  }
  return fallback
}

// The usual ways a connection to a mail server fails, as the engine and the
// servers word them. The first match counts.
const REASONS: [RegExp, string][] = [
  [/network (?:is )?(?:unreachable|down)|no route to host|host is (?:down|unreachable)/i, 'errors.offline'],
  [/dns lookup|failed to lookup address|name or service not known|no such host/i, 'errors.serverNotFound'],
  [/connection refused/i, 'errors.refused'],
  [
    /\bauthenticationfailed\b|authentication (?:failed|failure|unsuccessful)|login failed|invalid (?:login|credentials)|username and password not accepted/i,
    'errors.signIn',
  ],
  [/timed? ?out|\btimeout\b/i, 'errors.timeout'],
]

const ENGINE_PREFIX = /^sidecar \S+ error: /

// What the plain messages shown lately stood in for.
const originals = new Map<string, string>()

function plain(message: string, original: string): string {
  if (message === original) return message
  console.error('Error:', original)
  originals.delete(message)
  originals.set(message, original)
  if (originals.size > 20) originals.delete(originals.keys().next().value!)
  return message
}

function plainReason(detail: string): string {
  const reason = REASONS.find(([pattern]) => pattern.test(detail))
  return reason ? t(reason[1]) : detail.replace(ENGINE_PREFIX, '')
}

/** `detail` in plain words when it is a failure people meet, and otherwise as
 * it came, without the engine's own prefix. */
export function plainError(detail: string): string {
  return plain(plainReason(detail), detail)
}

/** The technical text behind a message from [plainError] or
 * [contextualErrorMessage], if it was reworded. */
export function errorDetails(message: string): string | undefined {
  return originals.get(message)
}

export function contextualErrorMessage(err: unknown, fallback: string): string {
  const detail = errorMessage(err, fallback)
  return detail === fallback ? fallback : plain(`${fallback}: ${plainReason(detail)}`, `${fallback}: ${detail}`)
}
