import { useMemo, useState } from 'react'
import { errorDetails } from '../../lib/errors'
import { useTranslation } from '../../lib/i18n'

/** The technical text behind a plain error message, folded away. */
export function ErrorDetails({ message }: { message: string }) {
  const { t } = useTranslation()
  const [shownFor, setShownFor] = useState('')
  // Read once: a later error can come to the same plain words.
  const details = useMemo(() => errorDetails(message), [message])
  if (!details) return null
  const shown = shownFor === message
  return (
    <>
      <button
        type="button"
        aria-expanded={shown}
        className="ms-1.5 cursor-pointer underline underline-offset-2 opacity-80 hover:opacity-100"
        onClick={() => setShownFor(shown ? '' : message)}
      >
        {t('updates.details')}
      </button>
      {shown && <span className="mt-1 block font-mono font-normal break-words select-text opacity-80">{details}</span>}
    </>
  )
}
