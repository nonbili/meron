import {
  Car,
  Clock,
  Flag,
  Lightbulb,
  PawPrint,
  Search,
  Shapes,
  Smile,
  Trophy,
  Utensils,
  type LucideIcon,
} from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { loadEmoji, searchEmoji, type EmojiCategory } from '../../lib/emoji'
import { useTranslation } from '../../lib/i18n'
import { recentReactions$, rememberReaction } from '../../states/reactions'

const TAB_ICONS: Record<string, LucideIcon> = {
  recent: Clock,
  smileys: Smile,
  animals: PawPrint,
  food: Utensils,
  travel: Car,
  activities: Trophy,
  objects: Lightbulb,
  symbols: Shapes,
  flags: Flag,
}

const NONE: string[] = []

/** Every emoji there is, to react or write with. */
export function EmojiPicker({
  label,
  taken = NONE,
  note,
  onClose,
  stays = false,
  onPick,
}: {
  /** What picking one does. */
  label: string
  /** Those that can't be picked again. */
  taken?: string[]
  note?: string
  onClose: () => void
  /** Whether it stays open for another. */
  stays?: boolean
  onPick: (emoji: string) => void
}) {
  const { t } = useTranslation()
  const [categories, setCategories] = useState<EmojiCategory[]>([])
  const [query, setQuery] = useState('')
  // As it was when opened: nothing moves under the pointer on picking several.
  const [recent] = useState(() => recentReactions$.peek())
  const search = useRef<HTMLInputElement>(null)
  const list = useRef<HTMLDivElement>(null)
  // The section at the top of the list, whose tab is lit.
  const [current, setCurrent] = useState('')

  useEffect(() => {
    let shown = true
    loadEmoji()
      .then((loaded) => shown && setCategories(loaded))
      .catch(console.error)
    return () => {
      shown = false
    }
  }, [])

  const searching = query.trim() !== ''
  const found = useMemo(() => (searching ? searchEmoji(categories, query) : []), [categories, query, searching])
  const names = useMemo(
    () => new Map(categories.flatMap((category) => category.emoji.map((item) => [item.emoji, item.name] as const))),
    [categories],
  )

  const sections = useMemo(
    () => [
      ...(recent.length > 0 ? [{ id: 'recent', emoji: recent }] : []),
      ...categories.map(({ id, emoji }) => ({ id, emoji: emoji.map((item) => item.emoji) })),
    ],
    [categories, recent],
  )
  const active = sections.some(({ id }) => id === current) ? current : sections[0]?.id

  const sectionTop = (section: Element) =>
    section.getBoundingClientRect().top - list.current!.getBoundingClientRect().top
  const followScroll = () => {
    const above = [...(list.current?.querySelectorAll('[data-category]') ?? [])].filter((el) => sectionTop(el) <= 8)
    const top = above.at(-1)?.getAttribute('data-category')
    if (top) setCurrent(top)
  }
  const showSection = (id: string) => {
    const section = list.current?.querySelector(`[data-category="${id}"]`)
    if (!section) return
    list.current!.scrollTop += sectionTop(section)
    setCurrent(id)
  }

  const pick = (emoji: string, byKeyboard = false) => {
    if (!stays) onClose()
    rememberReaction(emoji)
    const focused = document.activeElement as HTMLElement | null
    onPick(emoji)
    if (!stays) return
    // What it is put in took the focus. Typing goes on to look for another,
    // also after a click on a button, which Space would else press again.
    const back = byKeyboard ? focused : search.current
    back?.focus()
  }
  const grid = (emoji: string[]) => (
    <div className="grid w-[20.75rem] max-w-full grid-cols-9 gap-1">
      {emoji.map((item) => {
        const reacted = taken.includes(item)
        return (
          <button
            key={item}
            type="button"
            disabled={reacted}
            aria-pressed={reacted}
            title={names.get(item)}
            aria-label={`${label} ${item}`}
            onClick={(event) => pick(item, event.detail === 0)}
            className={`flex h-8 w-8 items-center justify-center rounded-lg text-lg ${
              reacted ? 'bg-accent/15' : 'cursor-pointer hover:bg-hover'
            }`}
          >
            {item}
          </button>
        )
      })}
    </div>
  )
  const section = (id: string, title: string, emoji: string[]) => (
    // Sections out of view are not laid out: there are some 1,800 emoji.
    <section
      key={id}
      data-category={id}
      aria-label={title}
      style={{
        contentVisibility: 'auto',
        containIntrinsicSize: `auto ${Math.ceil(emoji.length / 9) * 36 + 24}px`,
      }}
    >
      <h3 className="px-1 pt-2 pb-1 text-[0.6875rem] font-medium text-secondary">{title}</h3>
      {grid(emoji)}
    </section>
  )

  return (
    <div role="group" aria-label={label} className="w-[21.5rem] max-w-full px-1.5 py-1">
      <div className="relative">
        <Search size={14} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-secondary" />
        <input
          ref={search}
          autoFocus
          type="text"
          value={query}
          onChange={(event) => {
            setQuery(event.target.value)
            // The best matches come first, and Enter takes the very first.
            if (list.current) list.current.scrollTop = 0
            setCurrent('')
          }}
          onKeyDown={(event) => {
            // Enter that ends an input method's composition picks nothing.
            // WebKit reports it as composed already, but keeps its key code.
            if (event.key !== 'Enter' || event.nativeEvent.isComposing || event.keyCode === 229) return
            const first = found.find((item) => !taken.includes(item.emoji))
            if (first) pick(first.emoji)
          }}
          placeholder={t('chat.emoji.search')}
          aria-label={t('chat.emoji.search')}
          className="w-full rounded-lg border border-border/70 bg-raised py-1.5 pl-8 pr-3 text-xs text-primary placeholder:text-secondary/70 focus:border-accent focus:outline-none"
        />
      </div>
      {!searching && (
        // Its height is kept while the emoji are read: the menu is placed before.
        <div className="-mx-2.5 mt-1 flex h-9 border-b border-border/60 px-2.5">
          {sections.map(({ id }) => {
            const Icon = TAB_ICONS[id]
            return (
              <button
                key={id}
                type="button"
                title={t(`chat.emoji.${id}`)}
                aria-label={t(`chat.emoji.${id}`)}
                aria-current={id === active}
                onClick={() => showSection(id)}
                className={`-mb-px flex flex-1 cursor-pointer items-center justify-center border-b-2 transition-colors ${
                  id === active ? 'border-accent text-accent' : 'border-transparent text-secondary hover:text-primary'
                }`}
              >
                <Icon size={16} />
              </button>
            )
          })}
        </div>
      )}
      {/* A set height: the menu is placed before the emoji are read. The
          negative margin puts the scrollbar at the menu's edge. */}
      <div
        ref={list}
        onScroll={searching ? undefined : followScroll}
        className="-mr-2.5 h-64 overflow-y-auto overscroll-contain"
      >
        {searching
          ? found.length > 0
            ? grid(found.map((item) => item.emoji))
            : categories.length > 0 && <p className="py-8 text-center text-xs text-secondary">{t('chat.emoji.none')}</p>
          : sections.map(({ id, emoji }) => section(id, t(`chat.emoji.${id}`), emoji))}
      </div>
      {note && <p className="px-1 pt-1 text-[0.6875rem] text-secondary">{note}</p>}
    </div>
  )
}
