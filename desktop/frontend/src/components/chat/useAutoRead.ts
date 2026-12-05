import { useCallback, useLayoutEffect, useRef } from 'react'

/**
 * Marks messages read once each has stayed readable — its end on screen, or
 * scrolled past — for `seconds` in a row. The delay belongs to each message, not
 * to the conversation: skimming past a message does not mark it, however long
 * the thread has been open. A message that stops being readable before its time
 * is up (scrolled back above its end, the window losing focus) starts over the
 * next time it is readable. Switching or closing the conversation drops every
 * pending message. 0 marks at once; a negative delay never marks.
 *
 * `readableIds` measures the current view; null means nobody is looking (the
 * window is in the background), which cancels everything pending.
 */
export function useAutoRead(
  openKey: string,
  seconds: number,
  readableIds: () => string[] | null,
  markRead: (ids: string[]) => void,
) {
  const latestReadable = useRef(readableIds)
  const latestMark = useRef(markRead)
  // The timer each waiting id belongs to. Ids that become readable in the same
  // check share one timer, so they are marked together in one request.
  const pending = useRef(new Map<string, ReturnType<typeof setTimeout>>())
  // How many waiting ids each timer still has, so it is cleared with its last.
  const timerIds = useRef(new Map<ReturnType<typeof setTimeout>, number>())
  const due = useRef(new Set<string>())
  const check = useRef<() => void>(() => {})

  useLayoutEffect(() => {
    latestReadable.current = readableIds
    latestMark.current = markRead
  }, [readableIds, markRead])

  const cancel = useCallback((id: string) => {
    const timer = pending.current.get(id)
    pending.current.delete(id)
    due.current.delete(id)
    if (timer === undefined) return
    const left = (timerIds.current.get(timer) ?? 1) - 1
    if (left > 0) {
      timerIds.current.set(timer, left)
    } else {
      timerIds.current.delete(timer)
      clearTimeout(timer)
    }
  }, [])

  const cancelAll = useCallback(() => {
    for (const timer of timerIds.current.keys()) clearTimeout(timer)
    timerIds.current.clear()
    pending.current.clear()
    due.current.clear()
  }, [])

  check.current = () => {
    if (!openKey || seconds < 0) return cancelAll()
    const ids = latestReadable.current()
    if (!ids) return cancelAll()
    const readable = new Set(ids)
    for (const id of Array.from(pending.current.keys())) {
      if (!readable.has(id)) cancel(id)
    }
    const ready: string[] = []
    const waiting: string[] = []
    for (const id of ids) {
      if (seconds === 0 || due.current.has(id)) {
        cancel(id)
        ready.push(id)
      } else if (!pending.current.has(id)) {
        waiting.push(id)
      }
    }
    if (waiting.length > 0) {
      const timer = setTimeout(() => {
        for (const [id, owner] of pending.current) {
          if (owner === timer) due.current.add(id)
        }
        check.current()
      }, seconds * 1000)
      for (const id of waiting) pending.current.set(id, timer)
      timerIds.current.set(timer, waiting.length)
    }
    if (ready.length > 0) latestMark.current(ready)
  }

  useLayoutEffect(() => cancelAll, [openKey, seconds, cancelAll])

  return useCallback(() => check.current(), [openKey, seconds])
}
