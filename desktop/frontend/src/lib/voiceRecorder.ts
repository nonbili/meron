import { isLinuxPlatform } from './platform'
import { webmToOgg } from './webmToOgg'

const AAC = 'audio/mp4;codecs=mp4a.40.2'

/** What to record as, best first. Every service's apps play AAC. */
const TYPES = [AAC, 'audio/ogg;codecs=opus', 'audio/mp4;codecs=opus', 'audio/mp4', 'audio/webm;codecs=opus']

/** WebKitGTK says it records AAC, which MP4 alone means too, and then the
 *  recording is empty. */
const recordsNoAac = () => isLinuxPlatform(navigator.userAgent) && !/chrom|firefox/i.test(navigator.userAgent)

const voiceTypes = () =>
  TYPES.filter((type) => MediaRecorder.isTypeSupported(type) && !(AAC.includes(type) && recordsNoAac()))

const EXTENSIONS: Record<string, string> = { 'audio/mp4': 'm4a', 'audio/ogg': 'ogg', 'audio/webm': 'webm' }

const extensionOf = (mime: string) => EXTENSIONS[mime] ?? 'bin'

/** Kept in step with VOICE_NOTE_MAX_MS on phones. */
export const LONGEST_MS = 30 * 60 * 1000

export type VoiceMessage = { file: File; durationMs: number }

/** Whether there is a way to record: a page served over plain HTTP has none,
 *  nor has a build that doesn't declare its use of the microphone. */
export const canRecordVoice = () =>
  typeof MediaRecorder !== 'undefined' && !!navigator.mediaDevices?.getUserMedia && voiceTypes().length > 0

/** A recording under way. */
export type VoiceRecording = {
  startedAt: number
  /** Ends it, if it goes on, and resolves to what was said. */
  stop: () => Promise<VoiceMessage>
  /** Ends it and drops it. */
  cancel: () => void
}

/** Starts one. What it says it supports isn't always so: the WebKitGTK of
 *  Flatpak's GNOME runtime claims Ogg, and refuses it only on starting. */
function startRecorder(stream: MediaStream) {
  let refusal: unknown
  for (const mimeType of voiceTypes()) {
    try {
      const recorder = new MediaRecorder(stream, { mimeType, audioBitsPerSecond: 64_000 })
      recorder.start()
      return { type: mimeType, recorder }
    } catch (error) {
      refusal = error
    }
  }
  throw refusal
}

/** Records from the microphone, once the user lets it. `onEnded` is told when it
 *  ends by itself: the microphone is gone, or it is as long as it may be. */
export async function recordVoice(onEnded: () => void): Promise<VoiceRecording> {
  const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1 } })
  const release = () => stream.getTracks().forEach((track) => track.stop())
  let started: ReturnType<typeof startRecorder>
  try {
    started = startRecorder(stream)
  } catch (error) {
    release()
    throw error
  }
  const { recorder, type } = started
  const parts: Blob[] = []
  const startedAt = Date.now()
  let durationMs = 0
  let ended = false
  let asked = false
  const over = new Promise<void>((resolve) => {
    recorder.ondataavailable = ({ data }) => parts.push(data)
    recorder.onstop = () => {
      ended = true
      clearTimeout(limit)
      durationMs = Date.now() - startedAt
      release()
      resolve()
      if (!asked) onEnded()
    }
  })
  const limit = setTimeout(() => recorder.stop(), LONGEST_MS)
  const end = () => {
    asked = true
    if (!ended && recorder.state !== 'inactive') recorder.stop()
  }
  return {
    startedAt,
    stop: async () => {
      end()
      await over
      // Without what the sound is encoded with, which services don't expect.
      const recorded = (recorder.mimeType || type).split(';')[0]
      let sound = new Blob(parts, { type: recorded })
      if (!sound.size) throw new Error('the recording is empty')
      if (recorded === 'audio/webm') sound = webmToOgg(new Uint8Array(await sound.arrayBuffer())) ?? sound
      const mime = sound.type
      const at = new Date(startedAt - new Date(startedAt).getTimezoneOffset() * 60_000)
      const stamp = at.toISOString().slice(0, 19).replace('T', '-').replaceAll(':', '')
      return { file: new File([sound], `voice-note-${stamp}.${extensionOf(mime)}`, { type: mime }), durationMs }
    },
    cancel: end,
  }
}
