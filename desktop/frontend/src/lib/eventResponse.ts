export function isTentative(response: string | undefined): boolean {
  return response === 'tentative'
}

export function isUnanswered(response: string | undefined): boolean {
  return response === 'needs-action'
}
