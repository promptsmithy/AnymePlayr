// Drives a debug build of AnymePlayr on Windows like a person would, through
// WebView2's debugging port, on pages it serves itself. For CI
// (.github/workflows/windows.yml); needs Node 22 and the internet for the video.
//   node scripts/windows-test.mjs target/debug/anymeplayr.exe out
import { spawn, execFileSync } from 'node:child_process'
import { createServer } from 'node:http'
import { createCipheriv, createDecipheriv, pbkdf2Sync, randomBytes } from 'node:crypto'
import { appendFileSync, mkdirSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'

const [exe, out] = [resolve(process.argv[2]), resolve(process.argv[3] ?? 'out')]
mkdirSync(out, { recursive: true })
const VIDEO = 'https://test-streams.mux.dev/x36xhzz/x36xhzz.m3u8'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

// ── Pages ───────────────────────────────────────────────────────────────────
const asked = []
const pages = {
  '/show/episode-1': `<!doctype html><title>Test Show Episode 1</title><h1>Test page</h1>
    <div class="test-ad-box" style="height:60px;background:#f66">An ad box</div>
    <script src="/test-ad.js"></script>
    <iframe src="http://player.example:8898/player" width="800" height="400"></iframe>
    <iframe src="http://player.example:8898/test-ad-frame"></iframe>
    <a href="/show/episode-2">Episode 2</a><script>document.cookie = 'anymeplayr=1; path=/'</script>`,
  // The video is asked for in a worker, where AnymePlayr's page script can't see it.
  '/player': `<!doctype html><title>Player</title><body style="background:#246">
    <div class="test-ad-box" style="height:40px;background:#f66">An ad box in a frame</div>
    <video width="600" height="300" controls></video><button class="next">Next Episode</button>
    <script>const code = "fetch('${VIDEO}').then(r => r.text())"
    new Worker(URL.createObjectURL(new Blob([code])))</script>`,
}
// Releases, newest first: one without a Windows app, then one with it.
pages['/releases'] = JSON.stringify([
  { tag_name: 'v99.2.0-beta.1', prerelease: true, assets: [{ name: 'AnymePlayr_99.2.0-beta.1_x64.exe' }] },
  { tag_name: 'v99.1.0', assets: [{ name: 'AnymePlayr.ipa' }] },
  { tag_name: 'v99.0.0', assets: [{ name: 'AnymePlayr_99.0.0_x64.exe' }] },
])
// A pretend GitHub with one private repo, for sync.
const repo = { content: null, sha: 0 }
function github(req, res, body) {
  const answer = (status, json) => res.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(json))
  if (req.headers.authorization !== 'Bearer test-key') return answer(401, {})
  if (req.url === '/api/repos/me/lists') return answer(200, { private: true })
  if (req.url !== '/api/repos/me/lists/contents/anymeplayr-sync.json') return answer(404, {})
  if (req.method === 'GET') return repo.content ? answer(200, { content: repo.content, sha: `${repo.sha}` }) : answer(404, {})
  const put = JSON.parse(body)
  if ((put.sha ?? null) !== (repo.content ? `${repo.sha}` : null)) return answer(409, {})
  repo.content = put.content
  repo.sha++
  answer(200, {})
}
// The other device: its own code for the same file.
const PASSWORD = 'a long test password'
function openLists() {
  const f = JSON.parse(Buffer.from(repo.content, 'base64'))
  const [salt, nonce, data] = [f.salt, f.nonce, f.data].map((s) => Buffer.from(s, 'base64'))
  const key = pbkdf2Sync(PASSWORD, salt, 600_000, 32, 'sha256')
  const d = createDecipheriv('aes-256-gcm', key, nonce).setAAD(Buffer.from('anymeplayr-sync.json')).setAuthTag(data.subarray(-16))
  return { f, key, lists: JSON.parse(Buffer.concat([d.update(data.subarray(0, -16)), d.final()])) }
}
function saveLists({ f, key, lists }) {
  const nonce = randomBytes(12)
  const c = createCipheriv('aes-256-gcm', key, nonce).setAAD(Buffer.from('anymeplayr-sync.json'))
  const data = Buffer.concat([c.update(JSON.stringify(lists)), c.final(), c.getAuthTag()])
  repo.content = Buffer.from(JSON.stringify({ ...f, nonce: nonce.toString('base64'), data: data.toString('base64') })).toString('base64')
  repo.sha++
}
for (const port of [8898, 8899])
  createServer((req, res) => {
    if (req.url.startsWith('/api/')) {
      let body = ''
      req.on('data', (d) => (body += d)).on('end', () => github(req, res, body))
      return
    }
    asked.push(`${port}${req.url}`)
    const page = pages[req.url]
    res.writeHead(page || req.url.startsWith('/test-ad') ? 200 : 404, { 'content-type': page ? 'text/html' : 'text/javascript' })
    res.end(page ?? 'window.adRan = true')
  }).listen(port, '127.0.0.1')

