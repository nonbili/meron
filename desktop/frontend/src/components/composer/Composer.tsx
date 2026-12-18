import { useRef, useState } from 'react'
import { EditorContent } from '@tiptap/react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { settings$ } from '../../states/settings'
import { useComposer } from './useComposer'
import { ComposerHeaderFields } from './ComposerHeaderFields'
import { ComposerToolbar } from './ComposerToolbar'
import { ComposerAttachments } from './ComposerAttachments'
import { ComposerFooter } from './ComposerFooter'
import { ComposerQuote } from './ComposerQuote'
import { usePlainTextLink } from './usePlainTextLink'
import { closeMessageTab } from '../../states/compose'
import { DropOverlay } from '../chat/DropOverlay'
import { KeyChangeNote } from '../crypto/KeyChangeNote'
import { routeComposerDrop, useFileDrop } from '../../lib/useFileDrop'
import { isTyping } from '../../lib/shortcuts'
import { isSubmitShortcut } from '../../lib/submitShortcut'
import { SendTimeDialog } from '../scheduled/SendTimeDialog'
import { servedByGateway } from '../../lib/gateway'

export function Composer({ tabId }: { tabId: string }) {
  const { t } = useTranslation()
  const spellCheck = useValue(settings$.spellCheck)
  const [scheduling, setScheduling] = useState(false)
  const {
    draft,
    editor,
    focusBody,
    autoFocusText,
    textRef,
    sending,
    closingWindow,
    error,
    saveStatus,
    saveError,
    canSend,
    encryptionKeys,
    update,
    toggleRich,
    signatureState,
    accountSignature,
    switchSignature,
    signatureOptions,
    selectedSignatureKey,
    selectSignature,
    expandQuote,
    removeQuote,
    removeAttachment,
    pickAttachmentFiles,
    pickInlineImages,
    addFiles,
    handlePaste,
    handleKeyDown,
    submit,
    closeKeepingDraft,
  } = useComposer(tabId)
  const link = usePlainTextLink(textRef)

  // Two drop areas while files are dragged in: the message body, where images go
  // inline (rich text only), and the rest of the composer, which attaches them.
  // Files that can't be shown inline are attached wherever they land. The body's
  // overlay is only drawn: the drop lands on the editor, which places images
  // where they were dropped (useComposer's handleDrop). A drag that may be a
  // link (Linux) lands on the fields themselves too.
  const bodyRef = useRef<HTMLDivElement | null>(null)
  const {
    dragging: fileDragging,
    mayHoldImages,
    mayBeLink,
    dropHandlers,
  } = useFileDrop(
    (files, { handledByChild, zone }) => {
      const { inline, attach } = routeComposerDrop(files, {
        inBody: zone === 'body',
        rich: !!draft?.rich,
        handledByChild,
      })
      if (inline.length > 0) addFiles(inline, { inline: true, afterSelection: true })
      if (attach.length > 0) addFiles(attach)
    },
    {
      zoneOf: (target) => (target instanceof Node && bodyRef.current?.contains(target) ? 'body' : 'composer'),
      scope: tabId,
    },
  )

  if (!draft) return null

  const showInlineDrop = fileDragging && draft.rich && mayHoldImages
  const textareaFillsBody = !draft.rich && !draft.quote

  // In the full editor, bare Enter must always insert a newline (long-form /
  // rich body), so send is bound to Cmd/Ctrl+Enter regardless of the global
  // send-shortcut setting. Bound on the outer container so it fires from any
  // field (To/Subject/body).
  //
  // Esc closes the tab and keeps the message in Drafts, from any field too.
  // Menus, suggestion lists and dialogs inside take their Esc first
  // (useEscapeKey stops it before it gets here), and an IME keeps the one
  // that ends its composition, which WebKit reports as keyCode 229 instead of
  // isComposing. defaultPrevented is no sign of either: ProseMirror sets it on
  // every Esc in the rich-text body.
  const handleSendShortcut = (e: React.KeyboardEvent) => {
    if (scheduling) return
    // The same shortcut as every form's (see spec/forms.json).
    if (isSubmitShortcut(e)) {
      e.preventDefault()
      void submit()
      return
    }
    if (e.nativeEvent.isComposing || e.keyCode === 229) return
    if (e.key === 'Escape' && !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey) {
      e.preventDefault()
      // Not on to the app-wide Esc, which would close the conversation pane.
      e.stopPropagation()
      void closeKeepingDraft()
    }
  }

  // A press on one of the composer's own controls (the footer's switches, the
  // attachment chips, the quote's dots) leaves the focus in the field being
  // typed in, as the toolbar's buttons do. Taken by the button, it would be
  // lost when the button goes (the quote's, an attachment's ×) and in any case
  // hand the next keys to the app's single-key shortcuts — archive, delete.
  // Menus and dialogs, which take the focus themselves, keep their presses.
  const keepTypingFocus = (event: React.MouseEvent<HTMLDivElement>) => {
    if (event.button !== 0 || !(event.target instanceof Element)) return
    const control = event.target.closest('button, [role="button"], [role="switch"]')
    if (!control || !event.currentTarget.contains(control)) return
    if (control.closest('[role="dialog"], [role="menu"]')) return
    const active = control.ownerDocument.activeElement
    if (!active || !event.currentTarget.contains(active) || !isTyping(active)) return
    event.preventDefault()
  }

  return (
    <div
      data-composer=""
      inert={closingWindow || undefined}
      className="relative flex flex-1 flex-col overflow-hidden bg-chat"
      onKeyDown={handleSendShortcut}
      onMouseDown={keepTypingFocus}
      {...dropHandlers}
    >
      <ComposerHeaderFields
        draft={draft}
        update={update}
        focusTo={!focusBody}
        onFocusBody={() => {
          if (draft.rich) {
            if (!editor || editor.isDestroyed) return false
            editor.view.focus()
            return editor.view.hasFocus()
          }
          const body = textRef.current
          body?.focus()
          return !!body && body.ownerDocument.activeElement === body
        }}
      />

      {draft.rich && editor && <ComposerToolbar editor={editor} />}

      {/* Body */}
      <div ref={bodyRef} className="relative flex min-h-0 flex-1 flex-col">
        {/* Without a quote the plain-text textarea is the only scroll owner.
            It can shrink with the pane and holds the padding, so its scrollbar
            sits at the pane edge and spans the full body height.
            With a folded quote the body uses content rows rather than filling
            the pane; clicking the space below still writes into the body. */}
        <div
          className={`min-h-0 flex-1 ${textareaFillsBody ? 'flex flex-col overflow-hidden' : 'overflow-y-auto px-4 py-3'}${draft.quote ? ' [&_.tiptap-body]:min-h-[4.5em]' : ''}`}
          onKeyDown={handleKeyDown}
          onMouseDown={(event) => {
            if (!draft.quote || event.target !== event.currentTarget) return
            event.preventDefault()
            if (draft.rich) {
              editor?.commands.focus('end')
            } else {
              const body = textRef.current
              body?.focus()
              body?.setSelectionRange(body.value.length, body.value.length)
            }
          }}
        >
          {draft.rich ? (
            <EditorContent editor={editor} />
          ) : (
            <textarea
              ref={textRef}
              autoFocus={autoFocusText}
              value={draft.text}
              onChange={(e) => update({ text: e.target.value })}
              onKeyDown={link.onKeyDown}
              onPaste={(event) => {
                // Images first: a paste they take isn't linked (the hook checks).
                handlePaste(event)
                link.onPaste(event)
              }}
              placeholder={t('composer.placeholders.message')}
              spellCheck={spellCheck}
              rows={draft.quote ? Math.max(3, draft.text.split('\n').length + 1) : undefined}
              className={`${textareaFillsBody ? 'min-h-0 flex-1 px-4 py-3' : 'min-h-[4.5em]'} block w-full resize-none bg-transparent text-[calc(0.875rem*var(--me-message-scale))] leading-relaxed text-primary placeholder-secondary outline-none`}
            />
          )}
          {/* A decrypted original's quote stays out while encryption is off: it
              won't be sent, so it isn't offered for unfolding either. */}
          {draft.quote && !(draft.sensitiveSource && !draft.encrypt) && (
            <ComposerQuote onExpand={expandQuote} onRemove={removeQuote} />
          )}
          {!draft.quote && draft.quoteWithheld && (
            <p className="mt-2 text-xs leading-snug text-secondary">{t('crypto.quoteWithheld')}</p>
          )}
        </div>
        {showInlineDrop && <DropOverlay kind="inline" className="inset-2" passThrough />}
      </div>

      {showInlineDrop && (
        <div className="relative mx-2 mb-1 h-16 shrink-0">
          <DropOverlay className="inset-0" />
        </div>
      )}

      <ComposerAttachments attachments={draft.attachments} onRemove={removeAttachment} />

      {error && <p className="shrink-0 px-4 pb-1 text-[0.6875rem] font-medium text-rose-500">{error}</p>}

      {draft.encrypt && <KeyChangeNote accountId={draft.accountId} changed={encryptionKeys?.changed ?? []} />}

      <ComposerFooter
        rich={draft.rich}
        sending={sending}
        saveStatus={error ? 'idle' : saveStatus}
        saveError={saveError}
        canSend={canSend}
        encryption={
          draft.encrypt !== undefined || encryptionKeys?.enabled
            ? {
                keys: encryptionKeys,
                on: !!draft.encrypt,
                sensitive: draft.sensitiveSource,
                bodyIsDecrypted: !!draft.decryptedInBody,
                encryptedDraft: !!draft.encryptedDraft,
                offByUser: !!draft.encryptOffByUser,
                hasRecipients: !!(draft.to + draft.cc + draft.bcc).trim(),
                // Switched off on purpose, it stays off, and the sign switch's
                // state is saved with the draft, which is what keeps it off when
                // the draft is reopened.
                onChange: (on: boolean, byUser?: boolean) => {
                  if (on) return update({ encrypt: true, encryptOffByUser: undefined })
                  if (!byUser) return update({ encrypt: false })
                  const pinSign =
                    draft.sign === undefined && encryptionKeys?.enabled && !encryptionKeys.own_key_unusable
                  update({
                    encrypt: false,
                    encryptOffByUser: true,
                    ...(pinSign ? { sign: !!encryptionKeys.sign_plain } : {}),
                  })
                },
              }
            : undefined
        }
        signing={
          // Only an account whose key is in use can sign; a draft already set
          // to sign keeps the switch to turn that off, or the core would
          // refuse to send it.
          encryptionKeys && ((encryptionKeys.enabled && !encryptionKeys.own_key_unusable) || draft.sign === true)
            ? {
                on: draft.sign ?? !!encryptionKeys.sign_plain,
                encrypted: !!draft.encrypt,
                onChange: (on: boolean) => update({ sign: on }),
              }
            : undefined
        }
        signature={
          // No switch for an account without a signature this body can carry
          // (an image-only one has no plaintext form), unless the body still
          // holds one this app tracks (a From change takes that out anyway).
          // An account with several signatures, or one it doesn't start with,
          // picks from a menu instead.
          signatureState &&
          ((draft.rich ? accountSignature.html : accountSignature.text) ||
            signatureState === 'on' ||
            signatureOptions.length > 0)
            ? {
                state: signatureState,
                text: (signatureState === 'on' && draft.signature?.text) || accountSignature.text,
                onChange: switchSignature,
                choices:
                  signatureOptions.length > 1 || (signatureOptions.length === 1 && !accountSignature.html)
                    ? { options: signatureOptions, selected: selectedSignatureKey, onSelect: selectSignature }
                    : undefined,
              }
            : undefined
        }
        onPickFiles={() => void pickAttachmentFiles()}
        onPickInlineImages={() => void pickInlineImages()}
        onToggleRich={toggleRich}
        onDiscard={() => void closeMessageTab(tabId)}
        onSubmit={() => void submit()}
        onSchedule={
          // The multi-user gateway runs no scheduler: mail kept to send later would never go.
          servedByGateway() ? undefined : (time) => (time === undefined ? setScheduling(true) : void submit(time))
        }
      />
      {scheduling && (
        <SendTimeDialog
          onClose={() => setScheduling(false)}
          onConfirm={(time) => {
            setScheduling(false)
            void submit(time)
          }}
        />
      )}
      {fileDragging && !showInlineDrop && <DropOverlay passThrough={mayBeLink} />}
      {link.dialog}
    </div>
  )
}
