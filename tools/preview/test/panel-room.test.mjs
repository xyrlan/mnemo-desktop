// An open panel in Console is a column of the layout (src/frame/frame.css, "an open panel"): it
// never lies over the stage's terminal, and the terminal is sized again once when it opens and
// once when it closes. jsdom lays nothing out, so this is read in Chromium, through the real vite
// and `src/`, on the scenario whose stage holds a live terminal.
import assert from 'node:assert/strict'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { after, before, test } from 'node:test'
import { getScenario, loadScenarios, scenario } from '../scenario.mjs'
import { shoot } from '../shot.mjs'

let dir
before(async () => {
  await loadScenarios()
  dir = await mkdtemp(path.join(tmpdir(), 'preview-panel-room-'))
})
after(async () => {
  await rm(dir, { recursive: true, force: true })
})

/** Long enough for a PTY resize to have come back to the harness, and for the panel's own
 *  entrance (transform and opacity only) to be over. */
const SETTLE_MS = 700

/** The boxes that matter, left and right edges in CSS pixels. */
const boxes = (page) =>
  page.evaluate(() => {
    const box = (sel) => {
      const el = document.querySelector(sel)
      if (!el) return null
      const b = el.getBoundingClientRect()
      return { left: b.left, right: b.right, width: b.width }
    }
    return { stage: box('[data-col="stage"]'), term: box('.stage-term'), xterm: box('[data-live-terminal] .xterm'), panel: box('.mn-panel'), instruments: box('[data-col="instruments"]'), window: innerWidth }
  })

/** Opens `panel` from the top bar over a live terminal on stage, reads the layout, and closes it
 *  again: what the terminal was sized to at each step. */
async function openAndClose(panel, width) {
  const live = getScenario('next-runtime-terminal')
  const resizes = []
  const marks = {}
  const name = `panel-room-${panel}-${width}`
  let open
  scenario(name, {
    ...live,
    ipc: (cmd, args) => {
      if (cmd === 'pty_resize') {
        resizes.push({ cols: args.cols, rows: args.rows })
        return null
      }
      return live.ipc(cmd, args)
    },
    drive: async (page) => {
      await live.drive(page)
      await page.waitForTimeout(SETTLE_MS)
      marks.open = resizes.length
      await page.click(`[data-panel-tab="${panel}"]`)
      await page.waitForSelector(`.mn-panel[data-panel="${panel}"]`)
      await page.waitForTimeout(SETTLE_MS)
      open = await boxes(page)
      marks.close = resizes.length
      await page.click(`[data-panel-tab="${panel}"]`)
      await page.waitForSelector('.mn-panel', { state: 'detached' })
      await page.waitForTimeout(SETTLE_MS)
    },
  })
  const { pageErrors, inspected: closed } = await shoot({ scenario: name, out: path.join(dir, `${name}.png`), size: { width, height: 900 }, log: () => {}, inspect: boxes })
  assert.deepEqual(pageErrors, [])
  return { open, closed, before: resizes.slice(0, marks.open), opening: resizes.slice(marks.open, marks.close), closing: resizes.slice(marks.close) }
}

/** The least terminal the stage keeps beside a panel: 64 columns of JetBrains Mono at 13 px
 *  (`--frame-stage-cols`; its cells are 0.6 of its size). */
const LEAST_TERMINAL = 64 * 0.6 * 13

