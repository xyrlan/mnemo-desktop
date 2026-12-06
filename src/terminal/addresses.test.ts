import { sampleWorld } from '../world/sample'
import { addressesIn, addressOf, needsRepo, wordsOf, type Here } from './addresses'
import { openTerminalAddress } from './links'

const world = sampleWorld()
const root = world.sessions.find((s) => !s.parent)!
const child = world.sessions.find((s) => s.parent && world.sessions.some((p) => p.id === s.parent))!
const known: Here = { world, repo: 'acme/atlas' }
const unknown: Here = { world, repo: null }

test('a known session, by its short id or its whole id, is a link to it', () => {
  expect(addressOf(root.short, known)).toEqual({ kind: 'session', id: root.id, root: true })
  expect(addressOf(root.id, known)).toEqual({ kind: 'session', id: root.id, root: true })
  expect(addressOf(child.short, unknown)).toEqual({ kind: 'session', id: child.id, root: false })
  expect(addressOf(child.id, unknown)).toEqual({ kind: 'session', id: child.id, root: false })
})

test('eight hex characters that name no session are no link: they are how a commit is written', () => {
  const commit = '7207833a'
  expect(world.sessions.some((s) => s.short === commit)).toBe(false)
  expect(addressOf(commit, known)).toBeNull()
  // A longer word that starts with a session's id is not its id.
  expect(addressOf(root.short + 'ff', known)).toBeNull()
  expect(addressOf(root.short.slice(0, 7), known)).toBeNull()
})

test("a bare #N is the terminal's repo's, and no link when that repo is not known", () => {
  expect(addressOf('#583', known)).toEqual({ kind: 'github', url: 'https://github.com/acme/atlas/issues/583' })
  expect(addressOf('#583', unknown)).toBeNull()
  expect(addressOf('#0', known)).toBeNull()
  expect(addressOf('#', known)).toBeNull()
  expect(addressOf('#12a', known)).toBeNull()
})

test('owner/repo#N says its repo itself, known or not', () => {
  for (const here of [known, unknown]) expect(addressOf('octo/widgets#7', here)).toEqual({ kind: 'github', url: 'https://github.com/octo/widgets/issues/7' })
  expect(addressOf('o/r/x#7', known)).toBeNull()
  expect(addressOf('../r#7', known)).toBeNull()
  expect(addressOf('o/r?x#7', known)).toBeNull()
})

test("repo#N links when repo is the terminal's own repo's name, and only then", () => {
  expect(addressOf('atlas#583', known)).toEqual({ kind: 'github', url: 'https://github.com/acme/atlas/issues/583' })
  expect(addressOf('Atlas#583', known)).toEqual({ kind: 'github', url: 'https://github.com/acme/atlas/issues/583' })
  expect(addressOf('other#583', known)).toBeNull()
  expect(addressOf('atlas#583', unknown)).toBeNull()
  expect(addressOf('PR#583', known)).toBeNull()
})

test('only #N and repo#N wait on the repo', () => {
  expect(['#1', 'atlas#2'].map(needsRepo)).toEqual([true, true])
  expect(['o/r#3', root.short, 'word', '#x'].map(needsRepo)).toEqual([false, false, false, false])
})

test('the punctuation around a word is not part of it: parentheses, a trailing comma or period, backticks', () => {
  const line = `${root.short} finished (atlas#583). See \`${child.short}\`, PR #592, and (octo/widgets#7),`
  const found = addressesIn(line, known)
  expect(found.map((w) => [w.text, line.slice(w.start, w.end)])).toEqual([
    [root.short, root.short],
    ['atlas#583', 'atlas#583'],
    [child.short, child.short],
    ['#592', '#592'],
    ['octo/widgets#7', 'octo/widgets#7'],
  ])
  expect(found.map((w) => w.address)).toEqual([
    { kind: 'session', id: root.id, root: true },
    { kind: 'github', url: 'https://github.com/acme/atlas/issues/583' },
    { kind: 'session', id: child.id, root: false },
    { kind: 'github', url: 'https://github.com/acme/atlas/issues/592' },
    { kind: 'github', url: 'https://github.com/octo/widgets/issues/7' },
  ])
  expect(addressesIn(`#592.`, known).map((w) => w.text)).toEqual(['#592'])
  expect(addressesIn(`"${root.short}":`, known).map((w) => w.text)).toEqual([root.short])
})

test('a URL is no address: the URL links handle it whole', () => {
  expect(addressesIn('https://github.com/acme/atlas/pull/4#issuecomment-1 and https://x.dev/a#12', known)).toEqual([])
})

test('words are what stands between spaces, punctuation stripped, and nothing for punctuation alone', () => {
  expect(wordsOf('  (a)  ``  b, ')).toEqual([
    { text: 'a', start: 3, end: 4 },
    { text: 'b', start: 11, end: 12 },
  ])
})

describe('a click on an address', () => {
  const recorder = () => {
    const did: string[] = []
    return { did, open: (u: string) => void did.push(`open ${u}`), stage: (s: string) => void did.push(`stage ${s}`), peek: (s: string) => void did.push(`peek ${s}`) }
  }

  test('a root goes on stage, a child is peeked at, a page opens in the browser', () => {
    const r = recorder()
    expect(openTerminalAddress({ kind: 'session', id: 'a', root: true }, false, r)).toBe(true)
    expect(openTerminalAddress({ kind: 'session', id: 'b', root: false }, false, r)).toBe(true)
    expect(openTerminalAddress({ kind: 'github', url: 'https://github.com/o/r/issues/1' }, false, r)).toBe(true)
    expect(r.did).toEqual(['stage a', 'peek b', 'open https://github.com/o/r/issues/1'])
  })

  test('the mouseup that ends a selection opens nothing', () => {
    const r = recorder()
    expect(openTerminalAddress({ kind: 'session', id: 'a', root: true }, true, r)).toBe(false)
    expect(openTerminalAddress({ kind: 'session', id: 'b', root: false }, true, r)).toBe(false)
    expect(openTerminalAddress({ kind: 'github', url: 'https://github.com/o/r/issues/1' }, true, r)).toBe(false)
    expect(r.did).toEqual([])
  })
})
