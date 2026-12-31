import { useValue } from '@legendapp/state/react'
import { Paperclip } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { isTyping } from '../../lib/shortcuts'
import { replyQuoteWithheld } from '../../states/compose'
import { compose$ } from '../../states/composeState'
import { isQuickReplyBlank, scheduleQuickReplyDraftSave, setQuickReplySign } from '../../states/quickReply'
import { sendShortcutLabel, settings$ } from '../../states/settings'
import { useQuickReply } from './useQuickReply'
import { IconButton } from '../button/IconButton'
import { usePlainTextLink } from '../composer/usePlainTextLink'
import { COMPOSER_TEXT, ComposerBox, SendButton } from './ComposerBox'
import { QuickReplyActions } from './QuickReplyActions'
import { QuickReplyAttachments } from './QuickReplyAttachments'
import { QuickReplyChosen } from './QuickReplyChosen'
import { QuickReplyFrom } from './QuickReplyFrom'
import { QuickReplyRecipients } from './QuickReplyRecipients'
import { QuickReplySignatureToggle } from './QuickReplySignatureToggle'
import {
  chosenReplyTarget,
  quickReplyEncrypts,
  quickReplyFromState,
  quickReplyHoldsEncryptedDraft,
  quickReplyRecipients,
  quickReplySigns,
  quickReplyTarget,
} from '../../states/composeReply'
import { EncryptToggle, encryptionBlocksSend, recipientAddresses, useRecipientKeys } from '../crypto/EncryptToggle'
import { SignToggle } from '../crypto/SignToggle'

