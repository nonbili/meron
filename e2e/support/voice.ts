import { expect, test, type Page } from '@playwright/test'
import { writeFileSync } from 'node:fs'
import type { MatrixUser } from './matrixServer'

/** Gives the page a microphone that hums, before it loads: browsers have none in
 *  a test, and Chromium's own stand-in hangs without a window on a Mac. */
export const giveMicrophone = (page: Page) =>
  page.addInitScript(() => {
    navigator.mediaDevices.getUserMedia = async () => {
      const context = new AudioContext()
      const hum = context.createOscillator()
      const microphone = context.createMediaStreamDestination()
      hum.connect(microphone)
      hum.start()
      await context.resume()
      return microphone.stream
    }
  })

/** Records a voice message in the open chat, for Bob to get. */
export async function sendVoiceMessage(page: Page, bob: MatrixUser, room: string) {
  const composer = page.getByRole('textbox', { name: 'Message', exact: true })
  const record = page.getByRole('button', { name: 'Record voice message' })
  const recording = page.getByRole('group', { name: 'Recording' })

  // One that is dropped goes nowhere.
  await record.click()
  await expect(recording).toContainText('0:01')
  await page.getByRole('button', { name: 'Discard recording' }).click()
  await expect(recording).toHaveCount(0)

  await record.click()
  await expect(recording).toContainText('0:02')
  await page.screenshot({ path: test.info().outputPath('recording.png') })
  // Text written meanwhile is another message.
  await composer.fill('Did you hear')
  await recording.getByRole('button', { name: 'Send' }).click()
  await expect(recording).toHaveCount(0)

  const voices = async () => (await bob.messages(room)).filter(({ content }) => content.msgtype === 'm.audio')
  await expect.poll(async () => (await voices()).length).toBe(1)
  const [{ content }] = await voices()
  expect(content['org.matrix.msc3245.voice']).toEqual({})
  expect(content.info.duration).toBeGreaterThan(1_900)
  expect(content.info.duration).toBeLessThan(10_000)
  expect(content.info.mimetype).toMatch(/^audio\/(mp4|ogg|webm)$/)
  const sound = await bob.download(content.url)
  expect(sound.length).toBeGreaterThan(1_000)
  writeFileSync(test.info().outputPath(content.filename), sound)

  await expect(composer).toHaveValue('Did you hear')
  // It plays where it was sent, too.
  const player = page.locator('[data-message] audio').last()
  await expect.poll(() => player.evaluate((audio: HTMLAudioElement) => audio.readyState)).toBeGreaterThan(0)
  await player.evaluate((audio: HTMLAudioElement) => audio.play())
  await expect.poll(() => player.evaluate((audio: HTMLAudioElement) => audio.currentTime)).toBeGreaterThan(0.3)
  await page.screenshot({ path: test.info().outputPath('sent.png') })
}
