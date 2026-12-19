// Only explicit website, email and telephone destinations. Do not resolve
// relative links against the desktop app, nor allow executable schemes.
export function safeImageHref(raw: unknown): string | null {
  // Browsers ignore the whitespace around an href; inside it, it is ambiguous.
  const value = typeof raw === 'string' ? raw.trim() : raw
  if (
    typeof value !== 'string' ||
    !/^(?:https?:\/\/|mailto:|tel:)/i.test(value) ||
    /[\s\u0000-\u001f\u007f]/u.test(value)
  )
    return null
  try {
    const url = new URL(value)
    if ((url.protocol === 'http:' || url.protocol === 'https:') && (!url.hostname || url.username || url.password))
      return null
    if ((url.protocol === 'mailto:' || url.protocol === 'tel:') && !url.pathname) return null
    return value
  } catch {
    return null
  }
}

// The image node can represent an anchor containing just that image. Leave
// mixed text/image anchors to the existing editor and unsupported warning.
export function imageLinkOf(image: Element): string | null {
  const anchor = image.parentElement
  if (anchor?.localName !== 'a' || anchor.children.length !== 1 || anchor.textContent?.trim()) return null
  return safeImageHref(anchor.getAttribute('href'))
}
