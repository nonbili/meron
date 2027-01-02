// The document a mail's frame loads (HtmlFrame), and the files it is handed.
import type { Attachment } from '../../types'

declare const __MAIL_FRAME_SCRIPT__: string | undefined

/** mailFrame/main.ts, built apart from the app (vite.config.js). Part of the
 *  document, as WebView2 may keep a frame like this from loading any of the app's
 *  files. Tests run without it. */
const FRAME_SCRIPT = typeof __MAIL_FRAME_SCRIPT__ === 'undefined' ? '' : __MAIL_FRAME_SCRIPT__

// In force from right after our script, whatever the message brings along: no
// script of its own, and nowhere to go.
const LOCKDOWN =
  "script-src 'none'; object-src 'none'; frame-src 'none'; connect-src 'none'; base-uri 'none'; form-action 'none'"

const CSP_META = /<meta http-equiv="Content-Security-Policy" content="[^"]*"/gi

/** `html` with our script ahead of it, and the id its messages carry. */
export function mailFrameDocument(html: string): { srcDoc: string; frameId: string } {
  const frameId = `meron-frame-${crypto.getRandomValues(new Uint32Array(4)).join('-')}`
  // The core's policy lets the mail's own files load from the app's origin
  // ('self'). They come as `blob:` addresses here (mailFrame/media.ts).
  const policed = html.replace(CSP_META, (meta) =>
    meta.replace(/\b(img|media)-src [^;"]*/g, (directive) => directive.replace("'self'", 'blob:')),
  )
  return {
    srcDoc:
      `<!--${frameId}--><script>${FRAME_SCRIPT}</script>` +
      `<meta http-equiv="Content-Security-Policy" content="${LOCKDOWN}">${policed}`,
    frameId,
  }
}

/** Whether `url` is a file of the mail that has `attachments`: whatever addresses
 *  its sender wrote, another mail's files are none of its business. */
export function isOwnMedia(attachments: readonly Attachment[] | undefined, url: string): boolean {
  if (!url.startsWith('/media/')) return false
  const path = url.slice('/media/'.length)
  let decoded = path
  try {
    decoded = decodeURIComponent(path)
  } catch {
    // A stray `%`: only the key as it stands, then.
  }
  return !!attachments?.some(({ key, staged_key }) => {
    const own = key || staged_key
    return !!own && (own === path || own === decoded)
  })
}

/** The file at `url` for the frame of the mail that has `attachments`, if it is
 *  one of those. */
export async function fetchFrameMedia(
  attachments: readonly Attachment[] | undefined,
  url: string,
  signal: AbortSignal,
): Promise<Blob | null> {
  if (!isOwnMedia(attachments, url)) return null
  try {
    const response = await fetch(url, { signal })
    return response.ok ? await response.blob() : null
  } catch {
    return null
  }
}
