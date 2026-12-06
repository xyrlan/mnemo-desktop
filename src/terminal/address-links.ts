// The terminal's addresses (`./addresses`) as xterm links: a provider that reads one buffer line,
// finds the words that name something, and says where they stand in cells. The repo a bare
// `#N` belongs to is asked for only when the line has such a word.

import type { IBufferCell, IBufferLine, ILink, ILinkProvider, Terminal } from '@xterm/xterm'
import { invoke } from '@tauri-apps/api/core'
import { sessionOf, worldStore } from '../world/store'
import type { Session } from '../world/types'
import { addressesIn, needsRepo, wordsOf, type Address } from './addresses'

/** A line's text, and the cell each of its characters stands in (a wide character's second cell
 *  has no text of its own). */
export function lineCells(line: IBufferLine, cell: IBufferCell): { text: string; cols: number[] } {
  let text = ''
  const cols: number[] = []
  for (let x = 0; x < line.length; x++) {
    line.getCell(x, cell)
    if (cell.getWidth() === 0) continue
    const chars = cell.getChars() || ' '
    text += chars
    for (let i = 0; i < chars.length; i++) cols.push(x)
  }
  return { text, cols }
}

const repos = new Map<string, Promise<string | null>>()

/** `owner/name` of the GitHub repo a folder's origin names, null when it has none; asked of the
 *  app once a run per folder. */
export function githubRepoOf(root: string): Promise<string | null> {
  let r = repos.get(root)
  if (!r) {
    r = invoke<string | null>('github_repo_of', { root }).then(
      (repo) => repo ?? null,
      () => null,
    )
    repos.set(root, r)
  }
  return r
}

export interface AddressDeps {
  /** The session whose terminal this is, now; null for a terminal that is no session's. */
  session(): Session | null
  repoOf(root: string): Promise<string | null>
  activate(address: Address, event: MouseEvent): void
}

/** The provider `term.registerLinkProvider` takes. */
export function addressLinks(term: Pick<Terminal, 'buffer'>, d: AddressDeps): ILinkProvider {
  return {
    provideLinks(y, callback) {
      const buffer = term.buffer.active
      const line = buffer.getLine(y - 1)
      if (!line) return callback(undefined)
      const { text, cols } = lineCells(line, buffer.getNullCell())
      const world = worldStore.getState().world
      const session = d.session()
      const root = session?.root ?? session?.cwd ?? null
      const asked = root && wordsOf(text).some((w) => needsRepo(w.text)) ? d.repoOf(root) : Promise.resolve(null)
      void asked.then(
        (repo) => {
          const found = addressesIn(text, { world, repo })
          callback(
            found.length
              ? found.map(
                  (w): ILink => ({
                    range: { start: { x: cols[w.start] + 1, y }, end: { x: cols[w.end - 1] + 1, y } },
                    text: w.text,
                    activate: (event) => d.activate(w.address, event),
                  }),
                )
              : undefined,
          )
        },
        () => callback(undefined),
      )
    },
  }
}

/** The session a terminal the app holds runs, if it is one of the world's. */
export function sessionOfTerminal(hosted: Array<{ id: string; sessionId: string | null; pty: number | null }>, pty: number): Session | null {
  const h = hosted.find((t) => t.pty === pty)
  if (!h) return null
  return sessionOf(worldStore.getState().world, h.sessionId ?? h.id) ?? null
}
