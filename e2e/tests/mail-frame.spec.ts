// A mail is shown in a frame of an origin of its own. What the app does with
// the mail inside goes through messages, and nothing in the frame gets at the app.
import { expect, test, type Locator, type Page } from '@playwright/test'
import { modKey, offsetInView, openThread } from '../support/app'
import { SUBJECTS } from '../seed'

async function frameOf(message: Locator) {
  const iframe = message.locator('iframe')
  await expect(iframe).toHaveCSS('visibility', 'visible')
  const frame = await (await iframe.elementHandle())!.contentFrame()
  if (!frame) throw new Error('no frame')
  return { iframe, frame }
}

const openRichMail = async (page: Page) => {
  const { scroller, messages } = await openThread(page, SUBJECTS.richMail, { markAsReadAfter: -1, fullMessages: true })
  const message = messages.first()
  return { scroller, message, ...(await frameOf(message)) }
}

test('a script that got into a mail would reach nothing of the app', async ({ page }) => {
  const { frame } = await openRichMail(page)
  expect(await page.evaluate(() => document.cookie !== undefined && !document.querySelector('iframe')!.contentDocument)).toBe(true)

  const requested: string[] = []
  page.on('request', (request) => requested.push(new URL(request.url()).pathname + new URL(request.url()).search))

  // Run in the frame by the test, past the policy that keeps scripts out.
  const reached = await frame.evaluate(async () => {
    const tryTo = (what: () => unknown) => {
      try {
        return what() ? 'reached' : 'nothing'
      } catch {
        return 'refused'
      }
    }
    const fetched = async (path: string) =>
      fetch(path, { credentials: 'include' }).then(
        (response) => `status ${response.status}`,
        () => 'refused',
      )
    return {
      origin: window.origin,
      page: tryTo(() => window.parent.document.body),
      bridge: tryTo(() => (window.parent as any).go),
      cookies: tryTo(() => document.cookie),
      storage: tryTo(() => window.localStorage),
      files: await fetched('/media/from-frame'),
      app: await fetched('/?from-frame'),
    }
  })
  expect(reached).toEqual({
    origin: 'null',
    page: 'refused',
    bridge: 'refused',
    cookies: expect.stringMatching(/refused|nothing/),
    storage: 'refused',
    files: 'refused',
    app: 'refused',
  })

  // Not merely unreadable: none was sent. One of the page's own is seen here.
  await page.evaluate(() => fetch('/?from-page'))
  expect(requested).toContain('/?from-page')
  expect(requested.filter((url) => url.includes('from-frame'))).toEqual([])

  // The mail's own markup can't start one, whichever way it tries.
  const ran = await frame.evaluate(async () => {
    const inline = document.createElement('script')
    inline.textContent = 'window.ran = "inline"'
    const loaded = document.createElement('script')
    loaded.src = new URL('/meron-sw.js', document.baseURI).href
    let started = false
    loaded.onload = () => (started = true)
    const image = document.createElement('div')
    image.innerHTML = '<img src="data:," onerror="window.ran = 1">'
    // Ours again, which the app's policy lets in but the mail's own doesn't.
    const ours = document.createElement('script')
    ours.textContent = document.scripts[0].textContent
    const listen = window.addEventListener
    window.addEventListener = (...args: unknown[]) => {
      ;(window as any).ran = 'ours'
      return Reflect.apply(listen, window, args)
    }
    document.head.append(inline, loaded, ours)
    document.body.append(image)
    await new Promise((resolve) => setTimeout(resolve, 500))
    image.remove()
    window.addEventListener = listen
    return (window as any).ran ?? started
  })
  expect(ran).toBe(false)
  // Ours is where the standard has it: ahead of the mail, in the head.
  expect(await frame.evaluate(() => [document.scripts.length > 0, document.scripts[0].parentElement?.tagName])).toEqual([true, 'HEAD'])
})

test("shows a mail's own picture and opens it in the gallery", async ({ page }) => {
  const { frame } = await openRichMail(page)
  const drawing = frame.locator('#drawing, img[alt="Drawing"]').first()
  await expect.poll(() => drawing.evaluate((image: HTMLImageElement) => image.naturalWidth)).toBe(40)
  await drawing.click()
  await expect(page.locator('img[src^="/media/"][alt="Drawing"], img[src^="/media/"]').last()).toBeVisible()
  await page.keyboard.press('Escape')
})

