import { useValue } from '@legendapp/state/react'
import { AlertCircle, Download, EyeOff, LoaderCircle } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import type { ChatMedia as Media } from '../../generated/protocol'
import { attachmentDragProps } from '../../lib/attachmentDrag'
import { attachmentSaveFilename } from '../../lib/attachmentFilename'
import { mediaUrl } from '../../lib/composerMedia'
import { clsx } from '../../lib/utils'
import { downloadChatFile, downloads$, fileKey } from '../../states/chatFiles'
import { downloadAttachment, openAttachment } from '../../states/mail'
import { Gallery } from '../chat/Gallery'
import { fileIconFor, formatFileSize } from '../chat/messageHelpers'
import { useSteadySource } from '../chat/useSteadySource'
import { VideoAttachment } from '../chat/VideoAttachment'
import { kindText, serviceName, useChatLabels } from './labels'
import { MovingSticker, movingKind, prefersStill } from './sticker/MovingSticker'

/** Pictures up to this size are fetched as they come into view. */
const FETCHED_UNASKED = 10 * 1024 * 1024
const BOX = 320
const STICKER_BOX = 160

function duration(ms: number) {
  const seconds = Math.round(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

/** Whether the webview can show it as a picture. */
export const isPicture = ({ kind, mime }: Media) =>
  (['photo', 'sticker', 'animation'].includes(kind) && /^image\/(jpeg|png|webp|gif)$/.test(mime)) ||
  // Signal's that move, and Matrix's that don't say what they are.
  (kind === 'sticker' && (mime === 'image/apng' || mime === ''))

/** Whether it plays here, once fetched. */
export const isPlayable = ({ mime }: Media) => /^(audio|video)\//.test(mime) && mime !== 'video/lottie+json'

/** What to call it when saved; many have no name of their own. */
const nameOf = (media: Media, messageId: number, file: string) =>
  attachmentSaveFilename(
    media.name || `${media.kind}-${messageId}${file.match(/\.[a-z0-9]+$/)?.[0] ?? ''}`,
    file,
    media.mime,
  )

export async function saveChatMedia(accountId: string, messageId: number, index: number, media: Media) {
  const key = media.file || (await downloadChatFile(accountId, messageId, index, media.id))
  if (key) await downloadAttachment({ key, filename: nameOf(media, messageId, key), mime: media.mime })
}

export function ChatMedia({
  accountId,
  service,
  /** Whether attachments can be fetched from the service at all. */
  available,
  paused = false,
  messageId,
  index,
  media,
  edited = false,
}: {
  accountId: string
  service: string
  available: boolean
  /** Whether they can't be just now. */
  paused?: boolean
  messageId: number
  index: number
  media: Media
  /** Whether its message was: only then can another file take its place. */
  edited?: boolean
}) {
  const label = useChatLabels()
  const state = useValue(downloads$[fileKey(accountId, messageId, index, media.id)])
  /** By `media.id`: what an edit replaced can still be on its way. */
  const [fetched, setFetched] = useState<Record<string, string>>({})
  const [open, setOpen] = useState(false)
  const [covered, setCovered] = useState(media.spoiler)
  // Which file a player is for. One just sent gets another id once the service
  // confirms it, and must play on; an edit brings another file.
  const [played, setPlayed] = useState({ id: media.id, player: media.id })
  if (played.id !== media.id) {
    setPlayed({ id: media.id, player: edited ? media.id : played.player })
    if (edited) {
      setCovered(media.spoiler)
      // Files that were replaced are gone, should another edit bring one back.
      setFetched({})
    }
  }
  const place = useRef<HTMLDivElement>(null)
  const file = media.file || fetched[media.id] || ''
  // By `media.id`: a sticker that can't be shown here is a file like others.
  const [unshown, setUnshown] = useState<string | null>(null)
  const [still, setStill] = useState(prefersStill)
  const showable = unshown !== media.id
  const moving = showable ? movingKind(media) : null
  const picture = showable && (isPicture(media) || !!moving)
  const fetch = async () => {
    const key = await downloadChatFile(accountId, messageId, index, media.id)
    setFetched((all) => ({ ...all, [media.id]: key }))
    return key
  }

  const unasked = !covered && picture && available && !file && !state && media.size <= FETCHED_UNASKED
  useEffect(() => {
    const element = place.current
    if (!unasked || !element) return
    if (typeof IntersectionObserver === 'undefined') return void fetch()
    const observer = new IntersectionObserver((entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return
      observer.disconnect()
      void fetch()
    })
    observer.observe(element)
    return () => observer.disconnect()
  }, [unasked, accountId, messageId, index])

  const kind = kindText(label, media.kind) || label('mediaFile')
  const name = media.name || kind
  const filename = nameOf(media, messageId, file)
  const src = mediaUrl(file)

  if (covered && (file || available))
    return (
      <button
        type="button"
        aria-label={`${name}: ${label('coveredMedia')}`}
        onClick={() => setCovered(false)}
        className="my-1 flex max-w-full cursor-pointer items-center gap-2 rounded-lg bg-black/[0.06] px-2.5 py-1.5 text-left text-xs text-secondary hover:bg-hover dark:bg-white/[0.08]"
      >
        <EyeOff size={15} aria-hidden="true" className="shrink-0" />
        <span className="min-w-0 truncate">{label('coveredMedia')}</span>
      </button>
    )

  if (picture && (file || available)) {
    const box = media.kind === 'sticker' ? STICKER_BOX : BOX
    const known = media.width > 0 && media.height > 0
    const scale = known ? Math.min(1, box / media.width, box / media.height) : 1
    // Its place is kept from the start, so that nothing moves when it comes.
    const size = known
      ? { width: Math.round(media.width * scale), aspectRatio: `${media.width} / ${media.height}` }
      : moving
        ? { width: box, aspectRatio: '1' }
        : file
          ? { maxWidth: box }
          : { width: 200, aspectRatio: '4 / 3' }
    return (
      <div ref={place} className="my-1 max-w-full overflow-hidden rounded-lg" style={size}>
        {file && moving ? (
          <button
            type="button"
            aria-label={name}
            onClick={() => setStill(!still)}
            className="block h-full w-full cursor-pointer"
            {...attachmentDragProps({ key: file, filename, mime: media.mime })}
          >
            <MovingSticker
              how={moving}
              src={src}
              width={known ? Math.round(media.width * scale) : box}
              height={known ? Math.round(media.height * scale) : box}
              still={still}
              onFail={() => setUnshown(media.id)}
            />
          </button>
        ) : file ? (
          <button
            type="button"
            aria-label={name}
            onClick={() => setOpen(true)}
            className="block h-full w-full cursor-pointer"
            {...attachmentDragProps({ key: file, filename, mime: media.mime })}
          >
            <img
              src={src}
              alt=""
              draggable={false}
              onError={media.kind === 'sticker' ? () => setUnshown(media.id) : undefined}
              className={known ? 'h-full w-full object-contain' : 'max-h-80 max-w-full object-contain'}
            />
          </button>
        ) : (
          <button
            type="button"
            aria-label={state?.error ? `${name}: ${label('downloadFailed')}` : `${label('download')} ${name}`}
            title={state?.error || undefined}
            disabled={state?.busy}
            onClick={() => void fetch()}
            className="flex h-full min-h-10 w-full cursor-pointer items-center justify-center bg-black/[0.06] text-secondary dark:bg-white/[0.08]"
          >
            <Progress busy={!!state?.busy || unasked} failed={!!state?.error} />
          </button>
        )}
        {open && (
          <Gallery
            items={[{ src, filename, mime: media.mime }]}
            index={0}
            onIndexChange={() => {}}
            onClose={() => setOpen(false)}
          />
        )}
      </div>
    )
  }

  if (file && isPlayable(media) && media.mime.startsWith('video/'))
    return (
      <div className="my-1">
        <VideoAttachment
          key={played.player}
          src={src}
          steady
          externalUrl=""
          externalLabel=""
          attachment={{ key: file, filename, mime: media.mime }}
          onSave={() => void downloadAttachment({ key: file, filename, mime: media.mime })}
          saveLabel={label('saveFile')}
          className="group relative w-80 max-w-full"
        />
      </div>
    )
  if (file && media.mime.startsWith('audio/')) return <Sound key={played.player} src={src} name={name} />

  const Icon = fileIconFor(media.name, media.mime)
  const details = [
    media.duration_ms > 0 && duration(media.duration_ms),
    media.size > 0 && formatFileSize(media.size),
  ].filter(Boolean)
  // Sound and pictures show here once fetched. The rest opens elsewhere.
  const shown = isPlayable(media)
  return (
    <button
      type="button"
      disabled={(!file && !available) || state?.busy}
      title={
        available || file
          ? state?.error || media.name || undefined
          : paused
            ? label('pausedMedia')
            : label('mediaElsewhere', { service: serviceName(service) })
      }
      onClick={async () => {
        const key = file || (await fetch())
        if (key && !shown) await openAttachment({ key, filename: nameOf(media, messageId, key) })
      }}
      className="my-1 flex max-w-full items-center gap-2 rounded-lg bg-black/[0.04] px-2.5 py-1.5 text-left text-xs enabled:cursor-pointer enabled:hover:bg-hover dark:bg-white/[0.06]"
      {...attachmentDragProps(file ? { key: file, filename, mime: media.mime } : undefined)}
    >
      <Icon size={15} aria-hidden="true" className="shrink-0 text-secondary" />
      <span className="min-w-0">
        <span className="block truncate">{name}</span>
        {state?.error ? (
          <span className="block text-rose-500">{label('downloadFailed')}</span>
        ) : (
          details.length > 0 && <span className="block text-[0.6875rem] text-secondary">{details.join(' · ')}</span>
        )}
      </span>
      {!file && available && <Progress busy={!!state?.busy} failed={!!state?.error} />}
    </button>
  )
}

/** WebKitGTK stops halfway with the metadata only: it goes on looking busy, and
 *  has the length of Ogg wrong. In the app, the whole file is on this computer. */
const soundPreload = () => (window.location.protocol === 'wails:' ? 'auto' : 'metadata')

function Sound({ src, name }: { src: string; name: string }) {
  const player = useRef<HTMLAudioElement>(null)
  const source = useSteadySource(player, src, true)
  return (
    <audio
      ref={player}
      {...source}
      controls
      preload={soundPreload()}
      aria-label={name}
      className="my-1 h-10 w-72 max-w-full"
    />
  )
}

function Progress({ busy, failed }: { busy: boolean; failed: boolean }) {
  const label = useChatLabels()
  if (busy)
    return <LoaderCircle size={16} role="status" aria-label={label('downloading')} className="shrink-0 animate-spin" />
  const Icon = failed ? AlertCircle : Download
  return <Icon size={16} aria-hidden="true" className={clsx('shrink-0', failed && 'text-rose-500')} />
}
