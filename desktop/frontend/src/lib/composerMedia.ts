import type { ComposerAttachment } from '../types'
import { invoke } from './bridge'
import { chooseBrowserFiles } from './browserFilePicker'
import { HEADER_BYTES, imageSizeOfBytes } from './imageSize'
import { isServedToWebBrowser } from './servedToWebBrowser'

// A file attached in a composer goes into the media folder once
// (composer_media.go), and from then on only its key travels: the page shows
// it from /media/<key> and sending hands Go the key. The file itself never
// crosses the bridge as base64.

/** A file in the media folder. `digest` tells whether two hold the same. */
export type StagedFile = { key: string; name: string; mime: string; size: number; digest: string }

/** A file to attach: one the page holds, or one Go already staged. */
export type AttachableFile = File | StagedFile

export const isStagedFile = (file: AttachableFile): file is StagedFile =>
  typeof (file as StagedFile).key === 'string' && !(file instanceof Blob)

export const attachableName = (file: AttachableFile) => file.name
export const attachableMime = (file: AttachableFile) => (isStagedFile(file) ? file.mime : file.type)

export const mediaUrl = (key: string) => `/media/${key}`

/** Keys of decrypted mail's files (secureMediaPrefix in paths.go). */
export const SECURE_MEDIA_PREFIX = 'e2ee/'

/** The attachments a draft kept in the browser's storage can refer to:
 *  staged files by key. Not decrypted ones, which live only while Meron runs
 *  (an encrypted draft comes back from Drafts instead). */
export function persistableAttachments(attachments: ComposerAttachment[] | undefined): ComposerAttachment[] {
  return (attachments ?? []).flatMap(({ data: _data, ...attachment }) =>
    attachment.key && !attachment.key.startsWith(SECURE_MEDIA_PREFIX) ? [attachment] : [],
  )
}

/** The URL showing an attachment: its staged file, or the data it carries. */
export function attachmentSrc(attachment: Pick<ComposerAttachment, 'key' | 'data' | 'mime'>): string {
  return attachment.key ? mediaUrl(attachment.key) : `data:${attachment.mime};base64,${attachment.data ?? ''}`
}

/** Whether two attachments hold the same file. */
export function sameAttachmentFile(
  left: Pick<ComposerAttachment, 'key' | 'data' | 'digest'>,
  right: Pick<ComposerAttachment, 'key' | 'data' | 'digest'>,
): boolean {
  if (left.digest && right.digest) return left.digest === right.digest
  if (left.key || right.key) return left.key === right.key
  return left.data === right.data
}

/** Streams a file the page holds into the media folder. */
export async function uploadComposerFile(file: File): Promise<StagedFile> {
  const response = await fetch(`/composer/upload?name=${encodeURIComponent(file.name)}`, {
    method: 'POST',
    headers: { 'X-Meron-Upload': '1', 'Content-Type': file.type || 'application/octet-stream' },
    body: file,
  })
  if (!response.ok) throw new Error(`Could not attach ${file.name}: ${await response.text()}`)
  return (await response.json()) as StagedFile
}

export const stageFile = (file: AttachableFile): Promise<StagedFile> =>
  isStagedFile(file) ? Promise.resolve(file) : uploadComposerFile(file)

/** A received attachment (forwarded, or kept in a draft) under a key of the
 *  composer's own. Reopening a draft (`draftId`) uses the file it still holds. */
export const stageReceivedAttachment = (key: string, filename: string, draftId = '') =>
  invoke<StagedFile>('composer.stageAttachment', { key, filename, draft_id: draftId })

// A file belongs to the draft it was saved with and goes when that draft does
// (composer_files.go). The page lets go of what no saved draft holds: files
// taken out of a composer, or thrown away with one, and the files a sent
// message's preview shows once the server's copy has replaced it.