// ── The app ─────────────────────────────────────────────────────────────────
let log = ''
// Names of their own: the filter lists make exceptions for localhost.
const args = '--remote-debugging-port=9222 --mute-audio --host-resolver-rules="MAP *.example 127.0.0.1"'
const app = spawn(exe, [], {
  env: { ...process.env, ANYMEPLAYR_BROWSER_ARGS: args, ANYMEPLAYR_UPDATE_URL: 'http://127.0.0.1:8899/releases', ANYMEPLAYR_SYNC_API: 'http://127.0.0.1:8899/api' },
})
for (const s of [app.stdout, app.stderr])
  s.on('data', (d) => {
    log += d
    appendFileSync(join(out, 'app.log'), d)
  })
let exited = null
app.on('exit', (code) => (exited = code))

async function until(what, f, seconds = 30) {
  const end = Date.now() + seconds * 1000
  while (Date.now() < end) {
    if (exited !== null) throw new Error(`the app ended (${exited}) while waiting for: ${what}`)
    const v = await Promise.resolve().then(f).catch(() => null)
    if (v) return v
    await sleep(300)
  }
  throw new Error(`waited ${seconds}s for: ${what}`)
}
const targets = () => fetch('http://127.0.0.1:9222/json').then((r) => r.json())

/** Run `js` in the webview or frame whose address matches. */
async function run(match, js) {
  const t = (await targets()).find((t) => match.test(t.url))
  if (!t) throw new Error(`no view ${match}`)
  const ws = new WebSocket(t.webSocketDebuggerUrl)
  await new Promise((ok, no) => ((ws.onopen = ok), (ws.onerror = no)))
  try {
    const answer = new Promise((ok) => (ws.onmessage = (m) => ok(JSON.parse(m.data))))
    const params = { expression: js, awaitPromise: true, returnByValue: true, userGesture: true }
    ws.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate', params }))
    const { result } = await answer
    if (result.exceptionDetails) throw new Error(JSON.stringify(result.exceptionDetails.exception ?? result))
    return result.result.value
  } finally {
    ws.close()
  }
}
const SHELL = /^https?:\/\/tauri\.localhost/
const PAGE = /episode-1/
const FRAME = /8898\/player/
const invoke = (cmd, args = {}) => run(SHELL, `window.__TAURI_INTERNALS__.invoke('${cmd}', ${JSON.stringify(args)})`)
const click = (label) => run(SHELL, `(() => { const b = document.querySelector('[aria-label="${label}"]') ?? [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === '${label}'); b?.click(); return !!b })()`)

/** What is really on the screen, not what one webview thinks it shows. */
function picture(name) {
  const file = join(out, `${name}.png`)
  const ps = `Add-Type -AssemblyName System.Windows.Forms,System.Drawing
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $i = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    [System.Drawing.Graphics]::FromImage($i).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $i.Save('${file}')`
  try {
    execFileSync('powershell', ['-NoProfile', '-Command', ps])
  } catch (e) {
    console.log(`no picture ${name}: ${e.message}`)
  }
}

