import type { ComposerAttachment } from '../types'
import { stageFile, stagedAttachment, type AttachableFile } from './composerMedia'
import { showToast } from '../states/ui'
import { t } from './i18n'

// What a message can carry, however the files get there: picked, pasted or
// dropped. Past these sizes the app stalls on the file, and no mail server
// takes it. Go applies the same limits to the dropped files it reads for the
// page (filedrop.go).
export const MAX_ATTACHMENT_BYTES = 100 * 1024 * 1024
export const MAX_ATTACHMENTS_TOTAL_BYTES = 150 * 1024 * 1024

// Bytes taken for a message but still being read, by message (`key`). Without
// them, files added in two goes before the first has landed (images and other
// files of one drop) would each be measured against an empty message.
const pendingBytes = new Map<string, number>()

/** The files that still fit the message `key`, which already carries
 *  `attachedBytes`. Each one taken is counted until settleAttachment says it
 *  landed, or failed. */
export function takeWithinAttachmentLimits<T extends { size: number }>(
  key: string,
  files: T[],
  attachedBytes: number,
): T[] {
  const pending = pendingBytes.get(key) ?? 0
  let total = attachedBytes + pending
  const taken = files.filter((file) => {
    if (file.size > MAX_ATTACHMENT_BYTES || total + file.size > MAX_ATTACHMENTS_TOTAL_BYTES) return false
    total += file.size
    return true
  })
  if (taken.length > 0) pendingBytes.set(key, total - attachedBytes)
  return taken
}

/** A file taken by takeWithinAttachmentLimits is attached now, or won't be. */
export function settleAttachment(key: string, file: { size: number }) {
  const pending = (pendingBytes.get(key) ?? 0) - file.size
  if (pending > 0) pendingBytes.set(key, pending)
  else pendingBytes.delete(key)
}

/** Tells the reader that some files were left out: too large, a folder,
 *  unreadable, or meant for a message that is no longer open. */
export function reportUnattachedFiles() {
  showToast(t('chat.filesNotAttached'), 'error')
}

/** Makes a file an attachment: puts it in the media folder, unless Go already
 *  did. Rejects for a folder or a file that can't be read. */
export async function readAttachment(file: AttachableFile): Promise<{ attachment: ComposerAttachment }> {
  const staged = await stageFile(file)
  // The page's type for a file it holds, as before; Go sniffs only the rest.
  const mime = file instanceof File && file.type ? file.type : staged.mime
  return { attachment: stagedAttachment({ ...staged, name: file.name, mime }) }
}
