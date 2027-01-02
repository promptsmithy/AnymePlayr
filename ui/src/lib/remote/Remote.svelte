<script lang="ts">
  // The phone as remote control for AnymePlayr on a computer.
  import { onMount, untrack } from 'svelte'
  import { remote, type Place, type FoundComputer, type RemoteCommand, type RemoteLink } from '../bridge'
  import { config } from '../player/config.svelte'
  import Icon from '../player/Icon.svelte'
  import { isFinished, watching, type Watched } from '../browse/history.svelte'

  let {
    sending = null,
    computers = [],
    onContinue,
    onClose,
  }: {
    /** What played on this phone and goes on there, once connected. */
    sending?: Place | null
    /** The paired ones. */
    computers?: FoundComputer[]
    /** Go on here with what the computer plays. */
    onContinue: (p: Place) => void
    onClose: () => void
  } = $props()

  const LAST = 'anymeplayr.remote'
  /** Still to be sent. */
  let waiting = $state.raw(untrack(() => sending))

  let found = $state<FoundComputer[]>([])
  let link = $state<RemoteLink | null>(null)
  let problem = $state('')
  /** iOS didn't let us search. */
  let denied = $state(false)
  let byHand = $state(false)
  let address = $state('')
  let code = $state('')
  /** Where the last connection went, for connecting again. */
  let target = ''
  let wasOn = false
  let tries = 0
  let again: ReturnType<typeof setTimeout> | undefined
  let searchAgain: ReturnType<typeof setTimeout> | undefined

  const on = $derived(link?.is === 'on' ? link : null)
  const player = $derived(on?.player ?? null)

  const search = () => remote.find(true).catch((e) => (problem = String(e)))

  onMount(() => {
    const listening = [
      remote.onFound((l) => {
        denied = false
        found = l
      }),
      remote.onFindFailed((e) => {
        denied = e === 'local network'
        if (!denied) problem = e
        // The question may still be on the screen: look again after it.
        clearTimeout(searchAgain)
        searchAgain = setTimeout(search, 3000)
      }),
      remote.onLink(onLink),
    ]
    search()
    if (waiting) {
      const last = localStorage.getItem(LAST)
      const to = computers.find((c) => c.id === last) ?? (computers.length === 1 ? computers[0] : undefined)
      if (to) Promise.all(listening).then(() => connect(to.id))
    }
    const back = () => {
      if (document.visibilityState === 'visible' && wasOn && link?.is === 'off') connect(target)
    }
    document.addEventListener('visibilitychange', back)
    return () => {
      document.removeEventListener('visibilitychange', back)
      clearTimeout(again)
      clearTimeout(searchAgain)
      clearTimeout(volumeTimer)
      clearTimeout(askedTimer)
      for (const l of listening) l.then((f) => f())
      remote.find(false).catch(() => {})
      remote.leave().catch(() => {})
    }
  })

  function onLink(l: RemoteLink) {
    if (l.is === 'code') code = ''
    if (l.is === 'on') {
      wasOn = true
      tries = 0
      problem = ''
      target = l.id
      localStorage.setItem(LAST, l.id)
      if (waiting) {
        press({ do: 'watch', ...waiting })
        waiting = null
      }
    }
    if (l.is === 'off') {
      // It was there: the Wi-Fi had a hiccup, or the phone was asleep.
      if (l.again && wasOn && tries < 3 && document.visibilityState === 'visible') {
        tries++
        clearTimeout(again)
        again = setTimeout(() => connect(target), 1000)
        link = { is: 'connecting' }
        return
      }
      problem = l.error ?? ''
      search()
    }
    link = l
  }

  async function connect(to: string) {
    clearTimeout(again)
    target = to
    problem = ''
    try {
      await remote.connect(to)
    } catch (e) {
      problem = String(e)
    }
  }
  function choose(to: string) {
    wasOn = false
    connect(to)
  }
  function disconnect() {
    clearTimeout(again)
    wasOn = false
    link = null
    problem = ''
    remote.leave().catch(() => {})
    search()
  }
  function back() {
    if (link && link.is !== 'off') disconnect()
    else onClose()
  }

  function line(w: Watched): string {
    const n = w.number == null ? null : isFinished(w) && w.nextUrl ? w.number + 1 : w.number
    return n == null ? (w.name ?? '') : `Episode ${n}`
  }
  /** What was tapped, until the computer says what it does. */
  let asked = $state<string | null>(null)
  let askedTimer: ReturnType<typeof setTimeout> | undefined
  function watch(w: Watched) {
    asked = w.key
    const { show, number, name, pageUrl, nextUrl, position, duration } = w
    press({ do: 'watch', show, number, name, pageUrl, nextUrl, position, duration })
    clearTimeout(askedTimer)
    askedTimer = setTimeout(() => (asked = null), 4000)
  }
  $effect(() => {
    if (player?.loading) asked = null
  })

  /** The same episode here. The computer pauses first and says where. */
  let moving = $state(false)
  async function continueHere() {
    const p = player?.watch
    if (!p || moving) return
    moving = true
    if (player?.playing) press({ do: 'pause' })
    for (let i = 0; i < 20 && player?.playing; i++) await new Promise((r) => setTimeout(r, 75))
    onContinue({ ...p, position: player?.time ?? p.position })
  }

  function typeCode(text: string) {
    code = text.replace(/\D/g, '').slice(0, 4)
    if (code.length === 4) remote.code(code).catch((e) => (problem = String(e)))
  }
  const focus = (el: HTMLInputElement) => el.focus()

  const press = (command: RemoteCommand) => void remote.press(command).catch(() => {})

  // What the finger set stays until the computer has answered.
  let seeking = $state<number | null>(null)
  let volume = $state<number | null>(null)
  let volumeTimer: ReturnType<typeof setTimeout> | undefined
  let volumeSent = 0
  function seek(to: number) {
    seeking = to
    press({ do: 'seek', to })
    setTimeout(() => seeking === to && (seeking = null), 1200)
  }
  function setVolume(to: number, last: boolean) {
    volume = to
    clearTimeout(volumeTimer)
    if (last || Date.now() - volumeSent > 120) {
      volumeSent = Date.now()
      press({ do: 'volume', to })
    }
    if (last) volumeTimer = setTimeout(() => (volume = null), 1200)
  }

  const fmt = (t: number) => {
    const h = Math.floor(t / 3600)
    const m = Math.floor((t % 3600) / 60)
    const sec = String(Math.floor(t % 60)).padStart(2, '0')
    return h ? `${h}:${String(m).padStart(2, '0')}:${sec}` : `${m}:${sec}`
  }
  const time = $derived(seeking ?? player?.time ?? 0)
  const loudness = $derived(volume ?? (player?.muted ? 0 : (player?.volume ?? 0)))
  const step = $derived(config.seek.large)
