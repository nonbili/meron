import { t as translate, useTranslation } from '../../lib/i18n'
import type { ChatNotice } from '../../generated/protocol'

const labels = {
  title: 'Chats',
  loading: 'Loading chats…',
  empty: 'No chats yet',
  emptyArchived: 'No archived chats',
  select: 'Select a chat to read it',
  search: 'Search chats and messages',
  noResults: 'Nothing found',
  messages: 'Messages',
  archived: 'Archived',
  back: 'Back',
  muted: 'Muted',
  mentionsOnly: 'Notifies about mentions only',
  mentioned: 'Mentions you',
  allChats: 'All',
  folders: 'Spaces',
  pinned: 'Pinned',
  unknown: 'Unknown',
  you: 'You',
  unread: '{count} unread',
  typing: '{name} is typing…',
  someoneTyping: 'Typing…',
  placeholder: 'Message',
  readOnly: 'You can’t write in this chat.',
  send: 'Send',
  save: 'Save changes',
  cancel: 'Cancel',
  replyingTo: 'Replying to {name}',
  editing: 'Editing message',
  replyGone: 'The message you were replying to is gone.',
  notFound: 'That message is no longer here, or too far back.',
  noMessages: 'No messages here yet',
  loadMissing: 'Load missing messages',
  loadingMore: 'Loading…',
  edited: 'edited',
  pending: 'Sending…',
  sent: 'Sent',
  seen: 'Read',
  refused: 'That wasn’t accepted: {reason}',
  editRefused: 'The message stays as it was: {reason}. Your edit was: {text}',
  failed: 'Not sent',
  uncertain: 'This may have been sent already',
  resend: 'Try again',
  discard: 'Discard',
  undecryptable: 'This message couldn’t be decrypted.',
  spoiler: 'Hidden text. Click to show it.',
  coveredMedia: 'Hidden. Click to show it.',
  goneQuote: 'Message not available',
  reply: 'Reply',
  copy: 'Copy text',
  edit: 'Edit',
  deleteForMe: 'Delete for me',
  deleteForEveryone: 'Delete for everyone',
  confirmDelete: 'Delete this message?',
  react: 'React',
  invitedBy: 'Invited by {name}',
  invitation: '{name} invited you to this chat.',
  accept: 'Join',
  decline: 'Decline',
  requests: 'Requests',
  request: 'Message request',
  requestDirect: '{name} wants to write to you. They won’t know you have read this until you accept.',
  requestGroup: 'Somebody you don’t know added you to this group.',
  acceptRequest: 'Accept',
  deleteRequest: 'Delete',
  leaveRequest: 'Leave',
  blockRequest: 'Block',
  confirmDeleteRequest: 'Delete this chat with “{name}”? They can still write to you again.',
  confirmLeaveRequest: 'Leave “{name}” and delete this chat?',
  confirmBlockRequest: 'Block “{name}” and delete this chat? You can only unblock them on your phone.',
  noteToSelf: 'Note to Self',
  savedMessages: 'Saved Messages',
  more: 'More',
  mute: 'Mute',
  unmute: 'Unmute',
  pin: 'Pin',
  unpin: 'Unpin',
  archive: 'Archive',
  unarchive: 'Move out of archive',
  leave: 'Leave',
  confirmLeave: 'Leave “{name}”? You will no longer get its messages, and may need an invitation to come back.',
  joinChat: 'New chat',
  joinHint: 'Write to somebody, or join a group.',
  hintTelegram: 'A @username, a phone number with its country code, or a t.me link.',
  hintSignal: 'A username with its number, as in ada.42.',
  hintMatrix: 'A person, as in @ada:example.org, a room, as in #room:example.org, or a link.',
  address: 'Address or link',
  account: 'Account',
  join: 'Continue',
  joinedSpace: 'Joined. Its chats that you are in are listed under it.',
  thread: 'Thread',
  inThread: 'In a thread',
  oneReply: '1 reply',
  replies: '{count} replies',
  replyInThread: 'Reply in thread',
  verify: 'Verify this device',
  verified: 'Verified',
  unverified: 'Not verified: others can’t tell that this device is yours.',
  verifyAsked: 'Another device wants to verify this one ({name}).',
  unlock: 'Unlock older messages',
  unlockHint: 'Enter the recovery key of your account, or the passphrase for it.',
  verifyStart: 'Compare emoji with another device you are signed in on, such as Element on your phone.',
  verifyAnswer: 'Another device you are signed in on asks to compare emoji. If that isn’t you, decline.',
  compare: 'Compare emoji',
  orRecovery: 'Or enter the recovery key of your account, or the passphrase for it.',
  useRecovery: 'Use recovery key',
  verifyWaiting: 'Waiting for the other device. Accept the request there.',
  verifyCompare: 'Does the other device show the same, in the same order?',
  match: 'They match',
  noMatch: 'They don’t match',
  verifyConfirming: 'Now confirm on the other device.',
  verifyDone: 'This device is verified. Older messages open as their keys arrive.',
  verifyUnlocked:
    'Older messages open as their keys arrive. This device is still not verified: the recovery key has nothing to verify it with.',
  verifyCancelled: 'Verification was cancelled. {reason}',
  close: 'Close',
  paused: 'This account is paused',
  pausedMedia: 'This account is paused. Resume it to download this.',
  resume: 'Resume',
  pauseHintSignal: 'Signal may unlink this device if it stays paused for weeks.',
  accounts: 'Chat accounts',
  addAccount: 'Add {service} account',
  noAccounts: 'No chat accounts',
  signedOut: 'Signed out on another device. Sign in again to go on where you left off.',
  signInAgain: 'Sign in again',
  signOut: 'Sign out',
  confirmSignOut: 'Sign out of {name}? Its messages are removed from Meron, and stay in {service}.',
  signOutFailed: '{service} couldn’t be told: {error}. Remove the account from Meron anyway?',
  removeAnyway: 'Remove anyway',
  connecting: 'Connecting to {service}…',
  tab: 'Chat',
  pickService: 'Choose a service to sign in to.',
  server: 'Homeserver or Matrix ID',
  serverHint: 'Where your account is, as in matrix.org, or your full ID, as in @you:example.org.',
  wrongServer: 'There is no Matrix server by that name.',
  username: 'Username',
  usernameHint: 'Your name on this server.',
  wrongUsername: 'Enter your username.',
  plainPassword: 'The password of your {service} account.',
  recovery: 'Recovery key',
  recoveryHint:
    'Your account keeps older messages locked. Enter its recovery key, or the passphrase for it, to read them here and to have others trust Meron with new ones. In Element it is under Settings → Encryption.',
  wrongRecovery: 'That recovery key isn’t right.',
  skipRecovery: 'Go on without it',
  browserNote: 'Sign in on the page that opens in your browser, then come back here.',
  openBrowser: 'Open the page',
  callback: 'Address of the last page',
  callbackHint: 'If that page ends in an error, paste its address here.',
  wrongCallback: 'That address isn’t from the end of signing in.',
  useBrowser: 'Sign in with the browser',
  phone: 'Phone number',
  phoneHint: 'With the country code, as in +1 555 0100.',
  code: 'Code',
  codeApp: 'Telegram sent a code to your other devices.',
  codeSms: 'A code was sent to your phone in a text message.',
  codeCall: 'You will get a call with the code.',
  codeEmail: 'A code was sent to your email address.',
  codeOther: 'Enter the code you were sent.',
  password: 'Password',
  passwordNote:
    'Almost done. Enter your {service} two-step verification password: the one you set in {service}, not a login code.',
  passwordHint: 'Hint: {hint}',
  wrongPhone: 'That isn’t a valid phone number.',
  wrongCode: 'That code isn’t right.',
  wrongPassword: 'That password isn’t right.',
  next: 'Next',
  useQr: 'Use a QR code',
  usePhone: 'Use a phone number',
  retry: 'Try again',
  startOver: 'Start over',
  qrTelegram: 'On your phone, open Telegram, then Settings → Devices → Link Desktop Device, and scan this.',
  qrSignal: 'On your phone, open Signal, then Settings → Linked devices → Link new device, and scan this.',
  unsupportedStep: 'This way of signing in isn’t supported yet.',

  mediaPhoto: 'Photo',
  mediaVideo: 'Video',
  mediaAudio: 'Audio',
  mediaVoice: 'Voice message',
  mediaSticker: 'Sticker',
  mediaAnimation: 'GIF',
  mediaFile: 'File',
  mediaElsewhere: 'Open it in {service}: Meron can’t show its attachments yet.',
  download: 'Download',
  downloading: 'Downloading…',
  downloadFailed: 'Couldn’t be downloaded. Click to try again.',
  saveFile: 'Save as…',
  attach: 'Attach files',
  mention: 'Mention',
  format: 'Formatting',
  look_bold: 'Bold',
  look_italic: 'Italic',
  look_strikethrough: 'Strikethrough',
  look_code: 'Code',
  look_spoiler: 'Spoiler',
  look_link: 'Link',
  look_quote: 'Quote',

  unsupported: 'Meron can’t show this message. Open it in {service}.',
  poll: 'Poll',
  contact: 'Contact',
  location: 'Location',
  view_once: 'View-once message',
  expired: 'Expired attachment',

  noticeCreated: '{name} created the chat',
  noticeRenamed: '{name} changed the name to “{detail}”',
  noticePhoto: '{name} changed the photo',
  noticeJoined: '{people} joined',
  noticeLeft: '{people} left',
  noticePinned: '{name} pinned a message',
  noticeCall: 'Call',
  noticeTimer: '{name} changed the disappearing messages timer',
  noticeIdentity: 'The safety number with {name} changed',
  noticeOther: 'The chat was changed',
}

