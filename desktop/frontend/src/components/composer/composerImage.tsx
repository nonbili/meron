import { useEffect, useRef, useState } from 'react'
import { Link2, X } from 'lucide-react'
import { ReactNodeViewRenderer, NodeViewWrapper } from '@tiptap/react'
import { Image as TiptapImage } from '@tiptap/extension-image'
import { mergeAttributes } from '@tiptap/core'
import { imageLinkOf, safeImageHref } from '../../lib/imageLink'
import { useTranslation } from '../../lib/i18n'

const SMALL_IMAGE_WIDTH = 56

function ImageNodeView({ editor, node, updateAttributes, selected }: any) {
  const { t } = useTranslation()
  const imgRef = useRef<HTMLImageElement>(null)
  const [resizing, setResizing] = useState(false)

  const handleMouseDown = (e: React.MouseEvent, corner: 'tl' | 'tr' | 'bl' | 'br') => {
    e.preventDefault()
    setResizing(true)

    const startX = e.clientX
    const startWidth = imgRef.current?.offsetWidth || node.attrs.width || 300

    const handleMouseMove = (moveEvent: MouseEvent) => {
      const deltaX = moveEvent.clientX - startX
      let newWidth = startWidth
      if (corner === 'tr' || corner === 'br') {
        newWidth = startWidth + deltaX
      } else {
        newWidth = startWidth - deltaX
      }
      newWidth = Math.max(50, newWidth)
      updateAttributes({ width: `${newWidth}px` })
    }

    const handleMouseUp = () => {
      setResizing(false)
      document.removeEventListener('mousemove', handleMouseMove)
      document.removeEventListener('mouseup', handleMouseUp)
    }

    document.addEventListener('mousemove', handleMouseMove)
    document.addEventListener('mouseup', handleMouseUp)
  }

  const src = node.attrs.src
  const alt = node.attrs.alt
  const width = node.attrs.width
  const height = node.attrs.height
  const linkHref = safeImageHref(node.attrs.linkHref)
  // A social icon of 16–24px has no room for the link badge: it goes beside it.
  const [small, setSmall] = useState(false)
  useEffect(() => {
    const img = imgRef.current
    if (!linkHref || !img || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(() => setSmall(img.offsetWidth > 0 && img.offsetWidth < SMALL_IMAGE_WIDTH))
    observer.observe(img)
    return () => observer.disconnect()
  }, [linkHref])

  return (
    <NodeViewWrapper className="relative inline-block my-2 max-w-full">
      <div
        className={`relative inline-block rounded-lg group overflow-hidden ${
          selected ? 'ring-2 ring-accent shadow-lg' : ''
        }`}
      >
        <img
          ref={imgRef}
          src={src}
          alt={alt}
          width={width}
          height={height}
          className="block max-w-full h-auto rounded-lg select-none"
          style={{ width: width || undefined, height: height || 'auto' }}
        />
        {/* Resize Handles (4 Corners) */}
        <div
          onMouseDown={(e) => handleMouseDown(e, 'tl')}
          className={`absolute top-1.5 left-1.5 h-2.5 w-2.5 rounded bg-accent border border-white cursor-nwse-resize shadow-md transition-all ${
            resizing ? 'scale-110 bg-accent/90' : 'opacity-0 group-hover:opacity-100'
          }`}
          title={t('composer.imageResize.topLeft')}
        />
        <div
          onMouseDown={(e) => handleMouseDown(e, 'tr')}
          className={`absolute top-1.5 right-1.5 h-2.5 w-2.5 rounded bg-accent border border-white cursor-nesw-resize shadow-md transition-all ${
            resizing ? 'scale-110 bg-accent/90' : 'opacity-0 group-hover:opacity-100'
          }`}
          title={t('composer.imageResize.topRight')}
        />
        <div
          onMouseDown={(e) => handleMouseDown(e, 'bl')}
          className={`absolute bottom-1.5 left-1.5 h-2.5 w-2.5 rounded bg-accent border border-white cursor-nesw-resize shadow-md transition-all ${
            resizing ? 'scale-110 bg-accent/90' : 'opacity-0 group-hover:opacity-100'
          }`}
          title={t('composer.imageResize.bottomLeft')}
        />
        <div
          onMouseDown={(e) => handleMouseDown(e, 'br')}
          className={`absolute bottom-1.5 right-1.5 h-2.5 w-2.5 rounded bg-accent border border-white cursor-nwse-resize shadow-md transition-all ${
            resizing ? 'scale-110 bg-accent/90' : 'opacity-0 group-hover:opacity-100'
          }`}
          title={t('composer.imageResize.bottomRight')}
        />
      </div>
      {/* The link only goes out in the mail; the image never opens it here.
          Shown so it isn't carried along unseen (from a paste, say), and
          removable without editing the HTML. Outside the image's clipped box,
          so that beside a small icon it isn't cut off. */}
      {linkHref && (
        <div
          contentEditable={false}
          className={`absolute flex items-center gap-1 rounded-full bg-black/60 px-1.5 py-0.5 text-white shadow-md ${
            small ? 'bottom-0 left-full ml-1' : 'bottom-1.5 left-1/2 -translate-x-1/2'
          }`}
          title={t('composer.imageLink.title', { href: linkHref })}
          data-image-link
        >
          <Link2 size={12} aria-hidden />
          {/* Hidden through the editor's own attribute: the node view is not
              rerendered when the editor turns read-only (Edit HTML) or back. */}
          <button
            type="button"
            className="flex rounded-full hover:bg-white/20 [.ProseMirror[contenteditable=false]_&]:hidden"
            title={t('composer.imageLink.remove')}
            aria-label={t('composer.imageLink.remove')}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => editor.isEditable && updateAttributes({ linkHref: null })}
          >
            <X size={12} aria-hidden />
          </button>
        </div>
      )}
    </NodeViewWrapper>
  )
}

export const ResizableImage = TiptapImage.extend({
  addAttributes() {
    return {
      ...this.parent?.(),
      linkHref: {
        default: null,
        rendered: false,
        parseHTML: imageLinkOf,
      },
      width: {
        default: null,
        parseHTML: (element) => element.getAttribute('width'),
        renderHTML: (attributes) => {
          if (!attributes.width) return {}
          return { width: attributes.width }
        },
      },
      height: {
        default: null,
        parseHTML: (element) => element.getAttribute('height'),
        renderHTML: (attributes) => {
          if (!attributes.height) return {}
          return { height: attributes.height }
        },
      },
    }
  },
  renderHTML({ node, HTMLAttributes }) {
    const image = ['img', mergeAttributes(this.options.HTMLAttributes, HTMLAttributes)] as const
    const href = safeImageHref(node.attrs.linkHref)
    // The editor node view remains a non-clickable, resizable image. Only
    // the serialized mail contains the anchor; it never opens in the editor.
    return href ? ['a', { href }, [image[0], image[1]]] : [image[0], image[1]]
  },
  addNodeView() {
    return ReactNodeViewRenderer(ImageNodeView)
  },
})
