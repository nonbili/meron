// Runs a command with a throwaway Matrix server, whose address is in
// MERON_MATRIX_SERVER, and stops the server afterwards:
//   bun e2e/scripts/with-matrix-server.ts cargo test …
import { spawn, type ChildProcess } from 'node:child_process'
import { cleanupAll, cleanupAllNow } from '../support/cleanup'
import { startMatrixServer } from '../support/matrixServer'

const [command, ...args] = process.argv.slice(2)
if (!command) throw new Error('usage: with-matrix-server.ts COMMAND [ARGUMENT…]')

let child: ChildProcess | undefined
for (const [signal, code] of [
  ['SIGINT', 130],
  ['SIGTERM', 143],
] as const) {
  process.on(signal, () => {
    // While the server starts there is only that to stop.
    if (!child) {
      cleanupAllNow()
      process.exit(code)
    }
    // The command's end ends this. Ctrl-C reaches it by itself.
    if (signal === 'SIGTERM') child.kill(signal)
  })
}
let status = 1
try {
  const server = await startMatrixServer(['alice', 'bob', 'carol'])
  const running = spawn(command, args, { stdio: 'inherit', env: { ...process.env, MERON_MATRIX_SERVER: server } })
  child = running
  status = await new Promise((resolve, reject) => {
    running.once('error', reject)
    running.once('exit', (code) => resolve(code ?? 1))
  })
} finally {
  await cleanupAll()
}
process.exit(status)
