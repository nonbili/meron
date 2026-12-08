// Everything a run has started or created, registered the moment it exists, so
// a failed or interrupted setup cleans up as fully as the normal teardown.

interface Task {
  /** The normal way: may wait, say for a process to quit on its own. */
  run: () => void | Promise<void>
  /** Done synchronously, for a signal: Playwright exits on Ctrl-C without
   *  waiting for anything asynchronous. */
  runNow: () => void
}

const tasks: Task[] = []

/** Registers a cleanup to run after every one registered later. `runNow` defaults to `run`. */
export function onCleanup(run: Task['run'], runNow: Task['runNow'] = run as () => void) {
  tasks.push({ run, runNow })
}

/** Runs and forgets every registered task, newest first. */
export async function cleanupAll() {
  for (const task of tasks.splice(0).reverse()) {
    try {
      await task.run()
    } catch (error) {
      console.error('e2e cleanup:', error)
    }
  }
}

/** `cleanupAll`, synchronously. */
export function cleanupAllNow() {
  for (const task of tasks.splice(0).reverse()) {
    try {
      task.runNow()
    } catch (error) {
      console.error('e2e cleanup:', error)
    }
  }
}

/** Whether to keep temporary files (profiles, logs) for debugging a run. */
export const keepFiles = !!process.env.MERON_E2E_KEEP
