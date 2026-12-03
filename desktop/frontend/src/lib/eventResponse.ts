/** Whether a calendar item is drawn as not settled (dashed, without its fill):
 * an invitation the user said maybe to, or one put in the calendar before any
 * answer (the core's `needs-action`, see the auto-add invitations setting). */
export function looksTentative(response: string | undefined): boolean {
  return response === 'tentative' || response === 'needs-action'
}
