#!/usr/bin/env node
// A small client of the terminal daemon's wire (src-tauri/src/pty/wire.rs), for the update check
// in CI (scripts/upgrade-keeps-terminals.sh, #595). Windows only: the socket is a file naming a
// named pipe (src-tauri/src/ipc.rs).
//
//   node scripts/ptyd-client.mjs open  <socket> <state.json>  a shell in a new terminal, with a
//                                                            `ping` started from it; what was
//                                                            started goes to <state.json>
//   node scripts/ptyd-client.mjs check <socket> <state.json>  the same daemon answers, and holds
//                                                            the same terminal, its shell and
//                                                            its ping still running
//   node scripts/ptyd-client.mjs stop  <socket>               the daemon ends, with its terminals
//
// A frame is a big-endian u32 length of the rest, a big-endian u32 length of the header, the
// header (JSON) and a payload of raw bytes. The daemon answers `hello` with its version and pid.

import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import net from 'node:net'

const VERSION = 1
const WAIT_FOR_DAEMON_MS = 120_000
const fail = (msg) => {
  console.error(`ptyd-client: ${msg}`)
  process.exit(1)
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

/** The pipe the socket file names, on its first line. */
function pipeOf(socket) {
  const name = readFileSync(socket, 'utf8').split(/\r?\n/)[0].trim()
  if (!name.startsWith('\\\\.\\pipe\\')) fail(`${socket} names no pipe: ${JSON.stringify(name)}`)
  return name
}

function frame(header, payload = Buffer.alloc(0)) {
  const head = Buffer.from(JSON.stringify(header))
  const out = Buffer.alloc(8 + head.length + payload.length)
  out.writeUInt32BE(4 + head.length + payload.length, 0)
  out.writeUInt32BE(head.length, 4)
  head.copy(out, 8)
  payload.copy(out, 8 + head.length)
  return out
}

class Conn {
  constructor(sock) {
    this.sock = sock
    this.next = 1
    this.waiting = new Map()
    this.output = new Map()
    this.buf = Buffer.alloc(0)
    sock.on('data', (d) => this.read(d))
    sock.on('close', () => {
      for (const [, w] of this.waiting) w.reject(new Error('the daemon closed the connection'))
      this.waiting.clear()
    })
  }

  static open(pipe) {
    return new Promise((resolve, reject) => {
      const sock = net.connect(pipe)
      sock.once('connect', () => resolve(new Conn(sock)))
      sock.once('error', reject)
    })
  }

  read(data) {
    this.buf = Buffer.concat([this.buf, data])
    while (this.buf.length >= 4) {
      const rest = this.buf.readUInt32BE(0)
      if (this.buf.length < 4 + rest) return
      const head = this.buf.readUInt32BE(4)
      const msg = JSON.parse(this.buf.subarray(8, 8 + head).toString('utf8'))
      const payload = this.buf.subarray(8 + head, 4 + rest)
      this.buf = this.buf.subarray(4 + rest)
      if (msg.ev === 'reply') {
        const w = this.waiting.get(msg.req)
        this.waiting.delete(msg.req)
        if (!w) continue
        if (msg.err !== undefined) w.reject(new Error(msg.err))
        else w.resolve(msg.ok ?? null)
      } else if (msg.ev === 'output') {
        this.output.set(msg.id, Buffer.concat([this.output.get(msg.id) ?? Buffer.alloc(0), payload]))
      }
    }
  }

  call(op) {
    const req = this.next++
    return new Promise((resolve, reject) => {
      this.waiting.set(req, { resolve, reject })
      this.sock.write(frame({ req, ...op }))
    })
  }

  /** No reply comes to a write. */
  write(id, text) {
    this.sock.write(frame({ req: this.next++, op: 'write', id }, Buffer.from(text)))
  }

  printed(id) {
    return (this.output.get(id) ?? Buffer.alloc(0)).toString('utf8')
  }

  close() {
    this.sock.end()
  }
}

/** The daemon at `socket`, greeted; waits for the app to have started it. */
async function connect(socket, waitMs) {
  const deadline = Date.now() + waitMs
  let last = 'no socket file yet'
  for (;;) {
    if (existsSync(socket)) {
      try {
        const conn = await Conn.open(pipeOf(socket))
        const hello = await conn.call({ op: 'hello', version: VERSION })
        return { conn, hello }
      } catch (e) {
        last = e.message
      }
    }
    if (Date.now() > deadline) throw new Error(`no daemon answered at ${socket}: ${last}`)
    await sleep(250)
  }
}

const alive = (pid) => {
  try {
    process.kill(pid, 0)
    return true
  } catch {
    return false
  }
}

/** The pids of the processes whose parent is `pid`, by image name. */
function children(pid) {
  const ps = `Get-CimInstance Win32_Process -Filter 'ParentProcessId=${pid}' | ForEach-Object { \"$($_.Name) $($_.ProcessId)\" }`
  const out = execFileSync('powershell', ['-NoProfile', '-NonInteractive', '-Command', ps], { encoding: 'utf8' })
  return out
    .split(/\r?\n/)
    .map((l) => l.trim().split(' '))
    .filter((p) => p.length === 2)
    .map(([name, id]) => ({ name: name.toLowerCase(), pid: Number(id) }))
}

/** What a shell needs of an environment, and no more: the runner's own `PATH` is long. */
function shellEnv() {
  const root = process.env.SystemRoot ?? 'C:\\Windows'
  const keep = ['SystemRoot', 'SystemDrive', 'windir', 'ComSpec', 'PATHEXT', 'TEMP', 'TMP', 'USERPROFILE', 'USERNAME', 'LOCALAPPDATA', 'APPDATA']
  const env = keep.flatMap((k) => (process.env[k] === undefined ? [] : [[k, process.env[k]]]))
  env.push(['PATH', `${root}\\System32;${root};${root}\\System32\\WindowsPowerShell\\v1.0`])
  return env
}

async function open(socket, statePath) {
  const { conn, hello } = await connect(socket, WAIT_FOR_DAEMON_MS)
  if (hello.version !== VERSION) fail(`the daemon speaks version ${hello.version}, this client ${VERSION}`)
  const comspec = process.env.ComSpec ?? `${process.env.SystemRoot}\\System32\\cmd.exe`
  const spec = { argv: [comspec, '/d'], env: shellEnv(), cwd: null, rows: 30, cols: 120 }
  const { id } = await conn.call({ op: 'spawn', spec })
  // A pseudoconsole asks where the cursor is before the shell starts: the answer a terminal gives.
  conn.write(id, '\x1b[1;1R')
  // A program that runs on in the terminal, as a session would: in the background, so the
  // shell still reads what is typed into it after the update.
  conn.write(id, 'start /b ping -n 1800 127.0.0.1 >nul\r')
  conn.write(id, 'echo pane-ready\r')
  const list = async () => (await conn.call({ op: 'list' })).find((i) => i.id === id)
  const deadline = Date.now() + 30_000
  let ping
  while (!ping) {
    if (Date.now() > deadline) fail(`no ping under the shell of terminal ${id}; it printed ${JSON.stringify(conn.printed(id))}`)
    await sleep(250)
    const info = await list()
    if (!info?.alive) fail(`terminal ${id} ended: ${JSON.stringify(info)}; it printed ${JSON.stringify(conn.printed(id))}`)
    ping = children(info.pid).find((c) => c.name === 'ping.exe')
  }
  const info = await list()
  const state = { daemon: hello.pid, version: hello.version, pane: id, shell: info.pid, ping: ping.pid }
  writeFileSync(statePath, JSON.stringify(state, null, 2))
  console.log(`ptyd-client: terminal ${id} in daemon ${hello.pid} (version ${hello.version}): shell ${info.pid}, ping ${ping.pid}`)
  conn.close()
}

async function check(socket, statePath) {
  const was = JSON.parse(readFileSync(statePath, 'utf8'))
  const problems = []
  if (!alive(was.daemon)) problems.push(`daemon ${was.daemon} is no longer running`)
  if (!alive(was.shell)) problems.push(`shell ${was.shell} of terminal ${was.pane} is no longer running`)
  if (!alive(was.ping)) problems.push(`ping ${was.ping} in terminal ${was.pane} is no longer running`)
  try {
    const { conn, hello } = await connect(socket, 10_000)
    if (hello.pid !== was.daemon) problems.push(`another daemon answers: pid ${hello.pid}, version ${hello.version}`)
    const info = (await conn.call({ op: 'list' })).find((i) => i.id === was.pane)
    if (!info) problems.push(`the daemon holds no terminal ${was.pane}`)
    else if (!info.alive || info.pid !== was.shell) problems.push(`terminal ${was.pane} is ${JSON.stringify(info)}, not shell ${was.shell} running`)
    conn.close()
  } catch (e) {
    problems.push(e.message)
  }
  if (problems.length) fail(`after the update:\n  ${problems.join('\n  ')}`)
  console.log(`ptyd-client: after the update, daemon ${was.daemon} still holds terminal ${was.pane}: shell ${was.shell} and ping ${was.ping} running`)
}

async function stop(socket) {
  if (!existsSync(socket)) return
  const { conn } = await connect(socket, 5_000)
  await conn.call({ op: 'shutdown' }).catch(() => {})
  conn.close()
}

const [cmd, socket, statePath] = process.argv.slice(2)
if (process.platform !== 'win32') fail('Windows only')
const run = (f) => f().catch((e) => fail(e.message))
if (cmd === 'open' && socket && statePath) await run(() => open(socket, statePath))
else if (cmd === 'check' && socket && statePath) await run(() => check(socket, statePath))
else if (cmd === 'stop' && socket) await run(() => stop(socket))
else fail('usage: ptyd-client.mjs open|check <socket> <state.json> | stop <socket>')
