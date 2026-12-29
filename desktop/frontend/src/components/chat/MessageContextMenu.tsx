import {
  CheckSquare,
  Copy,
  Download,
  FileCode,
  ExternalLink,
  FilePen,
  Forward,
  Globe,
  Languages,
  Link2,
  Mail,
  MailOpen,
  MessagesSquare,
  Reply,
  ReplyAll,
  Printer,
  Quote,
  SquarePen,
  Star,
  Trash2,
} from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { useState } from 'react'
import { mailHtmlToText } from '../../lib/html'
import {
  canShowTranslateAction,
  getMessageTranslationState,
  toggleMessageTranslation,
  translatableText,
  translatedBodyOf,
  translation$,
} from '../../states/translation'
import { useTranslation } from '../../lib/i18n'
import {
  openMessageTab,
  editAsNewMessage,
  forwardMessage,
  openDraftCompose,
  quoteSelectionInReply,
  replyAllToMessage,
} from '../../states/compose'
import { mayQuoteSelection } from '../../states/composeQuote'
import { messageCanReplyAll } from '../../states/composeReply'
import { canChooseReplyTarget, chooseReplyTarget } from '../../states/quickReply'
import { printMail } from '../../lib/printMail'
import { copyAttachmentImage, downloadAttachment, saveMessageAsEml, showMessageSource } from '../../states/mail'
import { markMessageReadState, starMessage } from '../../states/mailFlags'
import { isDraftFolder } from '../../states/mailFolders'
import { isLocalSendId } from '../../states/pendingSends'
import { reactToMessage, shownReactions } from '../../states/reactions'
import { deleteMessage } from '../../states/mailMoves'
import { copyText, openExternal } from '../../lib/native'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { MenuItem } from '../menu/MenuItem'
import { MenuSection, MenuSections } from '../menu/MenuSections'
import type { MessageContextMenuState } from '../../states/thread'
import type { Message } from '../../types'
import { EmojiPicker } from './EmojiPicker'
import { ReactionPicker } from './ReactionPicker'
import { useConversationMode } from './useMessageView'

