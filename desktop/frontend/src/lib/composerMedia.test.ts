import { afterEach, beforeEach, expect, it } from 'bun:test'
import {
  attachmentSrc,
  composerFileKeys,
  isStagedFile,
  persistableAttachments,
  pickStagedFiles,
  releaseStagedFiles,
  sameAttachmentFile,
  stagedAttachment,
  sweepComposerFiles,
  uploadComposerFile,
} from './composerMedia'
import { setServedToWebBrowser } from './servedToWebBrowser'

const invoked: { command: string; payload: any }[] = []
const realFetch = globalThis.fetch
const realClick = HTMLInputElement.prototype.click
let uploads: { url: string; headers: Record<string, string>; body: unknown }[] = []
let chosen: File[] = []

beforeEach(() => {
  setServedToWebBrowser(false)
  invoked.length = 0
  uploads = []
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          invoked.push({ command, payload })
          return { files: [{ key: 'k1.pdf', name: 'a.pdf', mime: 'application/pdf', size: 3, digest: 'd' }] }
        },
      },
    },
  }
  globalThis.fetch = (async (url: string, init: RequestInit) => {
    uploads.push({ url, headers: init.headers as Record<string, string>, body: init.body })
    const file = init.body as File
    return Response.json({ key: `up-${file.name}`, name: file.name, mime: file.type, size: file.size, digest: 'x' })
  }) as typeof fetch
  HTMLInputElement.prototype.click = function (this: HTMLInputElement) {
    Object.defineProperty(this, 'files', { value: chosen })
    this.dispatchEvent(new Event('change'))
  }
})

afterEach(() => {
  setServedToWebBrowser(false)
  globalThis.fetch = realFetch
  HTMLInputElement.prototype.click = realClick
})

it('streams a file to the media folder and takes back its key', async () => {
  const file = new File(['hello'], 'notes 1.txt', { type: 'text/plain' })
  const staged = await uploadComposerFile(file)
  expect(staged.key).toBe('up-notes 1.txt')
  expect(uploads[0].url).toBe('/composer/upload?name=notes%201.txt')
  expect(uploads[0].headers['X-Meron-Upload']).toBe('1')
  expect(uploads[0].body).toBe(file)
})

it('has Go stage what the desktop picker picked', async () => {
  const files = await pickStagedFiles('Attach')
  expect(invoked).toEqual([{ command: 'system.pickFiles', payload: { title: 'Attach', stage: true } }])
  expect(files.map((file) => (isStagedFile(file) ? file.key : null))).toEqual(['k1.pdf'])
  expect(uploads).toHaveLength(0)
})

it('leaves what the browser picked to upload until the composer takes it', async () => {
  setServedToWebBrowser(true)
  chosen = [new File(['x'], 'a.txt', { type: 'text/plain' })]
  const files = await pickStagedFiles('Attach')
  expect(files).toEqual(chosen)
  expect(uploads).toHaveLength(0)
  expect(invoked).toHaveLength(0)
})

it('shows a staged attachment from its file, and others from their data', () => {
  const staged = stagedAttachment({ key: 'e2ee/k.png', name: 'a.png', mime: 'image/png', size: 1, digest: 'd' })
  expect(attachmentSrc(staged)).toBe('/media/e2ee/k.png')
  expect(attachmentSrc({ mime: 'image/png', data: 'AQID' })).toBe('data:image/png;base64,AQID')
})

it('tells same content by digest, then key, then data', () => {
  expect(sameAttachmentFile({ key: 'a', digest: 'd' }, { key: 'b', digest: 'd' })).toBe(true)
  expect(sameAttachmentFile({ key: 'a' }, { key: 'a' })).toBe(true)
  expect(sameAttachmentFile({ key: 'a' }, { data: 'x' })).toBe(false)
  expect(sameAttachmentFile({ data: 'x' }, { data: 'x' })).toBe(true)
})

it("keeps a draft's staged files by reference, never their content or decrypted ones", () => {
  const kept = { id: '1', filename: 'a.txt', mime: 'text/plain', size: 3, key: 'outgoing/a.txt' }
  expect(
    persistableAttachments([
      { ...kept, data: 'QUJD' },
      { id: '2', filename: 'b.txt', mime: 'text/plain', size: 3, key: 'e2ee/b.txt' },
      { id: '3', filename: 'c.txt', mime: 'text/plain', size: 3, data: 'QUJD' },
    ]),
  ).toEqual([kept])
  expect(persistableAttachments(undefined)).toEqual([])
})

it("finds the composer's files a draft refers to, in its attachments and its text", () => {
  const html = ['outgoing/a.png', 'acct/inbox/b.png', 'e2ee/c.png'].map((key) => `<img src="/media/${key}">`).join('')
  const attachments = [{ id: '1', filename: 'd.txt', mime: 'text/plain', size: 1, key: 'outgoing/d.txt' }]
  expect(composerFileKeys({ attachments, html }).sort()).toEqual(['e2ee/c.png', 'outgoing/a.png', 'outgoing/d.txt'])
})

it('lets go only of staged files left out', () => {
  releaseStagedFiles([
    { key: 'outgoing/a.txt', name: 'a.txt', mime: 'text/plain', size: 1, digest: 'd' },
    new File(['x'], 'b.txt'),
  ])
  expect(invoked).toEqual([{ command: 'composer.releaseFiles', payload: { keys: ['outgoing/a.txt'] } }])
})

it('sweeps keeping the files any saved tab refers to', () => {
  const kept = 'outgoing/0b9d6f9e-5d2a-4c39-9c1b-2f8f5e0a7c11.png'
  const inBody = 'outgoing/7f3e2a10-1c4b-4d6e-8a9f-0e1d2c3b4a59.jpg'
  localStorage.clear()
  localStorage.setItem('meron-compose-tabs', JSON.stringify([{ compose: { attachments: [{ key: kept }] } }]))
  localStorage.setItem('meron-thread-s1-tabs', JSON.stringify([{ compose: { html: `<img src="/media/${inBody}">` } }]))
  localStorage.setItem('other-app', 'outgoing/11111111-1111-1111-1111-111111111111.png')
  sweepComposerFiles()
  expect(invoked).toHaveLength(1)
  expect(invoked[0].command).toBe('composer.sweepFiles')
  expect(invoked[0].payload.keys.sort()).toEqual([kept, inBody].sort())
  localStorage.clear()
})