</script>

<main>
  <button class="up" onclick={back}><Icon name="chevronLeft" size={18} />{on || link?.is === 'code' ? 'Computers' : 'Home'}</button>

  {#if on}
    <h1>{on.name}</h1>
    {#if player && !player.loading}
      <div class="now">
        <b>{player.title}</b>
        {#if player.show}<span>{player.show}</span>{/if}
      </div>
      <div class="bar">
        <input
          type="range"
          aria-label="Position"
          min="0"
          max={Math.max(1, player.duration)}
          step="1"
          value={time}
          style:--at="{(time / Math.max(1, player.duration)) * 100}%"
          oninput={(e) => (seeking = e.currentTarget.valueAsNumber)}
          onchange={(e) => seek(e.currentTarget.valueAsNumber)}
        />
        <div class="times"><span>{fmt(time)}</span><span>{fmt(player.duration)}</span></div>
      </div>
      <div class="buttons">
        <button disabled={!player.hasPrev} aria-label="Previous episode" onclick={() => press({ do: 'prev' })}><Icon name="prev" size={26} /></button>
        <button aria-label="Back {step} seconds" onclick={() => press({ do: 'seekBy', by: -step })}><Icon name="back" size={30} /></button>
        <button class="play glass" aria-label={player.playing ? 'Pause' : 'Play'} onclick={() => press({ do: 'playPause' })}>
          <Icon name={player.playing ? 'pause' : 'play'} size={38} />
        </button>
        <button aria-label="Forward {step} seconds" onclick={() => press({ do: 'seekBy', by: step })}><Icon name="forward" size={30} /></button>
        <button disabled={!player.hasNext} aria-label="Next episode" onclick={() => press({ do: 'next' })}><Icon name="next" size={26} /></button>
      </div>
      <div class="extra">
        {#if player.skip}<button class="pill glass" onclick={() => press({ do: 'skip' })}>{player.skip}</button>{/if}
        <button class="pill glass" onclick={() => press({ do: 'fullscreen' })}>{player.fullscreen ? 'Exit full screen' : 'Full screen'}</button>
        {#if player.watch}<button class="pill glass" disabled={moving} onclick={continueHere}>Continue here</button>{/if}
      </div>
      <div class="group">
        <div class="row">
          <button class="mute" aria-label={player.muted ? 'Sound on' : 'Mute'} onclick={() => press({ do: 'mute' })}>
            <Icon name={player.muted ? 'muted' : 'volume2'} size={22} />
          </button>
          <input
            type="range"
            aria-label="Volume"
            min="0"
            max="1"
            step="0.01"
            value={loudness}
            style:--at="{loudness * 100}%"
            oninput={(e) => setVolume(e.currentTarget.valueAsNumber, false)}
            onchange={(e) => setVolume(e.currentTarget.valueAsNumber, true)}
          />
        </div>
      </div>
      <div class="group">
        {#each player.settings as x (x.id)}
          <label class="row">
            <span>{x.name}</span>
            <select value={x.now} onchange={(e) => press({ do: 'choose', setting: x.id, choice: e.currentTarget.value })}>
              {#if !x.now}<option value="" disabled>Choose</option>{/if}
              {#each x.choices as c, n (n)}<option value={c.id}>{c.label}</option>{/each}
            </select>
          </label>
        {/each}
      </div>
    {:else}
      <div class={['wait', { short: watching.list.length }]}>
        {#if player}
          <div class="spinner"></div>
          <p>Opening {player.title}…</p>
        {:else}
          <p>Nothing is playing.</p>
          {#if !watching.list.length}<p class="dim">Start a video on {on.name}.</p>{/if}
        {/if}
      </div>
    {/if}
    {#if watching.list.length}
      <h2>Play on {on.name}</h2>
      <ul class="shows">
        {#each watching.list.slice(0, 10) as w (w.key)}
          <li>
            <button class="computer" onclick={() => watch(w)}>
              <span class="show"><b>{w.show}</b><small>{line(w)}</small></span>
              {#if asked === w.key}<span class="spinner small"></span>{:else}<Icon name="play" size={18} />{/if}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  {:else if link?.is === 'code'}
    <h1>{link.name}</h1>
    <div class="wait typing">
      <p>Type the code that {link.name} shows now.</p>
      <input
        class="code"
        inputmode="numeric"
        autocomplete="off"
        aria-label="Code"
        value={code}
        {@attach focus}
        oninput={(e) => {
          typeCode(e.currentTarget.value)
          e.currentTarget.value = code
        }}
      />
    </div>
  {:else if link?.is === 'connecting'}
    <h1>Remote</h1>
    <div class="wait">
      <div class="spinner"></div>
      <p>Connecting…</p>
    </div>
  {:else}
    <h1>Remote</h1>
    {#if waiting}<p class="help">Choose the computer to continue {waiting.show} on.</p>{/if}
    {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
    {#if found.length}
      <ul>
        {#each found as c (c.id)}
          <li>
            <button class="computer" onclick={() => choose(c.id)}>
              <span>{c.name}</span>
              {#if c.paired}<small>Paired</small>{/if}
              <span class="arrow"><Icon name="chevronLeft" size={16} /></span>
            </button>
          </li>
        {/each}
      </ul>
    {:else if denied}
      <p class="help">AnymePlayr isn't allowed to look for your computer. In the iPhone's Settings, open AnymePlayr and turn on Local Network.</p>
    {:else}
      <div class="searching"><div class="spinner small"></div>Looking for AnymePlayr on your computers…</div>
    {/if}
    <p class="help">On the computer, open AnymePlayr's Settings → Phone remote and turn it on. Both must be on the same Wi-Fi.</p>
    {#if byHand}
      <form
        onsubmit={(e) => {
          e.preventDefault()
          choose(address)
        }}
      >
        <input class="address" inputmode="decimal" placeholder="192.168.1.20" aria-label="The computer's address" autocomplete="off" bind:value={address} {@attach focus} />
        <button class="text" disabled={!address.trim()}>Connect</button>
      </form>
      <p class="help">The address is on the same settings page.</p>
    {:else}
      <button class="text" onclick={() => (byHand = true)}>It isn't in the list</button>
    {/if}
  {/if}
</main>

<style>
  main {
    --control: #0a84ff;
    position: fixed;
    inset: var(--topbar-total) 0 0 0;
    overflow: auto;
    padding: 20px max(16px, calc(50vw - 260px), var(--safe-right)) calc(40px + var(--safe-bottom)) max(16px, calc(50vw - 260px), var(--safe-left));
    background: var(--bg);
  }
  h1 { font-size: 28px; font-weight: 700; margin: 0; overflow-wrap: anywhere; }
  .up { display: inline-flex; align-items: center; gap: 4px; margin: 0 0 6px -4px; padding: 6px 8px 6px 0; font-size: 15px; color: var(--control); }
  ul { list-style: none; margin: 22px 0 0; padding: 0 0 0 16px; border-radius: 14px; background: var(--surface); }
  li:not(:last-child) { border-bottom: 0.5px solid color-mix(in srgb, var(--text-dim) 30%, transparent); }
  .computer { display: flex; align-items: center; gap: 10px; width: 100%; min-height: 54px; padding: 0 14px 0 0; text-align: left; font-size: 16px; font-weight: 500; }
  .computer span:first-child { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .computer small { color: var(--text-dim); font-size: 13px; font-weight: 400; }
  .arrow { display: grid; color: var(--text-dim); transform: scaleX(-1); }
  .searching { display: flex; align-items: center; gap: 10px; margin: 26px 2px 0; font-size: 15px; }
  .help { margin: 14px 2px 0; font-size: 13.5px; line-height: 1.4; color: var(--text-dim); }
  .problem { margin: 16px 2px 0; font-size: 14px; line-height: 1.4; color: #ff453a; }
  .text { margin-top: 10px; padding: 8px 2px; font-size: 15px; color: var(--control); }
  .text:disabled { opacity: 0.4; }
  form { display: flex; align-items: center; gap: 12px; margin-top: 16px; }
  form .text { margin: 0; }
  .address { flex: 1; min-width: 0; padding: 12px 14px; border: 0; border-radius: 12px; background: var(--surface); color: var(--text); font-size: 16px; }
  .wait { display: flex; flex-direction: column; align-items: center; gap: 4px; margin-top: 22vh; text-align: center; }
  .wait.short { margin-top: 40px; }
  h2 { margin: 34px 2px 0; font-size: 18px; font-weight: 600; }
  .shows { margin-top: 10px; }
  .computer .show { display: flex; flex-direction: column; gap: 2px; padding: 9px 0; }
  .show b { overflow: hidden; text-overflow: ellipsis; font-weight: 500; }
  .wait.typing { margin-top: 24px; }
  .wait p { margin: 4px; font-size: 16px; }
  .wait .dim { color: var(--text-dim); font-size: 14px; }
  .code { width: 190px; margin-top: 18px; padding: 12px 0 12px 16px; border: 0; border-radius: 16px; background: var(--surface); color: var(--text); font-size: 34px; font-weight: 600; letter-spacing: 16px; text-align: center; font-variant-numeric: tabular-nums; }
  .spinner { width: 34px; height: 34px; margin-bottom: 8px; border-radius: 50%; border: 3px solid color-mix(in srgb, var(--text) 18%, transparent); border-top-color: var(--text); animation: spin 0.8s linear infinite; }
  .spinner.small { width: 16px; height: 16px; margin: 0; border-width: 2px; }
  @keyframes spin { to { transform: rotate(360deg); } }

  .now { display: flex; flex-direction: column; gap: 4px; margin: 34px 2px 20px; min-height: 48px; }
  .now b { font-size: 19px; font-weight: 600; line-height: 1.25; display: -webkit-box; line-clamp: 2; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .now span { color: var(--text-dim); font-size: 15px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .times { display: flex; justify-content: space-between; margin-top: 2px; font-size: 12.5px; color: var(--text-dim); font-variant-numeric: tabular-nums; }
  input[type='range'] { appearance: none; -webkit-appearance: none; width: 100%; height: 30px; margin: 0; background: none; }
  input[type='range']::-webkit-slider-runnable-track {
    height: 6px;
    border-radius: 3px;
    background: linear-gradient(to right, var(--text) var(--at), color-mix(in srgb, var(--text) 18%, transparent) var(--at));
  }
  input[type='range']::-webkit-slider-thumb { -webkit-appearance: none; width: 20px; height: 20px; margin-top: -7px; border-radius: 50%; background: #fff; box-shadow: 0 1px 5px rgba(0, 0, 0, 0.35); }
  .buttons { display: flex; align-items: center; justify-content: space-between; margin: 26px 0 22px; }
  .buttons button { display: grid; place-items: center; width: 54px; height: 54px; color: var(--text); }
  .buttons button:active, .pill:active { opacity: 0.55; }
  .buttons button:disabled { opacity: 0.25; }
  .buttons .play { width: 84px; height: 84px; border-radius: 50%; }
  .extra { display: flex; flex-wrap: wrap; justify-content: center; gap: 10px; margin-bottom: 26px; }
  .pill { padding: 11px 20px; border-radius: 999px; font-size: 15px; font-weight: 500; color: var(--text); }
  .group + .group { margin-top: 16px; }
  .group { padding: 0 16px; border-radius: 14px; background: var(--surface); }
  .row { display: flex; align-items: center; gap: 14px; min-height: 54px; font-size: 15px; }
  .row:not(:last-child) { border-bottom: 0.5px solid color-mix(in srgb, var(--text-dim) 30%, transparent); }
  .mute { display: grid; color: var(--text); }
  select { flex: 1; min-width: 0; margin-left: auto; border: 0; background: none; color: var(--text-dim); font: inherit; text-align: right; text-align-last: right; }
</style>
