import { build, defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import path from 'node:path'
import os from 'node:os'
import fs from 'node:fs'
import { createHash } from 'node:crypto'

// Where the Go bridge / Rust sidecar write cached attachment + feed images in
// Wails dev. Must match app.go's mediaDir(): MERON_MEDIA_DIR, else
// $XDG_CACHE_HOME (or ~/.cache) + meron-dev/attachments.
function mediaRoot() {
  if (process.env.MERON_MEDIA_DIR) return process.env.MERON_MEDIA_DIR
  const base = process.env.XDG_CACHE_HOME || path.join(os.homedir(), '.cache')
  return path.join(base, 'meron-dev', 'attachments')
}

// Files of chats are in the profile instead, as chatFile in paths.go has them.
function chatFile(key) {
  const match = /^chats\/([0-9a-f-]{32,36})\/([0-9a-z][0-9a-z.]*)$/.exec(key)
  const config = process.env.XDG_CONFIG_HOME || path.join(os.homedir(), '.config')
  return match && path.join(config, 'meron-dev', 'chat', match[1], 'files', match[2])
}

const MEDIA_MIME = {
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.png': 'image/png',
  '.gif': 'image/gif',
  '.webp': 'image/webp',
  '.svg': 'image/svg+xml',
}

// In `wails dev` Wails serves the page from wails.localhost but proxies every
// request to this Vite server (see frontend:dev:serverUrl), bypassing the Go
// AssetServer's mediaHandler — so `/media/<key>` reaches Vite, not Go, and Vite's
// SPA fallback would answer with index.html and the image renders broken. Serve
// those files here from the same on-disk root instead.
// Production builds embed the frontend and fall through to the Go handler, so
// this plugin only hooks the dev server (configureServer).
function meronMedia() {
  const root = path.resolve(mediaRoot())
  return {
    name: 'meron-media',
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        if (!req.url || !req.url.startsWith('/media/')) return next()
        const rel = decodeURIComponent(req.url.slice('/media/'.length).split('?')[0])
        const inChat = chatFile(rel)
        const filePath = inChat || path.resolve(root, rel)
        if (!inChat && filePath !== root && !filePath.startsWith(root + path.sep)) {
          res.statusCode = 403
          return res.end('forbidden')
        }
        fs.readFile(filePath, (err, data) => {
          if (err) {
            res.statusCode = 404
            return res.end('not found')
          }
          res.setHeader('Content-Type', MEDIA_MIME[path.extname(filePath).toLowerCase()] || 'application/octet-stream')
          res.end(data)
        })
      })
    },
  }
}

// The script inside each mail's frame (src/mailFrame), as one classic script of
// its own, written into the frame's document: WebView2 may run the frame in a
// process Wails can't answer requests from, so it can't be loaded from there.
// The app's policy lets it in by its hash, which the Go servers read from
// dist/mail-frame.sha256 (desktop/run.go, server/http.go).
function mailFrame() {
  let files = new Set()
  const bundle = async () => {
    const result = await build({
      configFile: false,
      logLevel: 'error',
      publicDir: false,
      build: {
        write: false,
        lib: {
          entry: path.resolve(import.meta.dirname, 'src/mailFrame/main.ts'),
          formats: ['iife'],
          name: 'MeronMailFrame',
        },
      },
    })
    const chunk = [result].flat()[0].output[0]
    files = new Set(chunk.moduleIds.map((file) => path.resolve(file)))
    // HTML would end the script early, or read it as other than what was hashed.
    if (/<\/script|<!--|\r|\0/i.test(chunk.code)) throw new Error("the mail frames' script can't be written into HTML")
    return chunk.code
  }
  let code
  return {
    name: 'meron-mail-frame',
    async config() {
      code = await bundle()
      return { define: { __MAIL_FRAME_SCRIPT__: JSON.stringify(code) } }
    },
    generateBundle() {
      const hash = createHash('sha256').update(code).digest('base64')
      this.emitFile({ type: 'asset', fileName: 'mail-frame.sha256', source: `sha256-${hash}` })
    },
    configureServer(server) {
      server.watcher.on('change', (file) => {
        if (files.has(path.resolve(file))) void server.restart()
      })
    },
  }
}

export default defineConfig({
  plugins: [react(), tailwindcss(), meronMedia(), mailFrame()],
})
