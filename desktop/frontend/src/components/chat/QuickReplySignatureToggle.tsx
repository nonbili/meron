import { useValue } from '@legendapp/state/react'
import { accounts$ } from '../../states/accounts'
import { compose$ } from '../../states/composeState'
import {
  quickReplyDefaultSignature,
  quickReplySignature,
  quickReplySignatureOptions,
  setQuickReplySignatureKey,
  setQuickReplySignatureOff,
} from '../../states/quickReply'
import { settings$ } from '../../states/settings'
import { signatureForms } from '../../lib/signature'
import { ui$ } from '../../states/ui'
import { SignatureToggle } from '../composer/SignatureToggle'

/**
 * The quick reply's signature switch. The signature isn't in the box; it is
 * added below the reply when it is sent, and this shows that it will be. A
 * click leaves it off for this reply only; an account with several signatures
 * picks which one from a menu instead. Disabled while the box holds a saved
 * draft's own, edited or older copy, which switching on would add the current
 * one under. Not shown when the replying account has no signature to send.
 */
export function QuickReplySignatureToggle() {
  // The quick-reply helpers peek, so subscribe to what they read.
  useValue(ui$.selectedThread)
  useValue(ui$.selectedAccount)
  useValue(accounts$)
  useValue(settings$.signature)
  const key = useValue(compose$.quickReplySignatureKey)
  const off = useValue(compose$.quickReplySignatureOff)
  const unmanaged = useValue(compose$.quickReplySignatureUnmanaged)
  const chosen = quickReplySignature()
  const signature = chosen.text
  const options = quickReplySignatureOptions()
  const startsWith = quickReplyDefaultSignature().text
  if (!signature && options.length === 0) return null
  const choices =
    options.length > 1 || (options.length === 1 && !startsWith)
      ? {
          options,
          // The picked one while the account still offers it, else the one
          // the account starts with, compared as signatureForms writes it.
          selected:
            (
              options.find((option) => option.key === key) ??
              options.find((option) => signatureForms(option.html).html === chosen.html)
            )?.key ?? null,
          onSelect: (next: string | null) =>
            next === null ? setQuickReplySignatureOff(true) : setQuickReplySignatureKey(next),
        }
      : undefined
  return (
    <SignatureToggle
      size="md"
      state={unmanaged ? 'unmanaged' : off ? 'off' : 'on'}
      signature={signature}
      onChange={(on) => setQuickReplySignatureOff(!on)}
      choices={choices}
    />
  )
}
