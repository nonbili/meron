/** Shows the browser's file chooser. Resolves with the chosen files, or null
 *  when the user cancelled. Browsers show it only right after a click. */
export function chooseBrowserFiles(options: { accept?: string; multiple?: boolean }): Promise<File[] | null> {
  return new Promise((resolve) => {
    const input = document.createElement('input')
    input.type = 'file'
    input.multiple = options.multiple ?? false
    if (options.accept) input.accept = options.accept
    input.style.display = 'none'
    document.body.appendChild(input)
    const done = (files: File[] | null) => {
      input.remove()
      resolve(files && files.length > 0 ? files : null)
    }
    input.addEventListener('change', () => done(Array.from(input.files ?? [])), { once: true })
    input.addEventListener('cancel', () => done(null), { once: true })
    input.click()
  })
}