export function QuickReplyComposer() {
  const { t } = useTranslation()
  const spellCheck = useValue(settings$.spellCheck)
  const {
    composer,
    composerAttachments,
    sendShortcut,
    sendingReply,
    textareaRef,
    handleSendReply,
    pickAttachmentFiles,
    handleComposerPaste,
    handleComposerKeyDown,
  } = useQuickReply()

  // Whether the box is blank is peeked rather than subscribed, but `composer`
  // is rendered below, so every keystroke re-renders this and re-evaluates it.
  const target = useValue(quickReplyTarget)
  const link = usePlainTextLink(textareaRef, target?.thread_id)
  const { to, cc, bcc } = useValue(quickReplyRecipients)
  const encrypt = useValue(quickReplyEncrypts)
  const sign = useValue(quickReplySigns)
  const offByUser = useValue(() => {
    const choice = compose$.quickReplyEncrypt.get()
    return !!target && choice?.threadId === target.thread_id && !choice.on && !!choice.byUser
  })
  const from = useValue(() => quickReplyFromState().selected?.email)
  const keys = useRecipientKeys(target?.account_id ?? '', recipientAddresses(to, cc, bcc), from)
  const encryptedDraft = useValue(() => quickReplyHoldsEncryptedDraft(target?.thread_id))
  const sensitive = target?.crypto?.encrypted ? ('reply' as const) : undefined
  // Subscribed so the tooltip follows the setting; the helper peeks.
  useValue(settings$.quoteReplies)
  const chosen = useValue(() => chosenReplyTarget(target?.thread_id))
  const quoteWithheld = replyQuoteWithheld(target, !!chosen)
  const blocked = encryptionBlocksSend(encrypt, keys)
  const canSend = !sendingReply && !isQuickReplyBlank() && !blocked

  return (
    // The footer floats over the message list (MessagePane) and paints nothing
    // of its own, so the conversation runs on behind it and messages scroll off
    // under the box; MessagePane fades what shows around it.
    <footer className="px-3 pb-3 pt-1 flex flex-col items-center justify-center">
      <ComposerBox input={textareaRef}>
        {chosen && <QuickReplyChosen message={chosen} encrypt={encrypt} withheld={quoteWithheld} />}
        <QuickReplyAttachments
          attachments={composerAttachments}
          // Removed from the keyboard, the × takes the focus with it: back to the text.
          onRemoved={() => {
            if (!isTyping(document.activeElement)) textareaRef.current?.focus()
          }}
        />

        <textarea
          ref={textareaRef}
          value={composer}
          onChange={(event) => {
            compose$.composer.set(event.target.value)
            if (!isQuickReplyBlank()) scheduleQuickReplyDraftSave()
          }}
          placeholder={t('composer.placeholders.quickMessage')}
          rows={1}
          spellCheck={spellCheck}
          className={COMPOSER_TEXT}
          onKeyDown={(event) => {
            if (!link.onKeyDown(event)) void handleComposerKeyDown(event)
          }}
          onPaste={(event) => {
            // Images first: a paste they take isn't linked (the hook checks).
            handleComposerPaste(event)
            link.onPaste(event)
          }}
        />
        {link.dialog}

        {/* From and To are both single-address disclosures, kept to one line:
            the recipients sit against the send button, and the send-as address
            follows the buttons on the left, where it is the first to truncate
            when the pane narrows — recipients change from thread to thread. */}
        <div data-tooltip-delay="150" className="-mb-1 flex w-full min-w-0 items-center gap-1">
          <IconButton
            icon={Paperclip}
            iconSize={16}
            size="md"
            radius="xl"
            label={t('composer.actions.attachFiles')}
            onClick={() => void pickAttachmentFiles()}
          />
          <QuickReplyActions canSend={canSend} onSchedule={(time) => void handleSendReply(time)} />
          {target && (
            <EncryptToggle
              key={target.thread_id}
              // The full composer's size, so the two look alike.
              size="md"
              keys={keys}
              hasRecipients={!!(to || cc).trim()}
              on={encrypt}
              sensitive={sensitive}
              // A draft saved encrypted may quote decrypted mail in its text:
              // it is only switched to plain on purpose.
              encryptedDraft={encryptedDraft}
              // Switched off for this reply (signed only, say): coming back to
              // the thread must not turn it on again by itself.
              offByUser={offByUser}
              quoteWithheld={quoteWithheld}
              onChange={(on, byUser) => {
                const optOut = !on && !!byUser
                compose$.quickReplyEncrypt.set({
                  threadId: target.thread_id,
                  on,
                  draft: encryptedDraft || undefined,
                  byUser: optOut || undefined,
                })
                // Switched back on: the saved copy may be plain by now (a
                // draft loaded encrypted, switched off and autosaved), and the
                // encryption watcher skips such drafts.
                if (on && byUser && !isQuickReplyBlank()) scheduleQuickReplyDraftSave()
                if (!optOut) return
                // Switched off on purpose, the sign switch's state is saved with
                // the draft, which is what brings the opt-out back when it is
                // reopened.
                if (sign === undefined && keys?.enabled && !keys.own_key_unusable)
                  setQuickReplySign(target.thread_id, !!keys.sign_plain)
                else if (!isQuickReplyBlank()) scheduleQuickReplyDraftSave()
              }}
            />
          )}
          {/* Only a usable key can sign; a reply already set to sign (a
              draft saved before the key became unusable) keeps the switch to
              turn that off, or the core would refuse to send it. */}
          {target && keys && ((keys.enabled && !keys.own_key_unusable) || sign === true) && (
            <SignToggle
              size="md"
              on={sign ?? !!keys.sign_plain}
              encrypted={encrypt}
              onChange={(on) => setQuickReplySign(target.thread_id, on)}
            />
          )}
          <QuickReplySignatureToggle />
          <QuickReplyFrom />
          <div className="ml-auto flex min-w-0 shrink items-center">
            <QuickReplyRecipients />
          </div>
          <SendButton
            label={
              sendingReply
                ? t('composer.status.sending')
                : t('composer.actions.sendMessageWithShortcut', { shortcut: sendShortcutLabel(sendShortcut) })
            }
            sending={sendingReply}
            disabled={!canSend}
            onClick={() => void handleSendReply()}
          />
        </div>
      </ComposerBox>
    </footer>
  )
}
