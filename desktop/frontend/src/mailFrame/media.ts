// The mail's own pictures and videos (`/media/<key>`). The frame's origin isn't
// the app's, so its requests carry no session and would be refused: the app
// fetches each file and hands it in.
import { isOwnStyleElement } from '../components/chat/frameTheme'
import type { SendToHost } from './protocol'

export const MEDIA_PREFIX = '/media/'
const CSS_MEDIA_URL = /\/media\/[^'")\s\\]+/g
const URL_ATTRIBUTES = ['src', 'poster', 'background'] as const

const sources = new WeakMap<Element, string>()

/** Where a picture is from, as the mail has it: not the address its file got. */
export function imageSrc(image: HTMLImageElement): string {
  return sources.get(image) ?? (image.currentSrc || image.src)
}

export const isRemote = (src: string) => /^https?:\/\//i.test(src)

export interface FrameMedia {
  received: (url: string, blob: Blob | null) => void
  /** Ask again for files whose answer went to an app no longer listening. */
  resume: () => void
  /** Ask again for files that weren't there, now or once their answer comes. */
  retry: () => void
}

interface Wanted {
  uses: { put: (address: string) => void; fail?: () => void }[]
  state: 'pending' | 'missing' | 'here'
  retry: boolean
}

/** Takes the addresses of the app's files out of `doc` and asks for them. */
export function claimMedia(doc: Document, send: SendToHost): FrameMedia {
  const wanted = new Map<string, Wanted>()
  const want = (url: string, put: (address: string) => void, fail?: () => void) => {
    const use = { put, fail }
    const known = wanted.get(url)
    if (known) known.uses.push(use)
    else wanted.set(url, { uses: [use], state: 'pending', retry: false })
  }

  const askAgain = (url: string, file: Wanted) => {
    file.state = 'pending'
    file.retry = false
    send({ type: 'media', url })
  }
  const broken = (url: string) => {
    const file = wanted.get(url)
    if (file?.state !== 'here') return
    if (file.retry) askAgain(url, file)
    else file.state = 'missing'
  }

  for (const attribute of URL_ATTRIBUTES) {
    for (const element of doc.querySelectorAll(`[${attribute}*="${MEDIA_PREFIX}"]`)) {
      // As browsers read an address, spaces around it don't count.
      const url = element.getAttribute(attribute)!.trim()
      if (!url.startsWith(MEDIA_PREFIX)) continue
      if (attribute === 'src') sources.set(element, url)
      element.removeAttribute(attribute)
      want(
        url,
        (address) => element.setAttribute(attribute, address),
        attribute === 'src' ? () => element.dispatchEvent(new Event('error')) : undefined,
      )
      // An answer that isn't a picture after all, such as a file still being
      // written, is as good as none.
      if (attribute === 'src') element.addEventListener('error', () => broken(url))
    }
  }
  const inCss = (css: string, write: (css: string) => void) => {
    const addresses = new Map<string, string>()
    for (const url of new Set(css.match(CSS_MEDIA_URL) ?? [])) {
      want(url, (address) => {
        addresses.set(url, address)
        write(css.replace(CSS_MEDIA_URL, (found) => addresses.get(found) ?? found))
      })
    }
  }
  for (const element of doc.querySelectorAll(`[style*="${MEDIA_PREFIX}"]`)) {
    // Only the property that names the file: others may have changed since.
    const style = (element as HTMLElement).style
    for (const name of Array.from(style)) {
      const value = style.getPropertyValue(name)
      if (value.includes(MEDIA_PREFIX)) {
        const priority = style.getPropertyPriority(name)
        inCss(value, (css) => style.setProperty(name, css, priority))
      }
    }
  }
  for (const element of doc.querySelectorAll('style')) {
    if (isOwnStyleElement(element) || !element.textContent?.includes(MEDIA_PREFIX)) continue
    inCss(element.textContent, (css) => (element.textContent = css))
  }
  for (const url of wanted.keys()) send({ type: 'media', url })

  return {
    received(url, blob) {
      const file = wanted.get(url)
      if (!file || file.state !== 'pending') return
      if (blob) {
        file.state = 'here'
        const address = URL.createObjectURL(blob)
        for (const use of file.uses) use.put(address)
      } else if (file.retry) askAgain(url, file)
      else {
        file.state = 'missing'
        for (const use of file.uses) use.fail?.()
      }
    },
    resume() {
      for (const [url, file] of wanted) if (file.state === 'pending') send({ type: 'media', url })
    },
    retry() {
      for (const [url, file] of wanted) {
        if (file.state === 'missing') askAgain(url, file)
        // On its way, or here but perhaps not whole: once, should it fail.
        else file.retry = true
      }
    },
  }
}