const MEDIA_KEY = /\/media\/((?:outgoing|e2ee)\/[^/"'\s)>\\]+)/g

/** The composer's files a draft refers to, as attachments or in its text. */
export function composerFileKeys(draft: { attachments?: ComposerAttachment[]; html?: string }): string[] {
  const keys = new Set((draft.attachments ?? []).flatMap((a) => (a.key ? [a.key] : [])))
  for (const match of (draft.html ?? '').matchAll(MEDIA_KEY)) keys.add(match[1])
  return [...keys]
}

/** `draft`: a draft deleted other than by discarding it from its composer. */
export function releaseComposerFiles(release: { keys?: string[]; sent?: string; draft?: string }) {
  if (!release.keys?.length && !release.sent && !release.draft) return
  invoke('composer.releaseFiles', release).catch(() => {})
}

/** Lets go of files Go staged that were then left out: over the size limits,
 *  or meant for a composer that is gone. */
export function releaseStagedFiles(files: Iterable<AttachableFile>) {
  const keys = [...files].flatMap((file) => (isStagedFile(file) ? [file.key] : []))
  releaseComposerFiles({ keys })
}

// A staged file's key wherever a saved tab spells it: as an attachment's key,
// or in a body's /media/ URL.
const STAGED_KEY = /outgoing\/[0-9a-f-]{36}(?:\.[a-z0-9]+)?/g

/** Has Go delete the files earlier runs staged that nothing holds any more,
 *  keeping those the tabs saved in this browser storage refer to: the main
 *  window's, a standalone composer's, and the reader windows' buffers. */
export function sweepComposerFiles() {
  const keys = new Set<string>()
  try {
    for (let i = 0; i < localStorage.length; i++) {
      const name = localStorage.key(i)
      if (!name?.startsWith('meron-')) continue
      for (const match of (localStorage.getItem(name) ?? '').matchAll(STAGED_KEY)) keys.add(match[0])
    }
  } catch {
    // Without the saved tabs there is no telling what they still need.
    return
  }
  invoke('composer.sweepFiles', { keys: [...keys] }).catch(() => {})
}

/** Files moving to a draft that hasn't been saved yet, from one that may be
 *  discarded first. */
export function claimComposerFiles(draftId: string, keys: string[]): Promise<void> {
  if (!draftId || keys.length === 0) return Promise.resolve()
  return invoke('composer.claimFiles', { draft_id: draftId, keys }).then(
    () => {},
    () => {},
  )
}

/** Asks for files to attach. On the desktop Go stages what was picked; in a
 *  browser the files are picked there, and uploaded once the composer has
 *  taken what fits its size limits (readAttachment). */
export async function pickStagedFiles(title: string, { images = false } = {}): Promise<AttachableFile[]> {
  if (await isServedToWebBrowser()) {
    const files = (await chooseBrowserFiles({ accept: images ? 'image/*' : undefined, multiple: true })) ?? []
    if (images && files.some((file) => file.type && !file.type.startsWith('image/')))
      throw new Error('selected file is not an image')
    return files
  }
  const res = await invoke<{ files: StagedFile[] } | { cancelled: true }>(
    images ? 'system.pickImageFiles' : 'system.pickFiles',
    { title, stage: true },
  )
  return 'files' in res ? res.files : []
}

export function newAttachmentId() {
  return `${Date.now()}-${Math.random().toString(36).substring(2, 9)}`
}

/** The attachment for a staged file. */
export function stagedAttachment(file: StagedFile): ComposerAttachment {
  const mime = file.mime || 'application/octet-stream'
  const ext = mime.startsWith('image/') ? mime.slice(6) : ''
  return {
    id: newAttachmentId(),
    filename: file.name || (ext ? `pasted-image-${Date.now()}.${ext}` : `pasted-${Date.now()}`),
    mime,
    size: file.size,
    key: file.key,
    digest: file.digest,
  }
}

/** The attachment with its pixel size, for a staged image: the quick reply
 *  sends every image inline, sized from it. */
export async function withStagedImageSize(attachment: ComposerAttachment): Promise<ComposerAttachment> {
  if (!attachment.key || !attachment.mime.toLowerCase().startsWith('image/')) return attachment
  if (attachment.width && attachment.height) return attachment
  const size = await measureStagedImage(attachment.key)
  return size ? { ...attachment, ...size } : attachment
}

/** An image's dimensions, read from the first bytes of its staged file. */
export async function measureStagedImage(key: string) {
  try {
    const response = await fetch(mediaUrl(key), { headers: { Range: `bytes=0-${HEADER_BYTES - 1}` } })
    if (!response.ok) return null
    return imageSizeOfBytes(new Uint8Array(await response.arrayBuffer()))
  } catch {
    return null
  }
}
