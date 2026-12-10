/** A daily range, in local "HH:MM" times, during which new mail raises no OS
 * notification. The `quiet_hours` setting holds a list of them, each switched
 * on or off on its own; the core (meron-core/src/quiet_hours.rs) marks an
 * arrival inside any enabled one quiet. */
export type QuietRange = {
  enabled: boolean
  start: string
  end: string
}

/** What "Add range" starts from: a night. */
export const NEW_QUIET_RANGE: QuietRange = { enabled: true, start: '22:00', end: '07:00' }

const TIME = /^([01]\d|2[0-3]):[0-5]\d$/

export function isQuietHoursTime(value: unknown): value is string {
  return typeof value === 'string' && TIME.test(value)
}

function parseQuietRange(value: unknown): QuietRange | null {
  if (!value || typeof value !== 'object') return null
  const { enabled, start, end } = value as Record<string, unknown>
  if (typeof enabled !== 'boolean' || !isQuietHoursTime(start) || !isQuietHoursTime(end)) return null
  return { enabled, start, end }
}

/** A stored value, or null when it is not a list; malformed ranges are dropped. */
export function parseQuietHours(value: unknown): QuietRange[] | null {
  if (!Array.isArray(value)) return null
  return value.map(parseQuietRange).filter((range): range is QuietRange => range !== null)
}
