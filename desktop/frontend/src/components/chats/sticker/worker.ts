// Draws one Lottie sticker, over and over. In a worker, as what strangers send
// could take forever to draw, and would stop the app's page with it.
import './workerPage'
import lottie from 'lottie-web/build/player/lottie_light_canvas'
import { readDrawing } from './drawing'

/** The first starts it; the rest say whether it moves. */
export type ToSticker = { canvas: OffscreenCanvas; file: Blob; moves: boolean } | { moves: boolean }
/** Sent for every picture drawn: no news is bad news. */
export type FromSticker = 'drawn' | 'failed'

const MOST_PER_SECOND = 30

const worker = globalThis as unknown as {
  onmessage: (event: MessageEvent<ToSticker>) => void
  postMessage: (message: FromSticker) => void
}

let moves = false
let next: (() => void) | undefined
let timer: ReturnType<typeof setTimeout> | undefined

async function start(canvas: OffscreenCanvas, file: Blob) {
  const animationData = await readDrawing(file)
  const animation = lottie.loadAnimation({
    renderer: 'canvas',
    loop: false,
    autoplay: false,
    animationData,
    rendererSettings: {
      context: canvas.getContext('2d') as unknown as CanvasRenderingContext2D,
      clearCanvas: true,
      preserveAspectRatio: 'xMidYMid meet',
    },
  } as Parameters<typeof lottie.loadAnimation>[0])
  const { frameRate, totalFrames } = animation
  if (!(frameRate > 0 && totalFrames > 0)) throw new Error('The sticker has no pictures')
  const step = Math.max(1, frameRate / MOST_PER_SECOND)
  let frame = 0
  const draw = () => {
    animation.goToAndStop(frame, true)
    worker.postMessage('drawn')
  }
  next = () => {
    timer = undefined
    if (!moves) return
    timer = setTimeout(
      () => {
        try {
          frame = frame + step < totalFrames ? frame + step : 0
          draw()
          next?.()
        } catch {
          worker.postMessage('failed')
        }
      },
      (1000 * step) / frameRate,
    )
  }
  draw()
  next()
}

worker.onmessage = ({ data }) => {
  moves = data.moves
  if ('canvas' in data) start(data.canvas, data.file).catch(() => worker.postMessage('failed'))
  else if (moves && timer === undefined) next?.()
}
