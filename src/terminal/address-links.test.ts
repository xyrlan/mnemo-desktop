import type { IBufferCell, IBufferLine, ILink, Terminal } from '@xterm/xterm'
import { sampleWorld } from '../world/sample'
import { worldStore } from '../world/store'
import type { Session } from '../world/types'
import { addressLinks, sessionOfTerminal } from './address-links'
import type { Address } from './addresses'

const world = sampleWorld()
const root = world.sessions.find((s) => !s.parent && s.root)!
beforeEach(() => worldStore.getState().set(world))

/** A buffer line of cells: `wide` characters take two, as xterm draws them. */
function lineOf(text: string, wide = new Set<string>()): IBufferLine {
  const cells: Array<{ chars: string; width: number }> = []
  for (const ch of text) {
    if (wide.has(ch)) cells.push({ chars: ch, width: 2 }, { chars: '', width: 0 })
    else cells.push({ chars: ch, width: 1 })
  }
  return {
    length: cells.length,
    getCell(x: number, cell: IBufferCell) {
      const c = cells[x]
      Object.assign(cell, { getChars: () => c.chars, getWidth: () => c.width })
      return cell
    },
  } as unknown as IBufferLine
}

function termOf(line: IBufferLine): Pick<Terminal, 'buffer'> {
  return { buffer: { active: { getLine: (y: number) => (y === 0 ? line : undefined), getNullCell: () => ({}) } } } as unknown as Pick<Terminal, 'buffer'>
}

function provide(line: IBufferLine, session: Session | null, repoOf: (root: string) => Promise<string | null>) {
  const activated: Address[] = []
  const asked: string[] = []
  const provider = addressLinks(termOf(line), {
    session: () => session,
    repoOf: (r) => (asked.push(r), repoOf(r)),
    activate: (a) => void activated.push(a),
  })
  const links = new Promise<ILink[] | undefined>((resolve) => provider.provideLinks(1, resolve))
  return { links, activated, asked }
}

test('a link stands in the cells its word is drawn in, after a wide character too', async () => {
  const { links, activated } = provide(lineOf(`界 ${root.short} PR #592.`, new Set(['界'])), root, async () => 'acme/atlas')
  const got = (await links)!
  expect(got.map((l) => [l.text, l.range.start.x, l.range.end.x, l.range.start.y])).toEqual([
    [root.short, 4, 11, 1],
    ['#592', 16, 19, 1],
  ])
  got[1].activate(new MouseEvent('click'), got[1].text)
  expect(activated).toEqual([{ kind: 'github', url: 'https://github.com/acme/atlas/issues/592' }])
})

test("the repo is asked for only when a word needs it, of the session's root", async () => {
  const plain = provide(lineOf(`${root.short} finished`), root, async () => 'acme/atlas')
  expect((await plain.links)?.map((l) => l.text)).toEqual([root.short])
  expect(plain.asked).toEqual([])

  const numbered = provide(lineOf('see #12'), root, async () => 'acme/atlas')
  expect((await numbered.links)?.map((l) => l.text)).toEqual(['#12'])
  expect(numbered.asked).toEqual([root.root])
})

test("a terminal that is no session's, or whose repo is not on GitHub, links no bare #N", async () => {
  const none = provide(lineOf('see #12'), null, async () => 'acme/atlas')
  expect(await none.links).toBeUndefined()
  expect(none.asked).toEqual([])
  const off = provide(lineOf('see #12 and octo/widgets#3'), root, async () => null)
  expect((await off.links)?.map((l) => l.text)).toEqual(['octo/widgets#3'])
})

test('a terminal the app holds is the session it runs, when the world has it', () => {
  const hosted = [
    { id: 'shell-1', sessionId: null, pty: 3 },
    { id: 'tab-2', sessionId: root.id, pty: 7 },
  ]
  expect(sessionOfTerminal(hosted, 7)?.id).toBe(root.id)
  expect(sessionOfTerminal(hosted, 3)).toBeNull()
  expect(sessionOfTerminal(hosted, 9)).toBeNull()
})
