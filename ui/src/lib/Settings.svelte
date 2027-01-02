<script lang="ts">
  import { downloads, settings, type AdblockStatus, type DownloadFolder } from './bridge'
  import { MediaQuery } from 'svelte/reactivity'
  import { config, defaultConfig, isIOS, isWindows, subtitleCss, UPSCALERS, type GlassConfig } from './player/config.svelte'
  import Icon from './player/Icon.svelte'
  import SubtitleExample from './SubtitleExample.svelte'
  import { clearSites, sites } from './browse/sites.svelte'
  import HelpSettings from './HelpSettings.svelte'
  import RemoteSettings from './remote/RemoteSettings.svelte'
  import SyncSettings from './SyncSettings.svelte'
  import SleepCustom from './SleepCustom.svelte'
  import { setSleep, sleep, sleepLabel } from './sleep.svelte'
  import { available, checkedAt, checkForUpdate, openUpdate, update } from './update.svelte'

  let { onClose, page }: { onClose: () => void; /** Address of the open site, if any. */ page: string } = $props()

  // Ad blocker: the switch for the open site, and what's in use now.
  const site = $derived.by(() => {
    try {
      return new URL(page).hostname.replace(/^www\./, '')
    } catch {
      return ''
    }
  })
  const updateNote = $derived.by(() => {
    if (update.checking) return 'Checking…'
    if (update.error) return update.error
    const found = available()
    if (found) return `AnymePlayr ${found.version} is available.`
    return checkedAt() ? 'You have the latest version.' : ''
  })
  let folder = $state<DownloadFolder | null>(null)
  $effect(() => {
    downloads.setFolder(config.downloadFolder).then((f) => (folder = f)).catch(() => {})
  })
  async function chooseFolder() {
    const path = await downloads.chooseFolder()
    if (path) config.downloadFolder = path
  }
  let blocker = $state<AdblockStatus | null>(null)
  $effect(() => {
    const read = () => settings.adblockStatus().then((s) => (blocker = s)).catch(() => {})
    read()
    const timer = setInterval(read, 2000)
    return () => clearInterval(timer)
  })
  const blockerNote = $derived.by(() => {
    if (!config.adblock.enabled) return 'Off. Reload an open page to see its ads again.'
    if (blocker?.working) return 'Updating the filters…'
    if (!blocker?.rules) return 'No filters in use.'
    const when = blocker.updated ? new Date(blocker.updated * 1000).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' }) : ''
    return `${blocker.rules.toLocaleString()} rules in use${when && `, lists from ${when}`}. Changes show after you reload the page.`
  })
  // The filter lists page.
  let scroller = $state<HTMLElement>()
  let filtersOpen = $state(false)
  let newList = $state('')
  let ownRules = $state(config.adblock.rules)
  let listError = $state('')
  const listsOn = $derived(blocker?.lists.filter((l) => l.on).length ?? 0)

  function openFilters(open: boolean) {
    filtersOpen = open
    listError = ''
    ownRules = config.adblock.rules
    scroller?.scrollTo(0, 0)
  }
  function setList(id: string, on: boolean) {
    const rest = config.adblock.off.filter((o) => o !== id)
    config.adblock.off = on ? rest : [...rest, id]
  }
  function addList(e: SubmitEvent) {
    e.preventDefault()
    const typed = newList.trim()
    if (!typed) return
    let url: URL
    try {
      url = new URL(typed.includes('://') ? typed : `https://${typed}`)
    } catch {
      listError = "That isn't a web address."
      return
    }
    if (url.protocol !== 'https:' || !url.hostname.includes('.')) {
      listError = 'The address has to start with https://'
      return
    }
    if (config.adblock.lists.includes(url.href) || blocker?.lists.some((l) => l.url === url.href)) {
      listError = 'You already have this list.'
      return
    }
    if (config.adblock.lists.length >= 20) {
      listError = 'You can add up to 20 lists.'
      return
    }
    listError = ''
    newList = ''
    config.adblock.lists = [...config.adblock.lists, url.href]
  }
  function removeList(url: string) {
    config.adblock.lists = config.adblock.lists.filter((l) => l !== url)
  }
  function setAllowed(host: string, allow: boolean) {
    const rest = config.adblock.allowed.filter((h) => h !== host)
    config.adblock.allowed = allow ? [...rest, host] : rest
  }

  type Num = { key: 'connections' | 'segmentsAhead' | 'mp4AheadMb' | 'cacheMb' | 'diskMb'; label: string; help: string; min: number; max: number; step: number; unit: string }
  const network: Num[] = [
    { key: 'connections', label: 'Parallel downloads', help: 'How many pieces download at the same time. More only helps on servers that limit speed per connection, and too many can get you blocked.', min: 1, max: 16, step: 1, unit: '' },
    { key: 'segmentsAhead', label: 'Download ahead (HLS)', help: 'Video segments (usually 2–10 s each) downloaded before the player needs them.', min: 0, max: 30, step: 1, unit: 'segments' },
    { key: 'mp4AheadMb', label: 'Download ahead (MP4 / files)', help: 'For single video files.', min: 0, max: 64, step: 1, unit: 'MB' },
    { key: 'cacheMb', label: 'Memory for video', help: isWindows ? 'Downloaded video kept in memory. Older pieces go to a temporary file beyond this.' : 'Downloaded video kept in memory. Older pieces are dropped beyond this.', min: 32, max: 2048, step: 32, unit: 'MB' },
    ...(isWindows
      ? [{ key: 'diskMb' as const, label: 'Watched video on disk', help: 'A temporary file, so that going back is quick. Deleted when you close the player. 0 turns it off.', min: 0, max: 4096, step: 256, unit: 'MB' }]
      : []),
  ]

  const glass: { key: keyof GlassConfig; label: string; help: string; max: number; unit: string }[] = [
    { key: 'fill', label: 'Frost', help: 'How white the glass is. Lower is clearer.', max: 40, unit: '%' },
    { key: 'tint', label: 'Dark tint', help: 'Darkens the glass over video so text stays readable on bright scenes.', max: 70, unit: '%' },
    { key: 'blur', label: 'Blur', help: 'How much the video behind the glass is blurred.', max: 40, unit: 'px' },
    { key: 'border', label: 'Edge highlight', help: 'The light rim along the top edge.', max: 50, unit: '%' },
  ]
  const looks = [['clear', 'Clear'], ['regular', 'Regular'], ['frosted', 'Frosted'], ['custom', 'Custom']] as const

  // iPhone / iPad: while a subtitle slider moves, show the subtitle over the
  // settings, as the player would. On a computer the box above the sliders
  // shows it, without covering the window.
  let sliding = $state(false)
  const stopSliding = () => (sliding = false)

  // One page per subject. A wide window has the list next to the page, a
  // narrow one has the list first.
  const pages = [
    { id: 'player', name: 'Player', about: isWindows ? 'Upscaling, seeking and gestures' : 'Seeking and gestures' },
    { id: 'episodes', name: 'Episodes', about: 'Skip the intro, play the next one' },
    { id: 'subtitles', name: 'Subtitles', about: 'When they show, and how they look' },
    { id: 'appearance', name: 'Appearance', about: 'Theme and glass' },
    { id: 'websites', name: 'Websites', about: 'Ad blocker and history' },
    { id: 'downloads', name: 'Downloads', about: 'Folder, speed and memory' },
    { id: 'sync', name: 'Sync', about: 'Your lists on all your devices' },
    { id: 'sleep', name: 'Sleep timer', about: 'Pause after some time' },
    ...(isIOS ? [] : [{ id: 'remote', name: 'Phone remote', about: 'Control the player from your iPhone' } as const]),
    { id: 'about', name: isWindows ? 'Updates and help' : 'Updates', about: isWindows ? 'New versions and the log' : 'The version you have' },
  ] as const
  type Page = (typeof pages)[number]['id']
  const wide = new MediaQuery('(min-width: 760px)')
  let chosen = $state<Page | null>(null)
  const shown = $derived(chosen ?? (wide.current ? 'player' : null))
  const title = $derived(pages.find((p) => p.id === shown)?.name)
  function open(id: Page | null) {
    chosen = id
    scroller?.scrollTo(0, 0)
  }
  /** One step back: from the lists, from a page, then out. */
  function back() {
    if (filtersOpen) openFilters(false)
    else if (chosen && !wide.current) open(null)
    else onClose()
  }

  function resetNetwork() {
    config.network = { ...defaultConfig.network }
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && back()} onpointerup={stopSliding} ontouchend={stopSliding} ontouchcancel={stopSliding} onblur={stopSliding} />

