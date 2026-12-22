/** Runs `task` soon, once however often it is asked for. Not at an animation
 *  frame: browsers hold those back in a frame that is hidden or off screen,
 *  which is when a message is first measured. */
export function coalesce(task: () => void): { schedule: () => void; cancel: () => void } {
  let timer: ReturnType<typeof setTimeout> | undefined
  return {
    schedule() {
      timer ??= setTimeout(() => {
        timer = undefined
        task()
      }, 0)
    },
    cancel() {
      clearTimeout(timer)
      timer = undefined
    },
  }
}

/** Copies from inside the frame, where the click is: the browser may not let
 *  the app's page do it after the fact. */
export function copyHere(doc: Document, text: string): boolean {
  const field = doc.createElement('textarea')
  field.value = text
  field.style.cssText = 'position:fixed;top:0;left:0;opacity:0'
  doc.body.append(field)
  field.select()
  let copied = false
  try {
    copied = doc.execCommand('copy')
  } catch {
    // Left to the app.
  }
  field.remove()
  return copied
}
