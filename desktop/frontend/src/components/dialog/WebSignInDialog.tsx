import { useValue } from '@legendapp/state/react'
import { ExternalLink } from 'lucide-react'
import { useState } from 'react'
import { invoke } from '../../lib/bridge'
import { errorMessage } from '../../lib/errors'
import { useTranslation } from '../../lib/i18n'
import { webSignIn$, type WebSignIn } from '../../states/webSignIn'
import { Button } from '../button/Button'
import { TextInput } from '../field/Field'
import { Dialog } from './Dialog'
import { Form } from '../field/Form'

/** The web version's last step of signing in with Google or Microsoft: the
 *  provider sends the browser to a 127.0.0.1 address it can't open, and the
 *  address, pasted here, finishes the sign-in on the server. */
export function WebSignInDialog() {
  const signIn = useValue(webSignIn$)
  // Keyed by the sign-in, so the next one starts with an empty form, also
  // when the server ended this one (oauthEnded) while it was being typed.
  return signIn ? <WebSignInForm key={signIn.state} signIn={signIn} /> : null
}

function WebSignInForm({ signIn }: { signIn: WebSignIn }) {
  const { t } = useTranslation()
  const [address, setAddress] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  // Only this sign-in's: the server may have moved on to the next one while
  // this one was being finished.
  const close = () => {
    if (webSignIn$.peek()?.state === signIn.state) webSignIn$.set(null)
  }
  const cancel = () => {
    void invoke('oauth.cancelRedirect', { state: signIn.state }).catch(() => {})
    close()
  }
  const finish = () => {
    setBusy(true)
    setError('')
    invoke('oauth.completeRedirect', { url: address })
      .then(close)
      .catch((err) => setError(errorMessage(err, t('web.signIn.failed'))))
      .finally(() => setBusy(false))
  }

  return (
    <Dialog
      onClose={cancel}
      dismissible={!busy}
      closeOnBackdrop={false}
      className="flex max-w-md flex-col gap-4 p-5"
      aria-label={t('web.signIn.title')}
    >
      <h2 className="text-sm font-bold tracking-tight">{t('web.signIn.title')}</h2>
      <p className="text-sm leading-6 text-secondary">{t('web.signIn.message')}</p>
      <Button
        variant="secondary"
        size="sm"
        rightIcon={ExternalLink}
        className="self-start"
        onClick={() => window.open(signIn.url, '_blank', 'noopener')}
      >
        {t('web.signIn.open')}
      </Button>
      <Form
        className="flex flex-col gap-3"
        onSubmit={(event) => {
          event.preventDefault()
          if (address.trim() && !busy) finish()
        }}
      >
        <TextInput
          autoFocus
          placeholder="http://127.0.0.1:…"
          aria-label={t('web.signIn.address')}
          value={address}
          onChange={(event) => setAddress(event.target.value)}
          invalid={!!error}
        />
        {error && <p className="text-xs text-rose-500 select-text">{error}</p>}
        <div className="flex justify-end gap-2">
          <Button variant="secondary" size="sm" onClick={cancel} disabled={busy}>
            {t('buttons.cancel')}
          </Button>
          <Button type="submit" size="sm" disabled={busy || !address.trim()}>
            {t('web.signIn.finish')}
          </Button>
        </div>
      </Form>
    </Dialog>
  )
}
