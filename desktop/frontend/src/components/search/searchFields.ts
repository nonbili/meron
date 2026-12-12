import type { SearchFields } from '../../generated/protocol'

export type { SearchFields } from '../../generated/protocol'

/** Whether nothing is filled in. */
export function fieldsEmpty(fields: SearchFields) {
  return (
    !fields.unread &&
    !fields.starred &&
    !fields.has_attachment &&
    [fields.from, fields.to, fields.subject, fields.tags, fields.words, fields.after, fields.before].every(
      (value) => !value.trim(),
    )
  )
}

export const EMPTY_FIELDS: SearchFields = {
  from: '',
  to: '',
  subject: '',
  tags: '',
  words: '',
  after: '',
  before: '',
  unread: false,
  starred: false,
  has_attachment: false,
}