for (const [panel, size] of [['settings', 'side'], ['changes', 'wide']]) {
  for (const width of [1280, 1600, 2300]) {
    test(`Console at ${width} px: the ${size} panel (${panel}) stands beside the stage's terminal, which is sized once to open it and once to close it`, async () => {
      const { open, closed, before, opening, closing } = await openAndClose(panel, width)
      assert.ok(before.length > 0, 'the terminal on stage was sized before the panel opened')

      // A column of its own, at the right edge, the instruments' room taken.
      assert.ok(open.panel, 'the panel is drawn')
      assert.equal(Math.round(open.panel.right), width)
      assert.equal(open.instruments, null, 'the instruments give their room to the panel')
      for (const col of ['stage', 'term', 'xterm']) {
        assert.ok(open[col].right <= open.panel.left + 0.5, `the stage's ${col} (right edge ${open[col].right}) ends where the panel (left edge ${open.panel.left}) begins`)
      }
      // The least the terminal keeps, whatever the panel asked for.
      assert.ok(open.xterm.width >= LEAST_TERMINAL, `the terminal is ${open.xterm.width} px wide, at least ${LEAST_TERMINAL}`)

      // One resize each way, never one per frame of a motion.
      assert.equal(opening.length, 1, `opening resized the terminal ${opening.length} times: ${JSON.stringify(opening)}`)
      assert.equal(closing.length, 1, `closing resized the terminal ${closing.length} times: ${JSON.stringify(closing)}`)
      assert.notDeepEqual(opening[0], before.at(-1), 'the terminal was sized to the room the panel left it')
      assert.deepEqual(closing[0], before.at(-1), 'closing gives the terminal back the size it had')
      assert.ok(closed.instruments, 'the instruments come back')
    })
  }
}

/** What reaches past the open panel's right edge and is cut off there. What scrolls sideways in
 *  a box of its own that the panel holds whole (a diff's lines, a block of code) is not: that is
 *  how it gives way. The panel's body scrolling sideways would be: half the panel out of sight. */
const pastThePanel = (page) =>
  page.evaluate(() => {
    const panel = document.querySelector('.mn-panel')
    const edge = panel.getBoundingClientRect().right
    const body = panel.querySelector('.mn-panel-body')
    const scrolls = (el) => {
      for (let up = el.parentElement; up && up !== body && up !== panel; up = up.parentElement) {
        if (/auto|scroll/.test(getComputedStyle(up).overflowX)) return up.getBoundingClientRect().right <= edge + 0.5
      }
      return false
    }
    return [...panel.querySelectorAll('*')]
      .filter((el) => el.getBoundingClientRect().right > edge + 0.5 && !scrolls(el))
      .map((el) => `${el.tagName.toLowerCase()}.${[...el.classList].join('.')}`)
  })

// A panel in Console can be narrower than it asks: at 1280 px a wide one has 32em. What it holds
// gives way inside it (wraps, stacks, scrolls) and is never cut off at its edge.
for (const name of ['next-changes', 'next-panel-memory-rules', 'next-panel-memory-rule', 'next-panel-settings', 'next-missions-picked', 'next-projects']) {
  test(`${name}, at 1280 px: nothing in the panel is cut off at its edge`, async () => {
    const { pageErrors, inspected } = await shoot({ scenario: name, out: path.join(dir, `${name}-1280.png`), size: { width: 1280, height: 900 }, log: () => {}, inspect: pastThePanel })
    assert.deepEqual(pageErrors, [])
    assert.deepEqual(inspected, [])
  })
}

test('in Orbit, which holds no terminal, the panel lies over the view at the width it has always had', async () => {
  const live = getScenario('next-runtime-terminal')
  scenario('panel-room-orbit', {
    ...live,
    drive: async (page) => {
      await live.drive(page)
      await page.click('[data-panel-tab="settings"]')
      await page.keyboard.press('Escape')
      await page.click('.frame-view-tab:has-text("Orbit")')
      await page.click('[data-panel-tab="settings"]')
      await page.waitForTimeout(SETTLE_MS)
    },
  })
  const { pageErrors, inspected } = await shoot({
    scenario: 'panel-room-orbit',
    out: path.join(dir, 'orbit.png'),
    size: { width: 1280, height: 900 },
    log: () => {},
    inspect: (page) => page.evaluate(() => ({ view: document.querySelector('.mn')?.dataset.view, panel: document.querySelector('.mn-panel')?.getBoundingClientRect().width })),
  })
  assert.deepEqual(pageErrors, [])
  assert.equal(inspected.view, 'orbit')
  // min(44em, 92vw) at 1280 px, where an em is 12.5 px.
  assert.equal(Math.round(inspected.panel), 550)
})