const results = []
async function check(name, f) {
  try {
    const note = await f()
    results.push([true, name, typeof note === 'string' ? note : ''])
  } catch (e) {
    results.push([false, name, e.message])
  }
  const [ok, , note] = results.at(-1)
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${note ? ` (${note})` : ''}`)
}
const stopIfDead = () => {
  if (results.at(-1)[0]) return
  picture('0-start')
  app.kill()
  process.exit(1)
}
const must = (v, why) => {
  if (!v) throw new Error(why)
}

/** AnymePlayr's own page is as large as the window's inside. */
async function fits() {
  const [w, h] = await run(SHELL, '[innerWidth, innerHeight]')
  const size = await invoke('plugin:window|inner_size', { label: 'main' })
  const scale = await run(SHELL, 'devicePixelRatio')
  const near = (a, b) => Math.abs(a * scale - b) <= 2
  must(near(w, size.width) && near(h, size.height), `page ${w}x${h}, window ${size.width}x${size.height}, scale ${scale}`)
}

/** Memory of AnymePlayr's own process, without WebView2's. */
const memory = () =>
  Math.round(Number(execFileSync('powershell', ['-NoProfile', '-Command', `(Get-Process -Id ${app.pid}).PrivateMemorySize64`])) / 1048576)

// ── The test ────────────────────────────────────────────────────────────────
await check('the app starts', async () => {
  await until('the address bar', () => run(SHELL, `!!document.querySelector('header input')`), 60)
  await sleep(1500)
  await fits()
  picture('1-home')
})
stopIfDead()
await check('filter lists are ready', async () => {
  const s = await until('rules', async () => {
    const s = await invoke('adblock_status')
    return s.supported && s.rules > 1000 && s
  }, 60)
  return `${s.rules} rules, AnymePlayr ${memory()} MB`
})
await check('own filters are used', async () => {
  const rules = '/test-ad.js\n/test-ad-frame$subdocument\n##.test-ad-box\nexample.com##+js(x)'
  await invoke('set_adblock', { settings: { enabled: true, allowed: [], off: [], lists: [], rules } })
  const s = await until('the bad line', async () => {
    const s = await invoke('adblock_status')
    return s.ignored.length === 1 && s
  }, 60)
  return s.ignored[0]
})
await check('a site opens from the address bar', async () => {
  await run(SHELL, `(() => { const i = document.querySelector('header input'); i.focus()
    i.value = 'http://show.example:8899/show/episode-1'; i.dispatchEvent(new Event('input', { bubbles: true }))
    i.form.requestSubmit() })()`)
  await until('the page', () => run(PAGE, `document.readyState === 'complete'`))
  await sleep(1500)
  picture('2-site')
})
await check('ads are not loaded', async () => {
  must(asked.includes('8898/player'), 'the good frame was not loaded')
  must(!asked.some((a) => a.includes('test-ad')), `loaded: ${asked}`)
  must(!(await run(PAGE, 'window.adRan')), 'the ad script ran')
})
await check('ad boxes are hidden', () =>
  until('hidden boxes', async () => {
    const js = `getComputedStyle(document.querySelector('.test-ad-box')).display === 'none'`
    return (await run(PAGE, js)) && (await run(FRAME, js))
  }, 10).then(() => 'page and frame'))
await check('a stream is found on the network', async () => {
  const list = await until('the stream', async () => {
    const l = await invoke('list_streams')
    return l.length && l
  })
  must(list.some((s) => s.url === VIDEO), JSON.stringify(list))
  return `from ${list[0].frameUrl}`
})
await check('buttons in the player frame are found', async () => {
  const info = await invoke('page_info')
  const line = log.split('\n').findLast((l) => /page: /.test(l)) ?? ''
  must(/ [1-9]\d* frames/.test(line), line)
  return `next: ${JSON.stringify(info.episode.next)}`
})
await check('the video plays in AnymePlayr', async () => {
  must(await click('Play in AnymePlayr'), 'no Watch button')
  const time = () => run(SHELL, `document.querySelector('video')?.currentTime ?? 0`)
  const first = await until('the video to run', async () => (await time()) > 1 && time(), 45)
  await sleep(2000)
  must((await time()) > first + 0.5, 'the video stands still')
  await fits()
  picture('3-player')
})
/** Memory of WebView2's processes for AnymePlayr, in MB. */
const webviews = () => {
  const ps = `$s = 0; Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" |
    Where-Object { $_.CommandLine -match '\\.anymeplayr' } |
    ForEach-Object { $s += (Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue).PrivateMemorySize64 }; $s`
  return Math.round(Number(execFileSync('powershell', ['-NoProfile', '-Command', ps])) / 1048576)
}
await check('memory while a video plays', async () => {
  await sleep(25_000)
  return `AnymePlayr ${memory()} MB, WebView2 ${webviews()} MB`
})
await check('the website sleeps while a video plays', async () => {
  await until('sleep', () => /site sleep: true/.test(log), 60)
  return `AnymePlayr ${memory()} MB, WebView2 ${webviews()} MB`
})
await check('going back is instant', async () => {
  const js = (to) => `(async () => { const v = document.querySelector('video'); const t = performance.now()
    v.currentTime = ${to}; while (v.seeking || v.readyState < 3) await new Promise((r) => setTimeout(r, 10))
    return Math.round(performance.now() - t) })()`
  // Far enough on that the player itself has forgotten the start.
  for (const to of [40, 80, 120]) {
    await run(SHELL, js(to))
    await sleep(6000)
  }
  const files = () => log.split('watched piece from its file').length - 1
  const had = files()
  const ms = await run(SHELL, js(3))
  must(files() > had, 'nothing came from the files')
  must(ms < 1000, `${ms} ms`)
  return `${ms} ms, AnymePlayr ${memory()} MB`
})
await check('full screen', async () => {
  const size = () => run(SHELL, `[innerWidth, innerHeight, screen.width, screen.height].join()`)
  const key = () => run(SHELL, `window.dispatchEvent(new KeyboardEvent('keydown', { key: 'f', code: 'KeyF', bubbles: true }))`)
  await key()
  const full = await until('a full window', async () => {
    const [w, h, sw, sh] = (await size()).split(',')
    return w === sw && h === sh && `${w}x${h}`
  }, 10)
  await sleep(1000)
  picture('4-fullscreen')
  // Out again with the button.
  await run(SHELL, `document.querySelector('[aria-label="Exit full screen"]').click()`)
  await until('the window again', () => run(SHELL, `!!document.querySelector('[aria-label="Full screen"]')`), 10)
  await until('a smaller window', async () => {
    const [w, h, sw, sh] = (await size()).split(',')
    return w !== sw || h !== sh
  }, 10)
  return full
})
await check('back to the site', async () => {
  await sleep(1000)
  await run(SHELL, `window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', code: 'Escape', bubbles: true }))`)
  await until('the address bar', () => run(SHELL, `!!document.querySelector('header input')`), 10)
  await sleep(1000)
  picture('5-back')
})
await check('video leaves the memory', async () => {
  const before = memory()
  await until('freed memory', () => /video memory: \d+ MB freed/.test(log), 45)
  await sleep(1000)
  const after = memory()
  const freed = Number(/video memory: (\d+) MB freed/.exec(log)[1])
  must(freed > 5 && before - after > freed / 2, `${freed} MB freed, but ${before} -> ${after} MB`)
  return `AnymePlayr ${before} -> ${after} MB, WebView2 now ${webviews()} MB`
})
await check('the next episode stays in full screen', async () => {
  const press = (key) => run(SHELL, `window.dispatchEvent(new KeyboardEvent('keydown', { key: '${key}', bubbles: true }))`)
  const full = () => run(SHELL, `innerWidth === screen.width && innerHeight === screen.height`)
  must(await click('Play in AnymePlayr'), 'no Watch button')
  await until('the player', () => run(SHELL, `!!document.querySelector('video')`))
  await press('f')
  await until('a full window', full, 10)
  // The page's next-episode link is read a moment after the player opens.
  await until('the switch', async () => {
    await press('N')
    await sleep(300)
    return run(SHELL, `/Opening /.test(document.body.textContent) && !document.querySelector('video')`)
  })
  for (let i = 0; i < 10; i++) {
    must(await full(), `left full screen after ${i * 300} ms`)
    await sleep(300)
  }
  picture('5-next-episode')
  // Escape: first out of full screen, then back to the site.
  await press('Escape')
  await until('a normal window', async () => !(await full()), 10)
  await press('Escape')
  await until('the address bar', () => run(SHELL, `!!document.querySelector('header input')`), 10)
})
/** A page in Settings, from the list next to it. */
const settingsPage = async (name) => {
  const found = await run(SHELL, `(() => { const b = [...document.querySelectorAll('nav[aria-label="Settings"] button')].find((b) => b.querySelector('b').textContent === '${name}'); b?.click(); return !!b })()`)
  must(found, `no ${name} page`)
  await sleep(300)
}
await check('settings', async () => {
  must(await click('Settings'), 'no Settings button')
  await sleep(1500)
  picture('6-settings')
  await settingsPage('Downloads')
  must(await run(SHELL, `document.body.textContent.includes('Watched video on disk')`), 'the disk setting is missing')
})
await check('a new version is found', async () => {
  await settingsPage('Updates and help')
  must(await click('Check now'), 'no Check now button')
  await until('the new version', () => run(SHELL, `document.body.textContent.includes('AnymePlayr 99.0.0 is available')`), 10)
  await run(SHELL, `[...document.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Check now').scrollIntoView({ block: 'center' })`)
  await sleep(500)
  picture('7-update')
  must(await click('Download page'), 'no Download page button')
  await until('its page in the browser', () => /update page \S+\/releases\/tag\/v99\.0\.0: opened true/.test(log), 10)
})
await check('a test version is found only when asked', async () => {
  const flip = () => run(SHELL, `[...document.querySelectorAll('label')].find((l) => l.textContent.includes('Include test versions')).querySelector('input').click()`)
  const shows = (version) => run(SHELL, `document.body.textContent.includes('AnymePlayr ${version} is available')`)
  await flip()
  await until('the old answer to go', async () => !(await shows('99.0.0')), 5)
  must(await click('Check now'), 'no Check now button')
  await until('the test version', () => shows('99.2.0-beta.1'), 10)
  await flip()
  must(await click('Check now'), 'no Check now button')
  await until('the finished version again', () => shows('99.0.0'), 10)
})
await check('sync with another device', async () => {
  await settingsPage('Sync')
  const fill = (i, text) => run(SHELL, `(() => { const e = document.querySelectorAll('form input')[${i}]; e.closest('details').open = true
    e.value = ${JSON.stringify(text)}; e.dispatchEvent(new Event('input', { bubbles: true })); e.scrollIntoView({ block: 'center' }) })()`)
  await fill(0, 'me/lists')
  await fill(1, 'test-key')
  await fill(2, PASSWORD)
  await sleep(300)
  picture('8-sync')
  must(await click('Turn on sync'), 'no button')
  await until('the first sync', () => run(SHELL, `document.body.textContent.includes('Last synced')`), 15)
  const other = openLists()
  const show = other.lists.watching[0]
  must(show?.pageUrl.includes('/show/episode-1') && show.position > 0, JSON.stringify(other.lists))
  must(!Buffer.from(repo.content, 'base64').toString().includes('episode'), 'GitHub can read it')
  // It goes on with the next episode, and adds a favourite.
  other.lists.watching = [{ ...show, number: 2, pageUrl: show.pageUrl.replace('episode-1', 'episode-2'), position: 300, updated: Date.now() }]
  other.lists.favourites = [{ key: 'other.example/', title: 'From the other device', url: 'http://other.example/', added: Date.now() }]
  saveLists(other)
  must(await click('Sync now'), 'no Sync now button')
  const saved = (key) => run(SHELL, `localStorage.getItem('${key}')`)
  await until('the other favourite', async () => /From the other device/.test(await saved('anymeplayr.bookmarks')), 15)
  must(/episode-2/.test(await saved('anymeplayr.watching')), 'the episode did not come')
  await sleep(500)
  picture('9-synced')
  // Off: the keys are gone, the lists stay.
  must(await click('Turn off'), 'no Turn off button')
  await until('sync off', () => run(SHELL, `document.body.textContent.includes('Sync between devices')`), 10)
  must(/From the other device/.test(await saved('anymeplayr.bookmarks')), 'the lists are gone')
  return `${repo.sha} saves`
})
await check('no errors in the log', () => {
  const bad = log.split('\n').filter((l) => /\[ERROR\]|panicked/.test(l))
  must(!bad.length, bad.slice(0, 5).join('\n'))
})

app.kill()
const failed = results.filter(([ok]) => !ok).length
writeFileSync(join(out, 'result.txt'), results.map(([ok, n, note]) => `${ok ? 'ok  ' : 'FAIL'} ${n} ${note}`).join('\n'))
console.log(`${results.length - failed}/${results.length} passed`)
process.exit(failed ? 1 : 0)
