import { observable } from '@legendapp/state'
import type { ChatFile } from '../generated/protocol'
import { readAttachment, reportUnattachedFiles, settleAttachment, takeWithinAttachmentLimits } from '../lib/attachFiles'
import { invoke } from '../lib/bridge'
import {
  releaseComposerFiles,
  releaseStagedFiles,
  withStagedImageSize,
  type AttachableFile,
} from '../lib/composerMedia'
import type { ComposerAttachment } from '../types'
import { errorMessage } from '../lib/errors'

/** Attachments not here yet, by `fileKey`: being fetched, or why that failed. */
export const downloads$ = observable<Record<string, { busy: boolean; error: string }>>({})

/** `id` is the attachment's: an edit can put another in its place. */
export const fileKey = (accountId: string, messageId: number, index: number, id: string) =>
  `${accountId}:${messageId}:${index}:${id}`

const running = new Map<string, Promise<string>>()

/** Fetch an attachment. Resolves to what it is found under in `/media/`, or
 *  empty if it can't be had, which `downloads$` says why. */
export function downloadChatFile(accountId: string, messageId: number, index: number, id: string): Promise<string> {
  const key = fileKey(accountId, messageId, index, id)
  const already = running.get(key)
  if (already) return already
  downloads$[key].set({ busy: true, error: '' })
  const download = invoke<ChatFile>('chat.download', { account_id: accountId, message_id: messageId, index, id })
    .then(
      ({ file }) => {
        downloads$[key].delete()
        return file
      },
      (error) => {
        downloads$[key].set({ busy: false, error: errorMessage(error, '') })
        return ''
      },
    )
    .finally(() => running.delete(key))
  running.set(key, download)
  return download
}

/** Let what couldn't be had from an account be asked for again. */
export function forgetFailedDownloads(accountId: string) {
  for (const [key, state] of Object.entries(downloads$.peek()))
    if (key.startsWith(`${accountId}:`) && !state.busy) downloads$[key].delete()
}

/** Files to go with the next message, by chat, and how many are still being
 *  read. */
export const attached$ = observable({
  files: {} as Record<string, ComposerAttachment[]>,
  reading: {} as Record<string, number>,
})

export function addAttachments(chat: string, attachments: ComposerAttachment[]) {
  attached$.files[chat].set((files) => [...(files ?? []), ...attachments])
}

/** What `chat.send` takes for an attachment. */
export const sentFile = ({ key, filename, mime, width = 0, height = 0, voiceMs }: ComposerAttachment) => ({
  key,
  name: filename,
  mime,
  width,
  height,
  ...(voiceMs !== undefined && { voice: true, duration_ms: voiceMs }),
})

/** Attach files that were picked, pasted or dropped. */
export function attachToChat(chat: string, files: AttachableFile[]) {
  const before = (attached$.files[chat].peek() ?? []).reduce((bytes, { size }) => bytes + size, 0)
  const scope = `chat:${chat}`
  const taken = takeWithinAttachmentLimits(scope, files, before)
  if (taken.length < files.length) {
    releaseStagedFiles(files.filter((file) => !taken.includes(file)))
    reportUnattachedFiles()
  }
  if (!taken.length) return
  attached$.reading[chat].set((count) => (count ?? 0) + taken.length)
  const read = taken.map((file) =>
    readAttachment(file)
      .then(({ attachment }) => withStagedImageSize(attachment))
      .catch(() => null)
      .finally(() => {
        settleAttachment(scope, file)
        // Unless the account was removed meanwhile.
        if (attached$.reading[chat].peek() !== undefined) attached$.reading[chat].set((count) => count - 1)
      }),
  )
  // Together, to keep their order.
  void Promise.all(read).then((attachments) => {
    const ready = attachments.filter((attachment) => attachment !== null)
    if (attached$.reading[chat].peek() === undefined) return release(ready)
    if (ready.length < attachments.length) reportUnattachedFiles()
    addAttachments(chat, ready)
  })
}

const release = (files: ComposerAttachment[]) =>
  releaseComposerFiles({ keys: files.flatMap(({ key }) => (key ? [key] : [])) })

/** Let go of what was to be sent from an account that was removed. */
export function forgetAttachments(accountId: string) {
  for (const chats of [attached$.files, attached$.reading])
    for (const chat of Object.keys(chats.peek()).filter((chat) => chat.startsWith(`${accountId}:`))) {
      release(attached$.files[chat].peek() ?? [])
      attached$.files[chat].delete()
      attached$.reading[chat].delete()
    }
}

export function detachFromChat(chat: string, id: string) {
  const files = attached$.files[chat].peek() ?? []
  const removed = files.find((file) => file.id === id)
  attached$.files[chat].set(files.filter((file) => file.id !== id))
  if (removed?.key) releaseComposerFiles({ keys: [removed.key] })
}
