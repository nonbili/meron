import { expect, it } from 'bun:test'
import { Window } from 'happy-dom'

const testWindow = new Window()
const calls: { command: string; payload: any }[] = []
;(testWindow as any).go = {
  main: { App: { Invoke: async (command: string, payload: unknown) => void calls.push({ command, payload }) } },
}
Object.assign(globalThis, { window: testWindow, document: testWindow.document })

const { holdQuit } = await import('./quitHold')
const settled = () => new Promise((resolve) => setTimeout(resolve, 5))

it('says so for each new hold, as a quit that timed out forgot the others', async () => {
  const first = holdQuit(async () => {})
  await settled()
  const second = holdQuit(async () => {})
  await settled()
  expect(calls.map(({ payload }) => payload.held)).toEqual([true, true])
  first()
  await settled()
  expect(calls.length).toBe(2)
  second()
  await settled()
  expect(calls.at(-1)?.payload.held).toBe(false)
})
