import { afterEach, beforeEach, expect, it } from 'bun:test'
import { claimMedia, imageSrc } from './media'

const createObjectURL = URL.createObjectURL
let next = 0
beforeEach(() => {
  next = 0
  URL.createObjectURL = () => `blob:null/${++next}`
})
afterEach(() => void (URL.createObjectURL = createObjectURL))

function claim(html: string) {
  const doc = new DOMParser().parseFromString(html, 'text/html')
  const asked: string[] = []
  const media = claimMedia(doc, (message) => message.type === 'media' && asked.push(message.url))
  return { doc, asked, media }
}
const file = new Blob(['x'])

it('asks for each file once and puts it wherever the mail uses it', () => {
  const { doc, asked, media } = claim(
    `<style>.hero { background: url("/media/a/hero.png") }</style>
     <img id="one" src="/media/a/1.png"><img id="two" src=" /media/a/1.png "><img id="far" src="https://example.com/media/x.png">
     <table id="table" background="/media/a/2.png"></table><video id="video" poster="/media/a/1.png"></video>
     <div id="styled" style="color: red; background-image: url(/media/a/2.png)"></div>`,
  )
  expect(asked.sort()).toEqual(['/media/a/1.png', '/media/a/2.png', '/media/a/hero.png'])
  const one = doc.getElementById('one') as HTMLImageElement
  expect(one.hasAttribute('src')).toBe(false)
  media.received('/media/a/1.png', file)
  media.received('/media/a/2.png', file)
  media.received('/media/a/hero.png', file)
  media.received('/media/not/asked.png', file)
  expect(next).toBe(3)
  for (const id of ['one', 'two']) expect(doc.getElementById(id)!.getAttribute('src')).toBe('blob:null/1')
  expect(doc.getElementById('video')!.getAttribute('poster')).toBe('blob:null/1')
  expect(doc.getElementById('table')!.getAttribute('background')).toBe('blob:null/2')
  expect((doc.getElementById('styled') as HTMLElement).style.backgroundImage).toContain('blob:null/2')
  expect((doc.getElementById('styled') as HTMLElement).style.color).toBe('red')
  expect(doc.querySelector('style')!.textContent).toContain('url("blob:null/3")')
  expect(doc.getElementById('far')!.getAttribute('src')).toBe('https://example.com/media/x.png')
  // Still known by where it is from, for the gallery and the image menu.
  expect(imageSrc(one)).toBe('/media/a/1.png')
})

it('fails a missing picture, then asks again once for each recovery', () => {
  const { doc, asked, media } = claim('<img src="/media/a/1.png"><img src="/media/a/2.png">')
  const failed: number[] = []
  doc.querySelectorAll('img').forEach((image, index) => image.addEventListener('error', () => failed.push(index)))
  asked.length = 0
  media.received('/media/a/1.png', null)
  expect(failed).toEqual([0])
  // One has failed and one is under way: that one gets its retry if it fails.
  media.retry()
  media.retry()
  expect(asked).toEqual(['/media/a/1.png'])
  media.received('/media/a/2.png', null)
  expect(asked).toEqual(['/media/a/1.png', '/media/a/2.png'])
  expect(failed).toEqual([0])
  media.received('/media/a/2.png', null)
  expect(failed).toEqual([0, 1])
  media.received('/media/a/1.png', file)
  media.retry()
  expect(asked).toEqual(['/media/a/1.png', '/media/a/2.png', '/media/a/2.png'])
})

it('asks again for what is under way when a new listener takes over', () => {
  const { asked, media } = claim('<img src="/media/a/1.png"><img src="/media/a/2.png">')
  media.received('/media/a/1.png', file)
  asked.length = 0
  media.resume()
  expect(asked).toEqual(['/media/a/2.png'])
})

it('asks again for a file that came but was not whole', () => {
  const { doc, asked, media } = claim('<img src="/media/a/1.png">')
  const image = doc.querySelector('img')!
  asked.length = 0
  media.received('/media/a/1.png', file)
  image.dispatchEvent(new Event('error'))
  expect(asked).toEqual([])
  media.retry()
  expect(asked).toEqual(['/media/a/1.png'])
  // The retry can come before the browser finds out, and counts once.
  media.received('/media/a/1.png', file)
  media.retry()
  expect(asked).toHaveLength(1)
  image.dispatchEvent(new Event('error'))
  expect(asked).toHaveLength(2)
  media.received('/media/a/1.png', file)
  image.dispatchEvent(new Event('error'))
  expect(asked).toHaveLength(2)
})
