import { closeMessageTab } from '../../states/compose'
import { compose$ } from '../../states/composeState'
import { closeCurrentConversation, kanban$, kanbanThreadTabOnScreen } from '../../states/kanban'

/** Close the card conversation on screen, in Current or kept in a tab of its
 * own, as Esc does, and hand keyboard focus to the
 * card it was opened from, which keeps looking selected (kanban$.keyboardCard),
 * so the closed thread is still the one the keyboard is on. The card is found
 * before closing, while it is still the active one. A thread can sit in two
 * columns of a board, so the pane's own column decides. With a tab on screen
 * after closing, focus stays where it is. */
export function closeConversationToCard() {
  // A card kept in a tab of its own on screen goes with its tab, as one in
  // Current would. Otherwise the card in Current closes, even behind another
  // (compose or reader) tab.
  const kept = kanbanThreadTabOnScreen()
  const columnKey = (kept ? kept.columnKey : '') || kanban$.paneColumnKey.peek()
  const column = [...document.querySelectorAll<HTMLElement>('[data-kanban-column]')].find(
    (element) => element.dataset.kanbanColumn === columnKey,
  )
  const card = column?.querySelector<HTMLElement>('[data-thread-row][data-active]')
  const threadId = kept?.threadId ?? kanban$.paneThreadId.peek()
  const focusCard = () => {
    // A conversation or tab still on screen (one that closing brought forward)
    // owns the pane and the keyboard; the card isn't shown as selected behind it.
    if (kanban$.paneThreadId.peek() || compose$.activeTab.peek()) return
    if (!card?.isConnected) return
    kanban$.keyboardCard.set({ threadId, columnKey })
    card.focus()
  }
  if (kept) void closeMessageTab(kept.id).then(focusCard)
  else {
    closeCurrentConversation()
    focusCard()
  }
}
