import type { Folder } from '../types'
import { isChatSource } from './chatSources'

export type AccountGroup = {
  accountId: string
  label: string
  avatarUrl?: string
  isRSS: boolean
  folders: Folder[]
}

export type TreeNode = {
  /** Last path segment, shown as the label. */
  name: string
  /** Folder id (full IMAP path) when this node maps to a real folder. */
  folder?: Folder
  children: TreeNode[]
}

/** Pick the hierarchy delimiter: prefer the server-reported one, else infer. */
export function pickDelimiter(folders: Folder[]): string {
  const reported = folders.find((folder) => folder.delimiter)?.delimiter
  if (reported) return reported
  if (folders.some((folder) => folder.name.includes('/'))) return '/'
  if (folders.some((folder) => folder.name.includes('.'))) return '.'
  return '/'
}

/** A folder's own name, without the parent path it is nested under ("Now" for
 *  "[Gmail]/Now"), as the folder tree labels it. Only the folder's own
 *  server-reported delimiter splits it: without one the server exposed no
 *  hierarchy, so a "/" or "." in the name is ordinary punctuation. */
export function folderLeafName(folder: Folder): string {
  if (!folder.delimiter) return folder.name
  const segments = folder.name.split(folder.delimiter).filter(Boolean)
  return segments[segments.length - 1] ?? folder.name
}

export function buildFolderTree(folders: Folder[]): TreeNode[] {
  // Those of a feed or chat account do not nest: a "/" in one's name is just a "/".
  const flat = ({ account_id }: Folder) => !!account_id && (account_id.startsWith('rss-') || isChatSource(account_id))
  const delimiter = folders.some(flat) ? '' : pickDelimiter(folders)
  const roots: TreeNode[] = []
  const byPath = new Map<string, TreeNode>()

  for (const folder of folders) {
    const segments = delimiter ? folder.name.split(delimiter) : [folder.name]
    let parentChildren = roots
    let path = ''
    segments.forEach((segment, index) => {
      // A flat (feed) list keys each folder by its id: a folder may be named
      // like the Inbox is shown, and must not take its place.
      path = !delimiter ? `\0${folder.id}` : path ? `${path}${delimiter}${segment}` : segment
      let node = byPath.get(path)
      if (!node) {
        node = { name: segment, children: [] }
        byPath.set(path, node)
        parentChildren.push(node)
      }
      // The final segment is the real folder; intermediates may be structural.
      if (index === segments.length - 1) node.folder = folder
      parentChildren = node.children
    })
  }

  return roots
}

/** All real folder ids reachable from a node (itself + descendants). */
export function collectFolderIds(node: TreeNode): string[] {
  const ids = node.folder ? [node.folder.id] : []
  for (const child of node.children) ids.push(...collectFolderIds(child))
  return ids
}

/** Folder ids controlled by a node's checkbox. Real folders select independently;
 * synthetic path nodes group-select the real folders beneath them. */
export function selectableFolderIds(node: TreeNode): string[] {
  return node.folder ? [node.folder.id] : collectFolderIds(node)
}
