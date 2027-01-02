import { useEffect, useRef, useState } from 'react'
import { Tag, X } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import {
  addThreadsTag,
  loadTagCounts,
  setThreadsTags,
  tagsAfter,
  tagsByThread,
  tagUse,
  type TagChange,
  type TagCount,
} from '../../states/mailTags'
import { showToast, ui$ } from '../../states/ui'
import { IconButton } from '../button/IconButton'
import { Dialog } from './Dialog'

// Edits the tags of one thread, or of several at once. A tag only some of them
// have says how many, and is offered again below to give it to the rest.
export function TagDialog({ threadIds }: { threadIds: string[] }) {
  const { t } = useTranslation()
  const [tags, setTags] = useState(() => tagsByThread(threadIds))
  const latest = useRef(tags)
  const [known, setKnown] = useState<TagCount[]>([])
  const [input, setInput] = useState('')
  const [invalid, setInvalid] = useState(false)

  useEffect(() => {
    void loadTagCounts().then(setKnown, () => setKnown([]))
  }, [])

  const onClose = () => ui$.tagThreadIds.set([])

  const show = ({ saved, error }: TagChange) => {
    latest.current = new Map([...latest.current, ...tagsAfter(threadIds, saved)])
    setTags(latest.current)
    if (saved.size === 0) {
      setInvalid(true)
      return
    }
    setInput('')
    setInvalid(false)
    if (error !== undefined) showToast(error instanceof Error ? error.message : String(error), 'error')
  }
  const add = (tag: string) => void addThreadsTag(threadIds, tag, () => latest.current).then(show)
  const remove = (tag: string) => void setThreadsTags(threadIds, [], [tag]).then(show)

  const use = tagUse(tags)
  const query = input.trim().toLowerCase()
  const suggestions = known
    .filter(({ tag }) => use.get(tag) !== threadIds.length && tag.includes(query))
    .sort((a, b) => b.count - a.count)
    .slice(0, 12)

  return (
    <Dialog onClose={onClose} aria-label={t('tags.title')} className="max-w-sm p-6 flex flex-col gap-4">
      <div className="flex items-center justify-between gap-4">
        <div className="flex items-center gap-3 min-w-0">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-2xl bg-accent/10 text-accent">
            <Tag size={17} />
          </div>
          <h2 className="text-[0.9375rem] font-bold tracking-tight leading-tight">{t('tags.title')}</h2>
        </div>
        <IconButton icon={X} iconSize={15} label={t('buttons.close')} size="sm" onClick={onClose} />
      </div>

      {use.size > 0 && (
        <div className="flex max-h-[40vh] flex-wrap gap-1.5 overflow-y-auto">
          {[...use].map(([tag, count]) => (
            <button
              key={tag}
              onClick={() => remove(tag)}
              aria-label={t('tags.remove', { tag })}
              className={`flex items-center gap-1 rounded-lg border px-2 py-1 text-xs font-medium cursor-pointer ${
                count === threadIds.length
                  ? 'border-transparent bg-accent/10 text-accent hover:bg-accent/20'
                  : 'border-dashed border-border text-secondary hover:bg-hover hover:text-primary'
              }`}
            >
              {tag}
              {count < threadIds.length && (
                <span className="font-normal opacity-70">
                  {count}/{threadIds.length}
                </span>
              )}
              <X size={11} />
            </button>
          ))}
        </div>
      )}

      <div className="flex flex-col gap-2">
        <input
          autoFocus
          value={input}
          onChange={(event) => {
            setInput(event.target.value)
            setInvalid(false)
          }}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && input.trim()) add(input)
          }}
          placeholder={t('tags.placeholder')}
          className="w-full rounded-xl bg-hover px-3.5 py-2.5 text-[0.8125rem] text-primary placeholder-secondary focus:ring-1 focus:ring-accent focus:bg-chats border border-transparent transition-all duration-150"
        />
        {invalid && <p className="text-[0.6875rem] text-rose-500 px-1 font-medium">{t('tags.invalid')}</p>}
      </div>

      {suggestions.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {suggestions.map(({ tag }) => (
            <button
              key={tag}
              onClick={() => add(tag)}
              className="rounded-lg bg-hover px-2 py-1 text-xs font-medium text-secondary cursor-pointer hover:text-primary"
            >
              {tag}
            </button>
          ))}
        </div>
      )}
    </Dialog>
  )
}
