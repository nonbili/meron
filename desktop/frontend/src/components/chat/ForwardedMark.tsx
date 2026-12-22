import { Forward } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'

/** Beside the time of a message the user forwarded, here or in another client. */
export function ForwardedMark({ size }: { size: number }) {
  const { t } = useTranslation()
  return (
    <span role="img" title={t('chat.forwarded')} aria-label={t('chat.forwarded')}>
      <Forward size={size} />
    </span>
  )
}
