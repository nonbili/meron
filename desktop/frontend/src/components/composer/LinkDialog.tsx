import { useEffect, useId, useRef, useState } from 'react'
import { getMarkRange } from '@tiptap/core'
import { AllSelection, TextSelection } from '@tiptap/pm/state'
import type { Editor } from '@tiptap/react'
import { Link2, X } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { handleEditUndoKeyDown } from '../../lib/editUndo'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { Dialog } from '../dialog/Dialog'
import { LINK_DIALOG_META } from './composerLink'
import { Form } from '../field/Form'

export function LinkDialog({
  editor,
  onClose,
  portalContainer,
}: {
  editor: Editor
  onClose: () => void
  portalContainer?: HTMLElement
}) {
  const [link] = useState(() => linkAtCaret(editor))
  const previous = (link?.attrs.href as string | undefined) ?? ''
  // What the link covers: the selection, or with only a caret, the link it is
  // on (the one whose address is shown, where two meet). Nothing selected and
  // no link here: the text goes in at the caret.
  const [range] = useState(() => {
    const selection = editor.state.selection
    const { empty, $from } = selection
    // Select All reaches past the paragraphs: kept to the text in them.
    const { from, to } = selection instanceof AllSelection ? TextSelection.between($from, selection.$to) : selection
    if (!empty || !link) return { from, to }
    // Looked up from inside the link: at its edge the lookup prefers the text after.
    const inside = $from.nodeBefore && link.isInSet($from.nodeBefore.marks) ? from - 1 : from
    return getMarkRange(editor.state.doc.resolve(inside), link.type, link.attrs) ?? { from, to }
  })
  // Line breaks, and other inline nodes (images), as new lines: the dialog
  // then leaves the text as it is.
  const [initialText] = useState(() => editor.state.doc.textBetween(range.from, range.to, '\n', '\n'))
  // Formatting picked for the next text (Bold at an empty caret), which
  // restoring the selection would drop.
  const [storedMarks] = useState(() => editor.state.storedMarks)

  const apply = (href: string, text = initialText) => {
    if (!editor.isDestroyed) {
      const chain = editor.chain().focus().setTextSelection(range)
      if (href && (text !== initialText || range.from === range.to)) {
        // New text, or none to link: the label (the URL itself when none is
        // given, as in Gmail) replaces the range. Checked first, as setLink
        // would: an address the link refuses must not leave its text behind.
        // It keeps the formatting around it, as typed text would, and comes
        // with its link, so the old one isn't carried over onto it
        // (keepReplacedLinks). Links don't grow as you type at their end, so
        // this is how a label gets in without selecting text first.
        const label = text.trim() ? text : href
        const $from = editor.state.doc.resolve(range.from)
        // Nor where links can't go (a code block): the text would go in bare.
        if (editor.can().setLink({ href }) && $from.parent.type.allowsMarkType(editor.schema.marks.link)) {
          chain
            .command(({ tr, state }) => {
              const linkType = state.schema.marks.link
              const $from = tr.doc.resolve(range.from)
              const around =
                (range.from === range.to
                  ? (storedMarks ?? $from.marks())
                  : $from.marksAcross(tr.doc.resolve(range.to))) ?? []
              // Not those a link can't share text with (inline code).
              const marks = linkType
                .create({ ...link?.attrs, href })
                .addToSet(around.filter((mark) => !mark.type.excludes(linkType)))
              tr.replaceWith(range.from, range.to, state.schema.text(label, marks)).setMeta(LINK_DIALOG_META, true)
              return true
            })
            .setTextSelection(range.from + label.length)
            .run()
        }
      } else if (href) chain.extendMarkRange('link').setLink({ href }).run()
      else chain.extendMarkRange('link').unsetLink().run()
    }
    onClose()
  }

  return (
    <LinkUrlDialog
      initialText={initialText}
      initialUrl={previous}
      onSubmit={apply}
      onRemove={previous ? () => apply('') : undefined}
      onClose={onClose}
      portalContainer={portalContainer}
    />
  )
}

/** The link form on its own: asks for the text to show and an address, and
 *  hands both over, the address trimmed. Shared by the rich editor's
 *  LinkDialog and plain-text bodies. */
