import { CircleAlert, Clock } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { clsx } from '../../lib/utils'
import { openScheduled, useScheduledSummary } from '../../states/scheduled'
import { ui$ } from '../../states/ui'
import { IconButton } from '../button/IconButton'
import { railIndicator, railTileShape } from '../sidenav/SortableRailItems'
import { useScheduledTranslation } from './labels'

/**
 * Opens the Scheduled view. Shown only while something is scheduled, so its
 * presence is itself the reminder that mail is waiting to go out: a rail tile
 * above the calendar's, or a header button when the rail is hidden. It stays
 * while the view is open, so sending the last message doesn't pull it away.
 */
export function ScheduledMailButton({
  variant = 'header',
  className,
}: {
  variant?: 'rail' | 'header'
  className?: string
}) {
  const scheduled = useScheduledTranslation()
  const open = useValue(ui$.scheduledOpen)
  const { count, attention } = useScheduledSummary()
  if (count === 0 && !open) return null
  const label = scheduled(attention ? 'attention' : 'title')
  if (variant === 'header')
    return (
      <IconButton
        icon={attention ? CircleAlert : Clock}
        iconSize={16}
        label={label}
        size="md"
        radius="lg"
        active={open}
        className={clsx(attention && '!text-rose-500', className)}
        onClick={openScheduled}
      />
    )
  return (
    <div className={clsx('relative flex w-full justify-center group', className)}>
      {railIndicator(open)}
      <div className="relative">
        <button
          type="button"
          className={`flex h-10 w-10 items-center justify-center cursor-pointer ${railTileShape(open)} ${
            open
              ? 'bg-accent text-accent-label'
              : 'bg-sidenav-ink/10 text-sidenav-ink/60 group-hover:bg-sidenav-ink/20 group-hover:text-sidenav-ink'
          }`}
          onClick={openScheduled}
          title={label}
          aria-label={label}
          aria-current={open ? 'page' : undefined}
        >
          <Clock size={19} />
        </button>
        {count > 0 && (
          <span
            className={`pointer-events-none absolute -top-1 -right-1 flex h-4.5 min-w-4.5 items-center justify-center rounded-full px-1.5 text-[0.625rem] font-semibold leading-none ring-2 ring-sidenav ${
              attention ? 'bg-rose-500 text-white' : 'bg-sidenav-ink/55 text-sidenav'
            }`}
            aria-hidden="true"
          >
            {attention ? '!' : count > 99 ? '99+' : count}
          </span>
        )}
      </div>
    </div>
  )
}
