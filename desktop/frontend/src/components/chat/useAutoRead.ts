import { useCallback, useLayoutEffect, useRef } from 'react'

// The delay belongs to an active conversation. When it expires, measure the
// current viewport and unread flags instead of marking a snapshot from open.
export function useAutoRead(openKey: string, seconds: number, markVisibleRead: () => void) {
  const latest = useRef(markVisibleRead)
  const elapsed = useRef(false)

  useLayoutEffect(() => {
    latest.current = markVisibleRead
  }, [markVisibleRead])

  useLayoutEffect(() => {
    if (!openKey || seconds <= 0) return
    const timer = setTimeout(() => {
      elapsed.current = true
      latest.current()
    }, seconds * 1000)
    return () => {
      clearTimeout(timer)
      elapsed.current = false
    }
  }, [openKey, seconds])

  return useCallback(() => {
    if (openKey && (seconds === 0 || (seconds > 0 && elapsed.current))) latest.current()
  }, [openKey, seconds])
}