export function LinkUrlDialog({
  initialText = '',
  initialUrl = '',
  onSubmit,
  onRemove,
  onClose,
  portalContainer,
}: {
  initialUrl?: string
  initialText?: string
  onSubmit: (url: string, text: string) => void
  onRemove?: () => void
  onClose: () => void
  portalContainer?: HTMLElement
}) {
  const { t } = useTranslation()
  const id = useId()
  const input = useRef<HTMLInputElement>(null)
  const [text, setText] = useState(initialText)
  // A one-line field would flatten text spanning lines: that text stays as it is.
  const [editsText] = useState(() => !initialText.includes('\n'))
  const [url, setUrl] = useState(initialUrl)

  useEffect(() => {
    input.current?.select()
  }, [])

  return (
    <Dialog
      onClose={onClose}
      initialFocusRef={input}
      portalContainer={portalContainer}
      aria-labelledby={`${id}-title`}
      className="max-w-sm p-6"
      onKeyDown={(event) => {
        handleEditUndoKeyDown(event.nativeEvent)
        // The shared dialog traps Tab at the document; composer shortcuts stay here.
        if (event.key !== 'Tab') event.stopPropagation()
      }}
    >
      <Form
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault()
          event.stopPropagation()
          onSubmit(url.trim(), text)
        }}
      >
        <div className="flex items-center justify-between gap-4">
          <div className="flex items-center gap-3">
            <div className="flex h-9 w-9 items-center justify-center rounded-2xl bg-accent/10 text-accent">
              <Link2 size={17} />
            </div>
            <h2 id={`${id}-title`} className="text-[0.9375rem] font-bold tracking-tight">
              {t('composer.toolbar.link')}
            </h2>
          </div>
          <IconButton icon={X} iconSize={15} label={t('buttons.close')} size="sm" onClick={onClose} />
        </div>
        {editsText && (
          <div className="flex flex-col gap-2">
            <label htmlFor={`${id}-text`} className="text-xs font-medium text-secondary">
              {t('composer.link.text')}
            </label>
            <input
              id={`${id}-text`}
              value={text}
              onChange={(event) => setText(event.target.value)}
              autoComplete="off"
              className={inputClass}
            />
          </div>
        )}
        <div className="flex flex-col gap-2">
          <label htmlFor={id} className="text-xs font-medium text-secondary">
            {t('composer.link.url')}
          </label>
          <input
            ref={input}
            id={id}
            value={url}
            onChange={(event) => setUrl(event.target.value)}
            placeholder="https://"
            inputMode="url"
            autoComplete="off"
            spellCheck={false}
            className={inputClass}
          />
        </div>
        <div className="flex items-center justify-end gap-2">
          {onRemove && (
            <Button variant="ghost" className="mr-auto" onClick={onRemove}>
              {t('composer.link.remove')}
            </Button>
          )}
          <Button variant="secondary" onClick={onClose}>
            {t('buttons.cancel')}
          </Button>
          <Button type="submit" disabled={!url.trim() && !onRemove}>
            {t('buttons.save')}
          </Button>
        </div>
      </Form>
    </Dialog>
  )
}

const inputClass =
  'w-full rounded-xl border border-border bg-hover px-3.5 py-2.5 text-[0.8125rem] text-primary placeholder-secondary focus:outline-none focus:ring-1 focus:ring-accent'

/** The link in the selection, or the one the caret is on, just after, or
 *  (at the start of a line) just before: links don't extend past their ends
 *  (see composerLink), so the editor no longer counts those spots as in one. */
export function linkAtCaret(editor: Editor) {
  const { $from, from, to, empty } = editor.state.selection
  const type = editor.schema.marks.link
  if (!type) return undefined
  if (!empty) {
    // The first link in the selection: its left edge reads the text before it.
    let found: ReturnType<typeof type.isInSet>
    editor.state.doc.nodesBetween(from, to, (node) => {
      found ??= type.isInSet(node.marks)
      return !found
    })
    return found
  }
  return (
    type.isInSet($from.marks()) ??
    type.isInSet($from.nodeBefore?.marks ?? []) ??
    // At the start of a line, the link it opens.
    ($from.nodeBefore ? undefined : type.isInSet($from.nodeAfter?.marks ?? []))
  )
}
