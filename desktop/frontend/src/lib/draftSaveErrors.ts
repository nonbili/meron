import { contextualErrorMessage, errorMessage } from './errors'
import { t } from './i18n'

// A draft save refused for missing credentials reaches the UI as
// "sidecar save_draft error: account needs reconnect: <id>", which a narrow
// composer footer truncates before the part that says what to do.
export function draftSaveErrorMessage(err: unknown): string {
  const fallback = t('composer.status.draftAutosaveFailed')
  if (/account needs reconnect/i.test(errorMessage(err, ''))) return t('composer.status.draftNeedsReconnect')
  return contextualErrorMessage(err, fallback)
}
