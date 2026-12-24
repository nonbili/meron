import { t as translate, useTranslation } from '../../lib/i18n'
import type en from '../../../../../locales/en.json'
import type { ChatNotice } from '../../generated/protocol'

export type ChatLabel = keyof typeof en extends infer K ? (K extends `chats.${infer Label}` ? Label : never) : never

export function useChatLabels() {
  const { t } = useTranslation()
  return (key: ChatLabel, values?: Record<string, string | number>) => t(`chats.${key}`, values)
}

/** The same outside of components. */
export const chatText = (key: ChatLabel, values?: Record<string, string | number>) => translate(`chats.${key}`, values)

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

/** Whether that is a person. On Telegram, groups and channels write as well. */
export const canWriteTo = (service: string, actor: string) => !!actor && (service !== 'telegram' || /^[u@]/.test(actor))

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
