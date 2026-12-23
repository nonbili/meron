import { MessageCircle } from 'lucide-react'

// The marks are from Simple Icons (CC0), as a disc that also reads at badge size.
const TELEGRAM =
  'M11.944 0A12 12 0 0 0 0 12a12 12 0 0 0 12 12 12 12 0 0 0 12-12A12 12 0 0 0 12 0a12 12 0 0 0-.056 0zm4.962 7.224c.1-.002.321.023.465.14a.506.506 0 0 1 .171.325c.016.093.036.306.02.472-.18 1.898-.962 6.502-1.36 8.627-.168.9-.499 1.201-.82 1.23-.696.065-1.225-.46-1.9-.902-1.056-.693-1.653-1.124-2.678-1.8-1.185-.78-.417-1.21.258-1.91.177-.184 3.247-2.977 3.307-3.23.007-.032.014-.15-.056-.212s-.174-.041-.249-.024c-.106.024-1.793 1.14-5.061 3.345-.48.33-.913.49-1.302.48-.428-.008-1.252-.241-1.865-.44-.752-.245-1.349-.374-1.297-.789.027-.216.325-.437.893-.663 3.498-1.524 5.83-2.529 6.998-3.014 3.332-1.386 4.025-1.627 4.476-1.635z'
const SIGNAL =
  'M12 2.25a9.75 9.75 0 0 0-8.539 14.459c.074.134.1.292.064.441l-1.013 4.338 4.338-1.013a.62.62 0 0 1 .441.064A9.7 9.7 0 0 0 12 21.75c5.385 0 9.75-4.365 9.75-9.75S17.385 2.25 12 2.25'

/** A chat service's own mark. */
export function ServiceIcon({ service, size = 16 }: { service: string; size?: number }) {
  if (service === 'telegram')
    return (
      <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
        <circle cx="12" cy="12" r="11.5" fill="#fff" />
        <path fill="#26A5E4" d={TELEGRAM} />
      </svg>
    )
  if (service === 'signal')
    return (
      <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
        <circle cx="12" cy="12" r="12" fill="#3A76F0" />
        <path fill="#fff" d={SIGNAL} transform="translate(4.2 4.2) scale(.65)" />
      </svg>
    )
  return <MessageCircle size={size} className="text-accent" />
}

/** The mark in the corner of an account's picture; its parent is `relative`. */
export function ServiceBadge({ service }: { service: string }) {
  return (
    <span className="pointer-events-none absolute -right-1 -bottom-1 flex rounded-full bg-sidenav ring-2 ring-sidenav">
      <ServiceIcon service={service} size={16} />
    </span>
  )
}
