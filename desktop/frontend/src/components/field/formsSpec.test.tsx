import { afterEach, describe, expect, it } from 'bun:test'
import { cleanup, fireEvent, render } from '@testing-library/react'
import { readdirSync, readFileSync } from 'node:fs'
import { join, relative, sep } from 'node:path'

import { submitOnShortcut } from '../../lib/submitShortcut'
import { Form } from './Form'

// The scenarios every frontend replays (see spec/forms.json).
type Key = {
  name: string
  frontends?: string[]
  field: 'multiLine' | 'singleLine'
  press: string
  button?: 'enabled' | 'disabled'
  composing?: boolean
  result: 'submit' | 'newLine' | 'nothing'
}
type SpecForm = { name: string; button: string; frontends?: string[]; exception?: string }
const spec = JSON.parse(readFileSync(join(import.meta.dir, '../../../../../spec/forms.json'), 'utf8')) as {
  keys: Key[]
  forms: SpecForm[]
}
const FRONTEND = 'desktop'
const applies = (item: { frontends?: string[] }) => !item.frontends || item.frontends.includes(FRONTEND)

afterEach(cleanup)

/** The keydown for "Shift+Ctrl+Enter" and the like. */
function keyDown(press: string, composing = false) {
  const parts = press.split('+')
  const key = parts.pop()!
  return {
    key,
    ctrlKey: parts.includes('Ctrl'),
    metaKey: parts.includes('Cmd'),
    shiftKey: parts.includes('Shift'),
    altKey: parts.includes('Alt'),
    isComposing: composing,
    keyCode: composing ? 229 : 13,
  }
}

/** A form as <Form> makes it: a field of several lines, one of one line, and
 *  its main button. */
function FormHarness({ disabled, onSubmit }: { disabled: boolean; onSubmit: () => void }) {
  return (
    <Form
      onSubmit={(event) => {
        event.preventDefault()
        onSubmit()
      }}
    >
      <input aria-label="singleLine" />
      <textarea aria-label="multiLine" />
      <button type="button">Help</button>
      {/* No type: a submit button all the same, the form's main one. */}
      <button disabled={disabled}>Save</button>
    </Form>
  )
}

/** An editor without a <form>, as submitOnShortcut makes it. */
function EditorHarness({ disabled, onSubmit }: { disabled: boolean; onSubmit: () => void }) {
  return (
    <div onKeyDown={submitOnShortcut(disabled ? undefined : onSubmit)}>
      <input aria-label="singleLine" />
      <textarea aria-label="multiLine" />
      <button type="button" disabled={disabled} onClick={onSubmit}>
        Save
      </button>
    </div>
  )
}

// On a Mac, Cmd takes Ctrl's place.
const variants = (key: Key) =>
  key.press.includes('Ctrl') ? [key.press, key.press.replace('Ctrl', 'Cmd')] : [key.press]

for (const [kind, Harness] of [
  ['<Form>', FormHarness],
  ['submitOnShortcut', EditorHarness],
] as const) {
  describe(`spec/forms.json keys, through ${kind}`, () => {
    for (const key of spec.keys.filter(applies)) {
      for (const press of variants(key)) {
        it(`${key.name} (${press})`, () => {
          let submitted = 0
          const view = render(<Harness disabled={key.button === 'disabled'} onSubmit={() => submitted++} />)
          const field = view.getByLabelText(key.field)
          const typed = fireEvent.keyDown(field, keyDown(press, key.composing))
          expect(submitted).toBe(key.result === 'submit' ? 1 : 0)
          // A line break is still typed: nothing took the key away.
          if (key.result === 'newLine') expect(typed).toBe(true)
          if (key.result === 'submit') expect(typed).toBe(false)
        })
      }
    }
  })
}

// Where each of the spec's forms is here, and, where elsewhere, what handles
// its keys. The mail editors keep their own send keys, which the send setting
// decides for the quick reply (see isSendKey).
const FORMS: Record<string, { file: string; keys?: string }> = {
  'task details': { file: 'tasks/TaskEditor.tsx' },
  'contact note': { file: 'contacts/ContactNotes.tsx' },
  contact: { file: 'contacts/ContactEditor.tsx' },
  'calendar event': { file: 'calendar/EventEditorDialog.tsx' },
  'rule import': { file: 'dialog/RulesPanel.tsx' },
  'sync join code': { file: 'dialog/SyncSettingsPanel.tsx' },
  'new mail': { file: 'composer/Composer.tsx' },
  'quick reply': { file: 'chat/QuickReplyComposer.tsx', keys: 'chat/useQuickReply.ts' },
}
// Fields of several lines without a main button: they save as they change.
const SAVED_AS_TYPED = ['dialog/SignatureSettingsCard.tsx']

const components = join(import.meta.dir, '..')
const sources = (readdirSync(components, { recursive: true }) as string[])
  .filter((file) => file.endsWith('.tsx') && !file.includes('.test.'))
  .map((file) => ({
    file: relative(components, join(components, file)).split(sep).join('/'),
    text: readFileSync(join(components, file), 'utf8'),
  }))

/** Whether a component has a field of more than one line someone can type in:
 *  a <textarea> that isn't read-only, or a rich-text editor. */
function editsSeveralLines(text: string) {
  const textareas = text.split('<textarea').slice(1)
  return (
    textareas.some((rest) => !/^[^]*?\sreadOnly[\s=/][^]*?\/>/.test(rest.slice(0, rest.indexOf('/>') + 2))) ||
    text.includes('<EditorContent')
  )
}

describe('spec/forms.json forms', () => {
  for (const form of spec.forms.filter(applies)) {
    it(`${form.name} goes through the shared handling`, () => {
      const where = FORMS[form.name]
      expect(where).toBeDefined()
      const text = readFileSync(join(components, where.keys ?? where.file), 'utf8')
      expect(/<Form[\s>]|submitOnShortcut\(|isSubmitShortcut\(|isSendKey\(/.test(text)).toBe(true)
    })
  }

  it('lists every form with a field of more than one line', () => {
    const known = new Set([...Object.values(FORMS).map((where) => where.file), ...SAVED_AS_TYPED])
    const unlisted = sources
      .filter(({ file, text }) => editsSeveralLines(text) && !known.has(file))
      .map(({ file }) => file)
    expect(unlisted).toEqual([])
  })

  it('makes every form a <Form>, so Ctrl+Enter submits it', () => {
    const raw = sources
      .filter(({ file, text }) => file !== 'field/Form.tsx' && /<form[\s>]/.test(text))
      .map(({ file }) => file)
    expect(raw).toEqual([])
  })
})
