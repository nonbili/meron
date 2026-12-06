import { expect, it, mock } from 'bun:test'

const invoked: string[] = []
let chosen: File[] | null = null
mock.module('./bridge', () => ({
  invoke: (command: string) => {
    invoked.push(command)
    return Promise.resolve({ cancelled: true })
  },
}))
mock.module('./wails', () => ({ isServedToWebBrowser: () => Promise.resolve(true) }))
mock.module('./browserFilePicker', () => ({ chooseBrowserFiles: () => Promise.resolve(chosen) }))

const { pickFiles, pickImageFile } = await import('./nativeFilePicker')

it('picks in the browser in the web version, without a round trip to the server', async () => {
  chosen = [new File(['x'], 'a.txt', { type: 'text/plain' })]
  expect((await pickFiles()).map((file) => file.name)).toEqual(['a.txt'])
  chosen = null
  expect(await pickFiles()).toEqual([])
  expect(invoked).toEqual([])
})

it('refuses a file that is not an image when an image was asked for', async () => {
  chosen = [new File(['x'], 'a.txt', { type: 'text/plain' })]
  await expect(pickImageFile()).rejects.toThrow('not an image')
  chosen = [new File(['x'], 'a.png', { type: 'image/png' })]
  expect((await pickImageFile())?.name).toBe('a.png')
})

it('leaves a file of no known type to the server, as browsers give none for some images', async () => {
  chosen = [new File(['x'], 'photo.heic')]
  expect((await pickImageFile())?.name).toBe('photo.heic')
})