export type ChatLabel = keyof typeof labels

/** Text in English until its wording has settled: `chats.*` is in no locale
 *  file yet. */
export function useChatLabels() {
  const { t } = useTranslation()
  return (key: ChatLabel, values?: Record<string, string | number>) =>
    t(`chats.${key}`, { defaultValue: labels[key], ...values })
}

/** The same outside of components. */
export const chatText = (key: ChatLabel, values?: Record<string, string | number>) =>
  translate(`chats.${key}`, { defaultValue: labels[key], ...values })

const TO_SELF: Record<string, ChatLabel> = { signal: 'noteToSelf', telegram: 'savedMessages' }

/** What a chat is called: the one with oneself as its service calls it. */
export function chatTitle(label: ChatLabels, service: string, title: string, toSelf: boolean): string {
  const own = toSelf && TO_SELF[service]
  return own ? label(own) : title || label('unknown')
}

export type ChatLabels = ReturnType<typeof useChatLabels>

const SERVICES: Record<string, string> = { telegram: 'Telegram', signal: 'Signal', matrix: 'Matrix' }

/** A service by its own name, the same in every language. */
export const serviceName = (service: string) => SERVICES[service] ?? service

const NOTICES: Record<string, ChatLabel> = {
  created: 'noticeCreated',
  renamed: 'noticeRenamed',
  photo_changed: 'noticePhoto',
  photo_removed: 'noticePhoto',
  joined: 'noticeJoined',
  left: 'noticeLeft',
  pinned: 'noticePinned',
  call: 'noticeCall',
  timer: 'noticeTimer',
  identity_changed: 'noticeIdentity',
}

export function noticeText(label: ChatLabels, notice: ChatNotice, sender: string): string {
  if (notice.kind === 'custom' && notice.detail) return notice.detail
  const name = sender || label('unknown')
  // Joining and leaving may be the sender's own doing.
  const people = notice.names.length ? notice.names.map((one) => one || label('unknown')).join(', ') : name
  return label(NOTICES[notice.kind] ?? 'noticeOther', { name, people, detail: notice.detail })
}

const KINDS: Record<string, ChatLabel> = {
  photo: 'mediaPhoto',
  video: 'mediaVideo',
  audio: 'mediaAudio',
  voice: 'mediaVoice',
  sticker: 'mediaSticker',
  animation: 'mediaAnimation',
  file: 'mediaFile',
  poll: 'poll',
  contact: 'contact',
  location: 'location',
  view_once: 'view_once',
  expired: 'expired',
}

/** Every kind there is a word for. */
export const mediaKinds = () =>
  Object.fromEntries(Object.entries(KINDS).map(([kind, label]) => [kind, chatText(label)]))

/** What an attachment, or a message Meron can't show, is; empty if there is no
 *  better word than that. */
export function kindText(label: ChatLabels, kind: string): string {
  return KINDS[kind] ? label(KINDS[kind]) : ''
}