{#if sliding && isIOS}<SubtitleExample />{/if}

<main bind:this={scroller}>
{#if filtersOpen}
  <header>
    <button class="back" title="Back" aria-label="Back to Settings" onclick={() => openFilters(false)}><Icon name="chevronLeft" size={26} /></button>
    <h1>Filter lists</h1>
  </header>

  <section>
    <h2>Lists</h2>
<div class="group">
    {#each blocker?.lists ?? [] as l (l.id)}
      {#if l.custom}
        <div class="row">
          <span><b>{l.name}</b> <small class={{ path: true, bad: l.error }}>{l.error ?? l.url}</small></span>
          <button class="link" onclick={() => removeList(l.url)}>Remove</button>
        </div>
      {:else}
        <label class="row">
          <span><b>{l.name}</b> {#if l.error}<small class="bad">{l.error}</small>{/if}</span>
          <input type="checkbox" checked={!config.adblock.off.includes(l.id)} onchange={(e) => setList(l.id, e.currentTarget.checked)} />
        </label>
      {/if}
    {/each}
</div>
    <p class="note">{blockerNote}</p>
  </section>

  <section>
    <h2>Add a list</h2>
    <form class="add" onsubmit={addList}>
      <input
        type="text"
        inputmode="url"
        placeholder="https://example.com/list.txt"
        aria-label="Address of a filter list"
        autocapitalize="off"
        autocorrect="off"
        spellcheck="false"
        bind:value={newList}
      />
      <button class="close" disabled={!newList.trim()}>Add</button>
    </form>
    <p class={{ note: true, bad: listError }}>{listError || 'Any list made for uBlock Origin or Adblock Plus, or a hosts file. AnymePlayr updates it every day.'}</p>
  </section>

  <section>
    <h2>My filters</h2>
    <textarea
      rows="7"
      placeholder={'ads.example.com\nexample.com##.banner'}
      aria-label="My filters, one per line"
      autocapitalize="off"
      autocorrect="off"
      spellcheck="false"
      maxlength="200000"
      bind:value={ownRules}
    ></textarea>
    <div class="save">
      <p class="note">One per line. A site name blocks that site's requests; <code>site##.name</code> hides a part of a page.</p>
      <button class="close" disabled={ownRules === config.adblock.rules} onclick={() => (config.adblock.rules = ownRules)}>Save</button>
    </div>
    {#if blocker?.ignored.length && !blocker.working}
      <p class="note bad">Can't be used here: {blocker.ignored.slice(0, 5).join(', ')}{blocker.ignored.length > 5 ? ` and ${blocker.ignored.length - 5} more` : ''}</p>
    {/if}
  </section>
{:else}
  <header>
    <button class="back" title="Back" aria-label="Back" onclick={back}><Icon name="chevronLeft" size={26} /></button>
    <h1>{wide.current || !shown ? 'Settings' : title}</h1>
  </header>

  <div class={['pages', { wide: wide.current }]}>
  {#if wide.current || !shown}
    <nav class={{ group: !wide.current }} aria-label="Settings">
      {#each pages as p (p.id)}
        <button class="row nav" aria-current={shown === p.id ? 'page' : undefined} onclick={() => open(p.id)}>
          <span><b>{p.name}</b>{#if !wide.current}<small>{p.about}</small>{/if}</span>
          {#if !wide.current}<span class="next" aria-hidden="true">›</span>{/if}
        </button>
      {/each}
    </nav>
  {/if}
  <div class="detail">
  {#if shown === 'player'}
  <section>
    <h2>Video</h2>
<div class="group">
    <label class="row">
      <span>
        <b>Open AnymePlayr's player by itself</b>
        <small>When a page loads a video. Otherwise use the ▶ AnymePlayr buttons.</small>
      </span>
      <select bind:value={config.autoOpen}>
        <option value="off">Never</option>
        <option value="hls">Streams only (HLS)</option>
        <option value="any">Any video</option>
      </select>
    </label>
    {#if isWindows}
      <label class="row">
        <span>
          <b>Upscale the video</b>
          <small>Sharper lines when the window is larger than the video, made for anime. Uses the graphics card and more memory. Also under ⚙ in the player.</small>
        </span>
        <select bind:value={config.upscale}>
          {#each UPSCALERS as u (u.id)}<option value={u.id}>{u.name}{u.hint ? `: ${u.hint}` : ''}</option>{/each}
        </select>
      </label>
      {#if config.upscale !== 'off'}
        <label class="row">
          <span>
            <b>Colours while upscaling</b>
            <small>Only differs on wide-colour screens. Vivid looks the same as without upscaling, Accurate is softer.</small>
          </span>
          <select bind:value={config.upscaleColours}>
            <option value="vivid">Vivid</option>
            <option value="accurate">Accurate</option>
          </select>
        </label>
      {/if}
    {/if}
</div>
  </section>

  <section>
    <h2>Seeking</h2>
<div class="group">
    <label class="row" hidden={isIOS}>
      <span><b>Seek step</b> <small>Arrow keys</small></span>
      <span class="value"><input type="number" min="1" max="120" bind:value={config.seek.small} /> s</span>
    </label>
    <label class="row">
      <span><b>{isIOS ? 'Seek step' : 'Large seek step'}</b> <small>{isIOS ? 'Double-tap the sides and the ↺ ↻ buttons' : 'J / L and the ↺ ↻ buttons'}</small></span>
      <span class="value"><input type="number" min="1" max="600" bind:value={config.seek.large} /> s</span>
    </label>
    <label class="row" hidden={isIOS}>
      <span><b>Pictures on the seek bar</b> <small>Shows the scene you point at. Loads a little more video.</small></span>
      <input type="checkbox" bind:checked={config.thumbnails} />
    </label>
</div>
  </section>

  <section>
    <h2>Gestures</h2>
<div class="group">
    <label class="row">
      <span>
        <b>Drag for volume and brightness</b>
        <small>Drag up or down on the left half of the video for volume, on the right half for brightness. Works with touch and with the mouse.</small>
      </span>
      <input type="checkbox" bind:checked={config.gestures.enabled} />
    </label>
    <label class="row">
      <span><b>Sensitivity</b></span>
      <span class="value slider">
        <input type="range" min="40" max="250" step="10" bind:value={config.gestures.sensitivity} disabled={!config.gestures.enabled} />
        <output>{config.gestures.sensitivity}%</output>
      </span>
    </label>
    <label class="row">
      <span>
        <b>Hold for {config.gestures.holdSpeed}×</b>
        <small>Hold {isIOS ? 'a finger' : 'the mouse button'} on the video to play it faster. Let go for the normal speed.</small>
      </span>
      <input type="checkbox" bind:checked={config.gestures.hold} />
    </label>
</div>
  </section>

  {#if isIOS}
  <section>
    <h2>Background play</h2>
<div class="group">
    <label class="row">
      <span><b>AnymePlayr's player</b> <small>The sound goes on when you lock the phone or open another app.</small></span>
      <input type="checkbox" bind:checked={config.background.player} />
    </label>
    <label class="row">
      <span><b>Websites</b> <small>The same for the websites you open. Some sites don't allow this: check their terms.</small></span>
      <input type="checkbox" bind:checked={config.background.sites} />
    </label>
</div>
  </section>

  <section>
    <h2>Screen</h2>
<div class="group">
    <label class="row">
      <span>
        <b>Play in landscape</b>
        <small>Turn the screen sideways when the player opens and keep it there. Off: follow how you hold the device.</small>
      </span>
      <input type="checkbox" bind:checked={config.landscape} />
    </label>
</div>
  </section>
  {/if}
  {:else if shown === 'episodes'}
  <section>
    <h2>Intro</h2>
<div class="group">
    <label class="row">
      <span>
        <b>Skip the intro automatically</b>
        <small>Only where the time of the intro is known. Otherwise use the Skip button.</small>
      </span>
      <input type="checkbox" bind:checked={config.episodes.skipIntro} />
    </label>
    <label class="row">
      <span>
        <b>Intro and outro times from AniSkip</b>
        <small>
          {config.episodes.aniSkip === 'on'
            ? "Used instead of the site's times. The site's are used where AniSkip has none."
            : config.episodes.aniSkip === 'missing'
              ? 'Used only where the site has no times.'
              : 'Only the times from the site are used.'}
          Made by viewers, mostly for anime. The show's name goes to AniList, and its number and the episode to AniSkip.
        </small>
      </span>
      <select bind:value={config.episodes.aniSkip}>
        <option value="on">On</option>
        <option value="missing">If not available</option>
        <option value="off">Off</option>
      </select>
    </label>
    <label class="row">
      <span><b>Skip button</b> <small>About one anime opening</small></span>
      <span class="value"><input type="number" min="1" max="600" bind:value={config.seek.skip} /> s</span>
    </label>
</div>
  </section>

  <section>
    <h2>Filler</h2>
<div class="group">
    <label class="row">
      <span>
        <b>Show when an episode is filler</b>
        <small>
          From the site if it marks them, otherwise from a list of 45 long shows by
          skipthefiller.com (CC BY 4.0). Nothing is sent.
        </small>
      </span>
      <input type="checkbox" bind:checked={config.episodes.fillerLabels} />
    </label>
    <label class="row">
      <span>
        <b>Skip filler episodes</b>
        <small>Next goes to the first episode after the filler. Episodes that are only partly filler stay.</small>
      </span>
      <input type="checkbox" bind:checked={config.episodes.skipFiller} />
    </label>
</div>
  </section>

  <section>
    <h2>Next episode</h2>
<div class="group">
    <label class="row">
      <span>
        <b>Play the next episode automatically</b>
        <small>When a video ends and AnymePlayr found a next-episode link on the page.</small>
      </span>
      <input type="checkbox" bind:checked={config.episodes.autoNext} />
    </label>
    <label class="row">
      <span><b>Countdown before the next episode</b></span>
      <span class="value">
        <input type="number" min="0" max="60" bind:value={config.episodes.autoNextSeconds} disabled={!config.episodes.autoNext} /> s
      </span>
    </label>
    <label class="row">
      <span>
        <b>Show "Next episode" near the end</b>
        <small>Seconds before the end when the Skip button becomes Next episode.</small>
      </span>
      <span class="value"><input type="number" min="0" max="600" bind:value={config.episodes.nextButtonAt} /> s</span>
    </label>
</div>
  </section>
  {:else if shown === 'subtitles'}
  <section>
    <h2>Subtitles</h2>
<div class="group">
    <label class="row">
      <span>
        <b>Turn subtitles on by themselves</b>
        <small>When the video has some.{isIOS ? ' Use CC in the player to switch them.' : ' Press C in the player to switch them on or off.'}</small>
      </span>
      <input type="checkbox" bind:checked={config.subtitles.auto} />
    </label>
    <!-- A sample line, drawn with the same style as the player. -->
    <div class={['sub-preview', { tall: !isIOS }]} aria-hidden="true">
      <span
        style="{subtitleCss(config.subtitles)}font-size:{(config.subtitles.size / 100) * 17}px"
        style:bottom={isIOS ? null : `${config.subtitles.raise}cqh`}>I'm going to be the Pirate King!</span>
    </div>
    <label class="row">
      <span><b>Style</b></span>
      <select bind:value={config.subtitles.style}>
        <option value="box">Box behind the text</option>
        <option value="outline">Outline, no box</option>
      </select>
    </label>
    <label class="row">
      <span><b>Text colour</b></span>
      <select bind:value={config.subtitles.color}>
        <option value="white">White</option>
        <option value="yellow">Yellow</option>
      </select>
    </label>
    <label class="row">
      <span><b>Text size</b></span>
      <span class="value slider">
        <input type="range" min="50" max="250" step="10" bind:value={config.subtitles.size} oninput={() => (sliding = true)} onchange={stopSliding} />
        <output>{config.subtitles.size}%</output>
      </span>
    </label>
    <label class="row" hidden={config.subtitles.style !== 'box'}>
      <span><b>Background behind the text</b></span>
      <span class="value slider">
        <input type="range" min="0" max="1" step="0.05" bind:value={config.subtitles.background} oninput={() => (sliding = true)} onchange={stopSliding} />
        <output>{Math.round(config.subtitles.background * 100)}%</output>
      </span>
    </label>
    <label class="row">
      <span><b>Raise from the bottom</b></span>
      <span class="value slider">
        <input type="range" min="0" max="30" step="1" bind:value={config.subtitles.raise} oninput={() => (sliding = true)} onchange={stopSliding} />
        <output>{config.subtitles.raise}%</output>
      </span>
    </label>
    <label class="row">
      <span>
        <b>Always use my style</b>
        <small>Every site's subtitles look the same. Off: keep a site's own placement, such as text at the top.</small>
      </span>
      <input type="checkbox" bind:checked={config.subtitles.override} />
    </label>
    <label class="row">
      <span>
        <b>Keep styled anime subtitles</b>
        <small>Some (ASS files) have their own fonts, colours and signs. Off: show them in your style too.</small>
      </span>
      <input type="checkbox" bind:checked={config.subtitles.keepAss} />
    </label>
</div>
  </section>
  {:else if shown === 'appearance'}
  <section>
    <h2>Appearance</h2>
<div class="group">
    <div class="row">
      <span><b>Theme</b> <small>Light, dark, or follow the system.</small></span>
      <span class="presets">
        {#each [['system', 'System'], ['light', 'Light'], ['dark', 'Dark']] as const as [value, label] (value)}
          <button class={{ on: config.theme === value }} onclick={() => (config.theme = value)}>{label}</button>
        {/each}
      </span>
    </div>
    <label class="row">
      <span><b>Liquid glass</b> <small>Player controls, menus, cards and buttons.</small></span>
      <input type="checkbox" bind:checked={config.glass.on} />
    </label>
    {#if config.glass.on}
    <div class="row">
      <span><b>Look</b></span>
      <span class="presets">
        {#each looks as [value, label] (value)}
          <button class={{ on: config.glass.look === value }} onclick={() => (config.glass.look = value)}>{label}</button>
        {/each}
      </span>
    </div>
    <div class="preview">
      <div class="swatch glass dark">Play · 12:04 / 23:40</div>
    </div>
    {#each config.glass.look === 'custom' ? glass : [] as g (g.key)}
      <label class="row">
        <span><b>{g.label}</b> <small>{g.help}</small></span>
        <span class="value slider">
          <input type="range" min="0" max={g.max} step="1" bind:value={config.glass[g.key]} />
          <output>{config.glass[g.key]} {g.unit}</output>
        </span>
      </label>
    {/each}
    {/if}
</div>
  </section>
  {:else if shown === 'websites'}
  {#if blocker?.supported}
  <section>
    <h2>Ad blocker</h2>
<div class="group">
    <label class="row">
      <span><b>Block ads and trackers</b> <small>On the websites you open.</small></span>
      <input type="checkbox" bind:checked={config.adblock.enabled} />
    </label>
    {#if site}
      <label class="row">
        <span><b>Block on {site}</b> <small>Turn off if this site doesn't work.</small></span>
        <input
          type="checkbox"
          disabled={!config.adblock.enabled}
          checked={!config.adblock.allowed.includes(site)}
          onchange={(e) => setAllowed(site, !e.currentTarget.checked)}
        />
      </label>
    {/if}
    {#each config.adblock.allowed.filter((h) => h !== site) as host (host)}
      <div class="row">
        <span><b>{host}</b> <small>Ads allowed</small></span>
        <button class="link" onclick={() => setAllowed(host, false)}>Remove</button>
      </div>
    {/each}
    <button class="row nav" onclick={() => openFilters(true)}>
      <span><b>Filter lists</b> <small>Choose lists, add your own filters.</small></span>
      <span class="value">{listsOn} on ›</span>
    </button>
</div>
    <p class="note">{blockerNote}</p>
  </section>
  {/if}

  <section>
    <h2>History</h2>
<div class="group">
    <label class="row">
      <span><b>Remember sites I open</b> <small>Suggested in the address bar. Kept on this device only.</small></span>
      <input type="checkbox" bind:checked={config.siteHistory} />
    </label>
    <div class="row">
      <span><b>Clear history</b> <small>{sites.list.length === 1 ? '1 site' : `${sites.list.length} sites`}</small></span>
      <button class="link" disabled={!sites.list.length} onclick={clearSites}>Clear</button>
    </div>
</div>
  </section>
  {:else if shown === 'downloads'}
  <section>
    <h2>Downloads</h2>
<div class="group">
    {#if folder}
      <div class="row">
        <span>
          <b>Save to</b>
          <small class="path">{folder.changeable ? folder.path : 'Files app → On My iPhone → AnymePlayr. Deleting AnymePlayr deletes them too.'}</small>
          {#if config.downloadFolder}<button class="link reset" onclick={() => (config.downloadFolder = null)}>Use the standard folder</button>{/if}
        </span>
        {#if folder.changeable}<button class="link" onclick={chooseFolder}>Choose…</button>{/if}
      </div>
    {/if}
    <details>
    <summary class="row">
      <span><b>Speed and memory</b> <small>How fast video loads, and how much is kept.</small></span>
      <span class="arrow" aria-hidden="true">›</span>
    </summary>
    {#if isWindows}
      <label class="row">
        <span>
          <b>Let the website sleep while you watch</b>
          <small>Saves memory. It wakes when you change the episode or go back. Turn it off if videos on a site stop after a while.</small>
        </span>
        <input type="checkbox" bind:checked={config.siteSleep} />
      </label>
    {/if}
    {#each network as n (n.key)}
      <label class="row">
        <span>
          <b>{n.label}</b>
          <small>{n.help}</small>
        </span>
        <span class="value slider">
          <input type="range" min={n.min} max={n.max} step={n.step} bind:value={config.network[n.key]} />
          <output>{config.network[n.key]} {n.unit}</output>
        </span>
      </label>
    {/each}
    <div class="row">
      <span><small>Changes apply to the next downloads.</small></span>
      <button class="link" onclick={resetNetwork}>Reset to defaults</button>
    </div>
    </details>
</div>
    <p class="note">You're responsible for what you save: only download what you have the right to keep.</p>
  </section>
  {:else if shown === 'sync'}
  <SyncSettings />
  {:else if shown === 'sleep'}
  <section>
    <h2>Sleep timer</h2>
<div class="group">
    <div class="row">
      <span><b>Pause after</b> <small>{sleep.until || sleep.episode ? sleepLabel() : "Minutes. Stops AnymePlayr's player and the website."}</small></span>
      <span class="presets">
        <button class={{ on: !sleep.until && !sleep.episode }} onclick={() => setSleep(null)}>Off</button>
        {#each config.sleepMinutes as m (m)}
          <button class={{ on: sleep.minutes === m }} onclick={() => setSleep(m)}>{m}</button>
        {/each}
      </span>
    </div>
    <div class="row">
      <span><b>Custom</b></span>
      <SleepCustom />
    </div>
</div>
  </section>
  {:else if shown === 'remote'}
  <RemoteSettings />
  {:else if shown === 'about'}
  <section>
    <h2>Updates</h2>
<div class="group">
    <div class="row">
      <span>
        <b>AnymePlayr {update.current}</b>
        {#if updateNote}<small aria-live="polite">{updateNote}</small>{/if}
      </span>
      {#if !isIOS && available()}
        <button class="link" onclick={openUpdate}>Download page</button>
      {/if}
      <button class="link" disabled={update.checking} onclick={() => checkForUpdate()}>Check now</button>
    </div>
    {#if !isIOS}
      <label class="row">
        <span>
          <b>Include test versions</b>
          <small>Check now also finds versions with new features that aren't finished yet.</small>
        </span>
        <input type="checkbox" bind:checked={config.testVersions} />
      </label>
    {/if}
</div>
  </section>
  {#if isWindows}<HelpSettings />{/if}
  {/if}
  </div>
  </div>
{/if}
</main>

<style>
  main {
    position: fixed;
    inset: var(--safe-top) 0 0 0;
    overflow: auto;
    -webkit-overflow-scrolling: touch;
    padding: 0 max(16px, calc(50vw - 440px), var(--safe-right))
      calc(60px + var(--safe-bottom)) max(16px, calc(50vw - 440px), var(--safe-left));
    background: var(--bg);
    /* iOS system blue for controls: no orange in settings. */
    --control: #0a84ff;
  }
  /* Stays in place while the page scrolls. */
  header {
    position: sticky;
    top: 0;
    z-index: 2;
    display: flex;
    align-items: center;
    gap: 4px;
    margin: 0 -16px;
    padding: 6px 16px 6px 6px;
    background: var(--bg);
  }
  h1 { font-size: 24px; font-weight: 700; margin: 0; }
  h2 {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    font-size: 13px;
    font-weight: 500;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--text-dim);
    margin: 26px 16px 7px;
  }
  .pages.wide { display: grid; grid-template-columns: 190px minmax(0, 1fr); gap: 28px; align-items: start; }
  .wide nav { position: sticky; top: 64px; display: flex; flex-direction: column; gap: 2px; margin-top: 12px; }
  .wide nav .row { min-height: 40px; padding: 8px 14px; border-radius: 10px; }
  .wide nav .row:hover { background: color-mix(in srgb, var(--surface) 55%, transparent); }
  .wide nav .row[aria-current] { background: var(--surface); }
  .wide nav .row[aria-current] b { font-weight: 600; }
  .wide .detail > :global(section:first-child > h2) { margin-top: 12px; }
  nav.group { margin-top: 12px; }
  .next { color: var(--text-dim); font-size: 20px; line-height: 1; }
  /* A grouped card of rows, like iOS Settings. */
  .group {
    background: var(--surface);
    border-radius: 14px;
    padding: 0 16px;
    overflow: hidden;
  }
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    min-height: 48px;
    padding: 11px 0;
  }
  summary { list-style: none; cursor: pointer; }
  summary::-webkit-details-marker { display: none; }
  details:not([open]) > summary { border-bottom: 0 !important; }
  .arrow { flex: none; font-size: 22px; line-height: 1; color: var(--text-dim); transform: rotate(90deg); transition: transform 0.2s; }
  details[open] > summary .arrow { transform: rotate(-90deg); }
  .reset { align-self: flex-start; padding: 2px 0; }
  [hidden] { display: none !important; }
  .group > :not(:last-child), details > :not(:last-child) { border-bottom: 0.5px solid color-mix(in srgb, var(--text-dim) 30%, transparent); }
  .row > span:first-child { display: flex; flex-direction: column; gap: 3px; min-width: 0; flex: 1; }
  b { font-weight: 500; font-size: 15px; }
  small { color: var(--text-dim); font-size: 12.5px; font-weight: normal; line-height: 1.35; }
  .value { display: flex; align-items: center; gap: 8px; white-space: nowrap; flex: none; }
  .slider input { width: 180px; }
  /* Dark like a video frame, whatever the theme. */
  .sub-preview {
    display: flex;
    align-items: flex-end;
    justify-content: center;
    height: 96px;
    padding: 12px;
    background: linear-gradient(135deg, #2b3a4a, #1a1f26 60%, #3a2f2a);
    line-height: 1.3;
    text-align: center;
  }
  .sub-preview span { position: relative; padding: 1px 6px; border-radius: 2px; }
  .sub-preview.tall { height: 180px; container-type: size; }
  output { min-width: 56px; text-align: right; font-variant-numeric: tabular-nums; color: var(--text-dim); }
  input[type='range'] { accent-color: var(--control); }
  select { max-width: 50%; }
  input[type='number'] { width: 64px; text-align: right; }
  input[type='number'], input[type='text'], select {
    padding: 6px 10px;
    border-radius: 8px;
    background: var(--surface-2);
    color: inherit;
    border: 0;
    font: inherit;
  }
  /* Checkboxes drawn as iOS switches. */
  input[type='checkbox'] {
    appearance: none;
    -webkit-appearance: none;
    flex: none;
    position: relative;
    width: 51px;
    height: 31px;
    margin: 0;
    border-radius: 999px;
    background: color-mix(in srgb, var(--text-dim) 35%, transparent);
    transition: background 0.2s;
    cursor: pointer;
  }
  input[type='checkbox']::after {
    content: '';
    position: absolute;
    top: 2px;
    left: 2px;
    width: 27px;
    height: 27px;
    border-radius: 50%;
    background: #fff;
    box-shadow: 0 2px 4px rgba(0, 0, 0, 0.25);
    transition: transform 0.2s;
  }
  input[type='checkbox']:checked { background: #34c759; }
  input[type='checkbox']:checked::after { transform: translateX(20px); }
  input:disabled { opacity: 0.45; }
  .close {
    padding: 7px 18px;
    border-radius: 999px;
    background: var(--surface-2);
    color: var(--text);
    font-weight: 600;
  }
  .link { color: var(--control); font-size: 13px; text-transform: none; letter-spacing: 0; font-weight: 500; }
  .path { overflow-wrap: anywhere; }
  .nav { width: 100%; text-align: left; color: inherit; font: inherit; }
  .back { display: flex; align-items: center; justify-content: center; width: 44px; height: 44px; padding: 0; color: var(--text); }
  .bad, .note.bad { color: #ff453a; }
  .add, .save { display: flex; align-items: center; gap: 10px; }
  .save { align-items: flex-start; justify-content: space-between; margin-top: 8px; }
  .save .note { margin-top: 0; }
  .add input, textarea {
    width: 100%;
    min-width: 0;
    border: 0;
    border-radius: 12px;
    padding: 12px 14px;
    background: var(--surface);
    color: var(--text);
    font-family: inherit;
    font-size: 16px;
    text-align: left;
  }
  textarea { display: block; resize: vertical; font: 14px/1.5 ui-monospace, monospace; }
  .close:disabled { opacity: 0.45; }
  .note { color: var(--text-dim); font-size: 12.5px; margin: 8px 16px 0; }
  .presets { display: flex; gap: 2px; padding: 2px; border-radius: 9px; background: var(--surface-2); flex: none; }
  .presets button { padding: 6px 12px; border-radius: 7px; font-size: 13px; color: var(--text); }
  .presets button.on { background: var(--surface); font-weight: 600; box-shadow: 0 1px 3px rgba(0, 0, 0, 0.18); }
  /* A sample of the glass over a busy, colourful background. */
  .preview {
    display: flex;
    justify-content: center;
    margin: 4px 0 12px;
    padding: 28px;
    border-radius: 12px;
    background:
      radial-gradient(circle at 20% 30%, #ff9a5a 0 18%, transparent 19%),
      radial-gradient(circle at 75% 60%, #5ab0ff 0 22%, transparent 23%),
      radial-gradient(circle at 50% 90%, #f4f4f4 0 14%, transparent 15%),
      linear-gradient(120deg, #2a6b3a, #1d2b5e);
  }
  .group > .preview { border-bottom: 0 !important; }
  .swatch { padding: 12px 22px; border-radius: 20px; font-weight: 600; font-size: 14px; }

  /* Phones: sliders get their own line under the label. */
  @media (max-width: 600px) {
    .row:has(.slider), .row:has(.presets) { flex-direction: column; align-items: stretch; gap: 10px; }
    .slider { width: 100%; }
    .slider input { flex: 1; width: auto; }
    .presets { align-self: stretch; }
    .presets button { flex: 1; }
  }
</style>