test('opens links outside, and menus and shortcuts of the app from inside a mail', async ({ page, context }) => {
  const { frame, message } = await openRichMail(page)
  await context.route('https://workshop.test/**', (route) => route.fulfill({ body: 'Workshop' }))
  const [opened] = await Promise.all([
    context.waitForEvent('page'),
    frame.getByRole('link', { name: 'the workshop' }).click(),
  ])
  expect(opened.url()).toBe('https://workshop.test/notes')
  await opened.close()
  expect(await message.locator('iframe').count()).toBe(1)

  await frame.getByText('The drawing, as promised').click({ button: 'right' })
  await expect(page.getByRole('button', { name: 'Copy message text' })).toBeVisible()
  // A press in the mail is one outside the menu, here to the left of it.
  const { x, y } = (await message.locator('iframe').boundingBox())!
  await page.mouse.click(x + 3, y + 30)
  await expect(page.getByRole('button', { name: 'Copy message text' })).toHaveCount(0)

  await page.keyboard.press(`${modKey()}+f`)
  await expect(page.locator('input:focus')).toHaveCount(1)
})

test('scrolls to a search hit deep in a mail, and into its folded quote', async ({ page }) => {
  const { frame, scroller } = await openRichMail(page)
  await frame.getByText('The drawing, as promised').click()
  await page.keyboard.press(`${modKey()}+f`)
  const search = page.locator('input:focus')
  for (const text of ['walnut offcut', 'could you send']) {
    await search.fill(text)
    const hit = frame.locator('mark.meron-search-hit-active')
    await expect(hit).toHaveText(new RegExp(text, 'i'))
    await expect
      .poll(async () => {
        const { top, bottom, viewHeight } = await offsetInView(scroller, hit)
        return top >= 0 && bottom <= viewHeight
      })
      .toBe(true)
  }
  // In a table that scrolls sideways, it is scrolled to there as well.
  await search.fill('far column')
  const far = frame.locator('mark.meron-search-hit-active')
  await expect
    .poll(async () => {
      const [box, view] = await Promise.all([far.boundingBox(), scroller.boundingBox()])
      return !!box && !!view && box.x >= view.x && box.x + box.width <= view.x + view.width
    })
    .toBe(true)
  await search.fill('')
  await expect(frame.locator('mark')).toHaveCount(0)
})

test('sizes the frame to the mail, also while it is off screen', async ({ page }) => {
  const { frame, iframe, scroller, message } = await openRichMail(page)
  const fits = async () => {
    const content = await frame.evaluate(() => Math.ceil(document.body.getBoundingClientRect().height))
    return Math.abs((await iframe.boundingBox())!.height - content) <= 1 && content > 1000
  }
  await expect.poll(fits).toBe(true)
  // Out of sight above the view, but near enough to be kept: browsers don't
  // lay such a frame out by themselves.
  await scroller.evaluate((element) => {
    const spacer = document.createElement('div')
    spacer.style.cssText = 'height:3000px;flex:none'
    element.querySelector('[data-message-id]')!.parentElement!.append(spacer)
  })
  const hidden = async () => {
    const { bottom } = await offsetInView(scroller, message)
    return bottom < 0
  }
  // Again until it stays: the app may still be scrolling to where the
  // conversation opens.
  await expect
    .poll(async () => {
      await scroller.evaluate((element) => {
        const message = element.querySelector('[data-message-id]')!
        element.scrollTop += message.getBoundingClientRect().bottom - element.getBoundingClientRect().top + 100
      })
      await page.waitForTimeout(300)
      return hidden()
    })
    .toBe(true)
  const before = (await iframe.boundingBox())!.width
  await page.setViewportSize({ width: 1000, height: 800 })
  await expect.poll(async () => (await iframe.boundingBox())!.width).not.toBe(before)
  await expect.poll(fits).toBe(true)
  expect(await hidden()).toBe(true)
  // The wide table scrolls or shrinks; the mail itself never does.
  expect(await frame.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth)).toBe(true)
})
