import { t } from './i18n'
import { openedProfile } from './profileStorage'
import { showToast } from '../states/ui'

/** Tells what came of the last profile, as the page opens on this one. */
export function tellProfileNotice() {
  const notice = openedProfile()?.notice
  if (notice?.kind === 'signed_out') showToast(t('profiles.signedOut', { server: notice.server }), 'error')
  else if (notice?.kind === 'could_not_open') showToast(t('profiles.failed'), 'error')
}
