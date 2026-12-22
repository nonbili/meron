/**
 * Whether the run includes the project `name`. Playwright tells global setup of
 * every project, chosen or not, so this reads its --project options itself:
 * `--project=a`, `--project a b`, any case, `*` for any text.
 */
export function projectSelected(name: string, args = process.argv.slice(2)): boolean {
  const chosen: string[] = []
  for (let index = 0; index < args.length; index += 1) {
    if (args[index].startsWith('--project=')) chosen.push(args[index].slice('--project='.length))
    else if (args[index] === '--project') {
      while (index + 1 < args.length && !args[index + 1].startsWith('-')) chosen.push(args[(index += 1)])
    }
  }
  const matches = (pattern: string) => {
    const source = pattern.split('*').map((part) => part.replace(/[.+?^${}()|[\]\\]/g, '\\$&')).join('.*')
    return new RegExp(`^${source}$`, 'i').test(name)
  }
  return chosen.length === 0 || chosen.some(matches)
}
