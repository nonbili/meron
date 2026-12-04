import { afterEach, beforeEach, expect, it } from 'bun:test'
import { pickImageFile } from './nativeFilePicker'
import { setServedToWebBrowser } from './servedToWebBrowser'

const invoked: string[] = []
const realClick = HTMLInputElement.prototype.click
let chosen: File[] | null = null

beforeEach(() => {
  invoked.length = 0
  setServedToWebBrowser(true)
  ;(window as any).go = {
    main: { App: { Invoke: async (command: string) => (invoked.push(command), { cancelled: true }) } },
  }
  HTMLInputElement.prototype.click = function (this: HTMLInputElement) {
    if (chosen) Object.defineProperty(this, 'files', { value: chosen })
    this.dispatchEvent(new Event(chosen ? 'change' : 'cancel'))
  }
})

afterEach(() => {
  setServedToWebBrowser(false)
  HTMLInputElement.prototype.click = realClick
})

it('picks in the browser in the web version, without a round trip to the server', async () => {
  chosen = [new File(['x'], 'a.png', { type: 'image/png' })]
  expect((await pickImageFile())?.name).toBe('a.png')
  chosen = null
  expect(await pickImageFile()).toBeNull()
  expect(invoked).toEqual([])
})

it('refuses a file that is not an image when an image was asked for', async () => {
  chosen = [new File(['x'], 'a.txt', { type: 'text/plain' })]
  await expect(pickImageFile()).rejects.toThrow('not an image')
})

it('leaves a file of no known type to the server, as browsers give none for some images', async () => {
  chosen = [new File(['x'], 'photo.heic')]
  expect((await pickImageFile())?.name).toBe('photo.heic')
})
