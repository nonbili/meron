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
// its own. The frame's origin isn't the app's, so it can't take part in the
// app's modules, and the web servers hand this file, and no other of the app's,
// to requests without a session: they know it by its name (desktop/web_sign_in.go,
// server/http.go).
function mailFrame() {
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
    return [result].flat()[0].output[0].code
  }
  let fileName
  let code
  return {
    name: 'meron-mail-frame',
    async config(_config, { command }) {
      if (command !== 'build') return { define: { __MAIL_FRAME_SCRIPT__: JSON.stringify('/mail-frame.js') } }
      code = await bundle()
      fileName = `assets/mail-frame-${createHash('sha256').update(code).digest('hex').slice(0, 12)}.js`
      return { define: { __MAIL_FRAME_SCRIPT__: JSON.stringify(`/${fileName}`) } }
    },
    generateBundle() {
      this.emitFile({ type: 'asset', fileName, source: code })
    },
    configureServer(server) {
      server.middlewares.use('/mail-frame.js', (_req, res, next) => {
        bundle().then((script) => {
          res.setHeader('Content-Type', 'text/javascript')
          res.setHeader('Cache-Control', 'no-store')
          res.end(script)
        }, next)
      })
    },
  }
}

export default defineConfig({
  plugins: [react(), tailwindcss(), meronMedia(), mailFrame()],
})