// Right-click menu for a message (or a link inside it). Clamps itself inside the
// viewport on mount since clientX/clientY can land near the right/bottom edge.
export function MessageContextMenu({
  state,
  isRSS,
  headerOnly = false,
  onClose,
  onSelectMessage,
  onMessageChange,
  onReply,
  onPrint,
  onDeleted,
  onMarkRead,
  onOpenThread,
  htmlView,
}: {
  state: MessageContextMenuState
  isRSS: boolean
  /** The message carries headers only (a starred-list row): hide the actions
   * that need its body (forward / edit as new). */
  headerOnly?: boolean
  onClose: () => void
  onSelectMessage?: (message: Message) => void
  /** Hears the read and star changes the menu makes once they succeed, for a
   * holder of its own copy of the message (a reader tab), which the thread's
   * update can miss. */
  onMessageChange?: (patch: Partial<Message>) => void
  /** Offers Reply, where no quick reply sits under the message (a reader tab). */
  onReply?: () => void
  /** Prints in place of the default, for a caller that knows more about it
   * (a reader tab and the remote content it shows). */
  onPrint?: () => void
  onDeleted?: () => void
  /** Marks it read in place of the default, for a list that counts its copies
   * in other folders as well. */
  onMarkRead?: () => void
  /** Offers to open its thread, where the message is shown outside of it. */
  onOpenThread?: () => void
  /** Whether the message is shown as HTML, for a caller with a view mode of
   * its own (a reader tab); otherwise the account's conversation mode. */
  htmlView?: boolean
}) {
  const { t } = useTranslation()
  // Here rather than in the picker: the menu is placed again as it renders, so
  // the larger picker stays on screen.
  const [allEmoji, setAllEmoji] = useState(false)
  const reacted = useValue(() => shownReactions(state.message).flatMap((r) => (r.outgoing ? [r.emoji] : [])))
  const conversationMode = useConversationMode(state.message.account_id)
  const showsHtml = htmlView ?? conversationMode === 'html'
  const isDraft = isDraftFolder(state.message.folder_id, state.message.account_id)
  const unsent = isLocalSendId(state.message.id)
  const translationStatus = useValue(translation$.status)
  const translationStates = useValue(translation$.states)
  const translationState = getMessageTranslationState(state.message, translationStates)
  const showTranslateMenuItem =
    !headerOnly &&
    !state.message.body_missing &&
    canShowTranslateAction(translationStatus) &&
    translatableText(state.message).length > 0 &&
    translatedBodyOf(translationState) === null
  const linkItems = state.linkUrl && (
    <>
      <MenuItem
        icon={<ExternalLink size={13} className="text-accent" />}
        label={t('chat.actions.openLink')}
        onClick={() => {
          openExternal(state.linkUrl!)
          onClose()
        }}
      />
      <MenuItem
        icon={<Link2 size={13} className="text-accent" />}
        label={t('chat.actions.copyLinkAddress')}
        onClick={() => {
          copyText(state.linkUrl!).catch(() => undefined)
          onClose()
        }}
      />
    </>
  )
  return (
    <FloatingContextMenu
      x={state.x}
      y={state.y}
      onClose={onClose}
      overlay
      overlayClassName="fixed inset-0 z-[60]"
      // Scrolls rather than running off a short window.
      className="fixed z-[61] max-h-[calc(100vh-1rem)] min-w-[180px] overflow-y-auto bg-header shadow-xl"
    >
      {allEmoji ? (
        <EmojiPicker
          label={t('chat.actions.react')}
          taken={reacted}
          note={t('chat.reactNote')}
          onClose={onClose}
          onPick={(emoji) => reactToMessage(state.message, emoji)}
        />
      ) : state.selection ? (
        <MenuSections>
          {/* On macOS right-clicking a link also selects its text: offer both. */}
          <MenuSection>{linkItems}</MenuSection>
          <MenuSection>
            <MenuItem
              icon={<Copy size={13} className="text-accent" />}
              label={t('common.copy')}
              onClick={() => {
                copyText(state.selection!).catch(() => undefined)
                onClose()
              }}
            />
            {!isDraft && !isRSS && mayQuoteSelection(state.message) && (
              <MenuItem
                icon={<Quote size={13} className="text-accent" />}
                label={t('chat.actions.quoteInReply')}
                onClick={() => {
                  const { message, selection } = state
                  onClose()
                  quoteSelectionInReply(message, selection!)
                }}
              />
            )}
          </MenuSection>
        </MenuSections>
      ) : state.linkUrl || state.image ? (
        <MenuSections>
          <MenuSection>{linkItems}</MenuSection>
          {/* A linked picture offers both. */}
          <MenuSection>
            {state.image && (
              <>
                <MenuItem
                  icon={<Download size={13} className="text-accent" />}
                  label={t('chat.actions.saveImage')}
                  onClick={() => {
                    const image = state.image!
                    onClose()
                    void downloadAttachment({
                      ...image,
                      mime: image.mime ?? state.message.attachments?.find((att) => att.key === image.key)?.mime,
                    })
                  }}
                />
                <MenuItem
                  icon={<Copy size={13} className="text-accent" />}
                  label={t('chat.actions.copyImage')}
                  onClick={() => {
                    const image = state.image!
                    onClose()
                    void copyAttachmentImage(image)
                  }}
                />
              </>
            )}
          </MenuSection>
        </MenuSections>
      ) : state.reactOnly ? (
        <ReactionPicker message={state.message} onClose={onClose} onMore={() => setAllEmoji(true)} />
      ) : (
        <MenuSections>
          <MenuSection>
            {state.message.can_react && (
              <ReactionPicker message={state.message} onClose={onClose} onMore={() => setAllEmoji(true)} />
            )}
          </MenuSection>
          <MenuSection>
            {(isDraft || !state.hideOpenInNewTab) && (
              <MenuItem
                icon={
                  isDraft ? (
                    <SquarePen size={13} className="text-accent" />
                  ) : (
                    <ExternalLink size={13} className="text-accent" />
                  )
                }
                label={isDraft ? t('chat.actions.openDraft') : t('threads.actions.openInNewTab')}
                onClick={() => {
                  if (isDraft) {
                    void openDraftCompose(state.message)
                  } else {
                    openMessageTab(state.message)
                  }
                  onClose()
                }}
              />
            )}
            {onOpenThread && (
              <MenuItem
                icon={<MessagesSquare size={13} className="text-accent" />}
                label={t('people.openThread')}
                onClick={() => {
                  onClose()
                  onOpenThread()
                }}
              />
            )}
            {isRSS && state.message.link && (
              <>
                <MenuItem
                  icon={<Globe size={13} className="text-accent" />}
                  label={t('chat.actions.openLink')}
                  onClick={() => {
                    openExternal(state.message.link!)
                    onClose()
                  }}
                />
                <MenuItem
                  icon={<Link2 size={13} className="text-accent" />}
                  label={t('chat.actions.copyLinkAddress')}
                  onClick={() => {
                    copyText(state.message.link!).catch(() => undefined)
                    onClose()
                  }}
                />
              </>
            )}
            {onSelectMessage && (
              <MenuItem
                icon={<CheckSquare size={13} className="text-accent" />}
                label={t('buttons.select', { defaultValue: 'Select' })}
                onClick={() => {
                  onSelectMessage(state.message)
                  onClose()
                }}
              />
            )}
          </MenuSection>
          <MenuSection>
            <MenuItem
              icon={
                state.message.unread ? (
                  <MailOpen size={13} className="text-accent" />
                ) : (
                  <Mail size={13} className="text-accent" />
                )
              }
              label={state.message.unread ? t('threads.actions.markAsRead') : t('threads.actions.markAsUnread')}
              onClick={() => {
                const message = state.message
                onClose()
                if (message.unread && onMarkRead) return onMarkRead()
                // Only once it took: a failed change is rolled back in the
                // conversation, and a copy patched ahead would keep it.
                void markMessageReadState(message, message.unread).then(() =>
                  onMessageChange?.({ unread: !message.unread }),
                )
              }}
            />
            <MenuItem
              icon={
                <Star size={13} className={state.message.starred ? 'fill-amber-500 text-amber-500' : 'text-accent'} />
              }
              label={state.message.starred ? t('chat.unstar') : t('chat.star')}
              onClick={() => {
                const message = state.message
                onClose()
                void starMessage(message, !message.starred).then(() => onMessageChange?.({ starred: !message.starred }))
              }}
            />
          </MenuSection>
          <MenuSection>
            {onReply && !isDraft && !isRSS && (
              <MenuItem
                icon={<Reply size={13} className="text-accent" />}
                label={t('chat.actions.reply')}
                onClick={() => {
                  onClose()
                  onReply()
                }}
              />
            )}
            {!onReply && !isRSS && !headerOnly && canChooseReplyTarget(state.message) && (
              <MenuItem
                icon={<Reply size={13} className="text-accent" />}
                label={t('chat.actions.reply')}
                onClick={() => {
                  const message = state.message
                  onClose()
                  chooseReplyTarget(message)
                }}
              />
            )}
            {!isDraft && !isRSS && messageCanReplyAll(state.message) && (
              <MenuItem
                icon={<ReplyAll size={13} className="text-accent" />}
                label={t('chat.actions.replyAll')}
                onClick={() => {
                  const message = state.message
                  onClose()
                  replyAllToMessage(message)
                }}
              />
            )}
            {!isDraft && !isRSS && !headerOnly && (
              <MenuItem
                icon={<Forward size={13} className="text-accent" />}
                label={t('chat.actions.forward')}
                onClick={() => {
                  const message = state.message
                  onClose()
                  void forwardMessage(message)
                }}
              />
            )}
            {!isDraft && !isRSS && !headerOnly && (
              <MenuItem
                icon={<FilePen size={13} className="text-accent" />}
                label={t('chat.actions.editAsNewMessage')}
                onClick={() => {
                  const message = state.message
                  onClose()
                  void editAsNewMessage(message)
                }}
              />
            )}
          </MenuSection>
          <MenuSection>
            {showTranslateMenuItem && (
              <MenuItem
                icon={<Languages size={13} className="text-accent" />}
                label={
                  translationState?.showOriginal && translationState.result
                    ? t('chat.translation.showTranslation')
                    : t('chat.actions.translate')
                }
                onClick={() => {
                  const message = state.message
                  onClose()
                  toggleMessageTranslation(message, showsHtml)
                }}
              />
            )}
            {!headerOnly && !state.message.body_missing && (
              <MenuItem
                icon={<Copy size={13} className="text-accent" />}
                label={t('chat.copyMessageText')}
                onClick={() => {
                  copyText(messagePlainText(state.message)).catch(() => undefined)
                  onClose()
                }}
              />
            )}
            {/* The server's copy: a message just sent has none until it syncs. */}
            {!isDraft && !isRSS && !unsent && (
              <MenuItem
                icon={<Download size={13} className="text-accent" />}
                label={t('chat.actions.saveAsEml')}
                onClick={() => {
                  const message = state.message
                  onClose()
                  void saveMessageAsEml(message)
                }}
              />
            )}
            {!isDraft && !isRSS && !unsent && (
              <MenuItem
                icon={<FileCode size={13} className="text-accent" />}
                label={t('chat.actions.showOriginal')}
                onClick={() => {
                  const message = state.message
                  onClose()
                  void showMessageSource(message)
                }}
              />
            )}
            {!headerOnly && !state.message.body_missing && !isRSS && (
              <MenuItem
                icon={<Printer size={13} className="text-accent" />}
                label={t('chat.actions.print')}
                onClick={() => {
                  onClose()
                  if (onPrint) onPrint()
                  else void printMail(state.message)
                }}
              />
            )}
          </MenuSection>
          <MenuSection>
            {!isRSS && (
              <MenuItem
                danger
                icon={<Trash2 size={13} />}
                label={isDraft ? t('chat.actions.discardDraft') : t('chat.actions.deleteMessage')}
                onClick={() => {
                  const message = state.message
                  onClose()
                  void deleteMessage(message).then((deleted) => {
                    if (deleted) onDeleted?.()
                  })
                }}
              />
            )}
          </MenuSection>
        </MenuSections>
      )}
    </FloatingContextMenu>
  )
}

/** The message as plain text: its text body, or the rich body's text when it has none. */
function messagePlainText(message: Message): string {
  if (message.body.trim()) return message.body
  return message.body_html ? mailHtmlToText(message.body_html).trim() : ''
}
