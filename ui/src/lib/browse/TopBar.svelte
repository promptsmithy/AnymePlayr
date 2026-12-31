<script lang="ts">
  import Icon from '../player/Icon.svelte'
  import { isBookmarked, toggleBookmark } from './bookmarks.svelte'
  import { devLog, layoutBridge } from '../bridge'
  import { config } from '../player/config.svelte'
  import { sleep, sleepLabel } from '../sleep.svelte'
  import { forgetSite, suggest, type Suggestion } from './sites.svelte'

  let {
    url,
    title,
    loading,
    onSubmit,
    onBack,
    onForward,
    onReload,
    onHome,
    streamCount,
    canResume = false,
    newestId = 0,
    songCount = 0,
    onSongs,
    onPlay,
    onSettings,
    onSuggesting,
  }: {
    url: string
    title: string
    loading: boolean
    onSubmit: (input: string) => void
    onBack: () => void
    onForward: () => void
    onReload: () => void
    onHome: () => void
    streamCount: number
    canResume?: boolean
    /** Changes when a new video is found, to draw attention to the button. */
    newestId?: number
    /** Audio files on the page. */
    songCount?: number
    onSongs: () => void
    onPlay: () => void
    onSettings: () => void
    /** The suggestion list opened or closed (iOS / desktop: the site view
     *  lies over the app, so it has to make room). */
    onSuggesting?: (open: boolean) => void
  } = $props()

  let input = $state('')
  let editing = $state(false)
  let field: HTMLInputElement

  // Phones: little room, so show only the site's name (like Safari) and
  // give the whole bar to the address while typing.
  const phoneQuery = matchMedia('(max-width: 560px)')
  let narrow = $state(phoneQuery.matches)
  $effect(() => {
    const on = () => (narrow = phoneQuery.matches)
    phoneQuery.addEventListener('change', on)
    return () => phoneQuery.removeEventListener('change', on)
  })

  function hostOf(u: string): string {
    try {
      return new URL(u).hostname.replace(/^www\./, '')
    } catch {
      return u
    }
  }

  // Show the current URL unless the user is typing.
  $effect(() => {
    if (!editing) input = narrow && url.startsWith('http') ? hostOf(url) : url
  })

  const hasPage = $derived(url.startsWith('http'))
  const starred = $derived(hasPage && isBookmarked(url))

  // Suggestions: recent sites while the field still holds the current
  // address, matching sites once the user types.
  let typed = $state(false)
  let picked = $state(-1)
  const suggestions = $derived.by((): Suggestion[] => {
    if (!editing) return []
    const list = suggest(typed ? input : '', 6, config.siteHistory)
    const here = hasPage ? hostOf(url) : ''
    return list.filter((s) => s.host !== here || typed)
  })
  const suggesting = $derived(suggestions.length > 0)
  let told = false
  $effect(() => {
    const open = suggesting
    if (open === told) return
    told = open
    onSuggesting?.(open)
  })
  $effect(() => {
    void suggestions
    picked = -1
  })

  function go(target: string) {
    editing = false
    typed = false
    field.blur()
    onSubmit(target)
  }

  function submit(e: SubmitEvent) {
    e.preventDefault()
    const s = suggestions[picked]
    if (s) return go(s.url)
    if (!input.trim()) return
    go(input)
  }

  function keydown(e: KeyboardEvent) {
    if (e.key === 'Escape') field.blur()
    else if (e.key === 'ArrowDown' && suggestions.length) {
      e.preventDefault()
      picked = (picked + 1) % suggestions.length
    } else if (e.key === 'ArrowUp' && suggestions.length) {
      e.preventDefault()
      picked = picked <= 0 ? suggestions.length - 1 : picked - 1
    }
  }

  export function focusAddress() {
    field.focus()
    field.select()
  }

  /** Size of the bar's icons. */
  const ICON = 23

  // Tell Rust where the bar ends, so the site view starts right below it
  // (on iPhone the bar also covers the status bar / notch).
  let header = $state<HTMLElement>()
  $effect(() => {
    if (!header) return
    let last = -1
    const report = () => {
      if (!header?.isConnected) return // gone: the player is open
      const top = Math.round(header.getBoundingClientRect().bottom)
      if (top !== last) {
        last = top
        layoutBridge.setSiteTop(top).catch((e) => devLog(`set_site_top: ${e}`))
      }
    }
    const ro = new ResizeObserver(report)
    // The notch is padding, and iOS may report it late (app start).
    ro.observe(header, { box: 'border-box' })
    window.addEventListener('orientationchange', report)
    return () => {
      ro.disconnect()
      window.removeEventListener('orientationchange', report)
    }
  })
</script>

<header bind:this={header} class={{ editing }}>
  <nav>
    <button title="Back" aria-label="Back" onclick={onBack} disabled={!hasPage}><Icon name="arrowLeft" size={ICON} /></button>
    <button class="fwd" title="Forward" aria-label="Forward" onclick={onForward} disabled={!hasPage}><Icon name="arrowRight" size={ICON} /></button>
    <button title="Reload" aria-label="Reload" onclick={onReload} disabled={!hasPage}><Icon name={loading ? 'close' : 'reload'} size={ICON} /></button>
    <button title="Home" aria-label="Home" onclick={onHome}><Icon name="home" size={ICON} /></button>
  </nav>

  <form onsubmit={submit}>
    <input
      bind:this={field}
      autocorrect="off"
      inputmode="url"
      enterkeyhint="go"
      bind:value={input}
      oninput={() => (typed = true)}
      onfocus={() => {
        editing = true
        typed = false
        input = url
        // Select after the full URL is in the field.
        requestAnimationFrame(() => field.select())
      }}
      onblur={() => {
        editing = false
        typed = false
      }}
      onkeydown={keydown}
      placeholder="Type a website, e.g. example.com"
      spellcheck="false"
      autocapitalize="off"
      autocomplete="off"
    />
    {#if loading}<span class="bar"></span>{/if}
    {#if suggesting}
      <!-- pointerdown would blur the field before the click lands. -->
      <ul class="suggest" role="listbox" aria-label="Suggestions" onpointerdown={(e) => e.preventDefault()}>
        {#each suggestions as s, i (s.url)}
          <li role="option" aria-selected={i === picked} class={{ picked: i === picked }}>
            <button type="button" class="pick" onclick={() => go(s.url)}>
              <span class="host">{s.host}</span>
              {#if s.title && s.title.toLowerCase() !== s.host}<span class="name">{s.title}</span>{/if}
            </button>
            {#if s.starred}
              <span class="mark" title="In My sites">★</span>
            {:else}
              <button type="button" class="forget" title="Remove from history" aria-label="Remove {s.host}" onclick={() => forgetSite(s.host)}
                >✕</button
              >
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </form>
  <!-- Phones: leaves the address bar without going anywhere. -->
  <button class="cancel" type="button" onpointerdown={(e) => e.preventDefault()} onclick={() => field.blur()}
    >Cancel</button
  >

  <button
    class={['star', 'side', { on: starred }]}
    title={starred ? 'Remove from My sites' : 'Add to My sites'}
    disabled={!hasPage}
    aria-label={starred ? 'Remove from My sites' : 'Add to My sites'}
    onclick={() => toggleBookmark(url, title)}><Icon name={starred ? 'starred' : 'star'} size={ICON} /></button
  >
  {#if streamCount > 0}
    {#key newestId}
      <button
        class="streams glass side"
        title="Play this page's video in AnymePlayr's player"
        aria-label="Play in AnymePlayr"
        onclick={onPlay}
        ><Icon name="play" size={15} /><span class="long">{canResume ? 'Resume in AnymePlayr' : 'Watch in AnymePlayr'}</span
        >{#if streamCount > 1}<span class="count">{streamCount}</span>{/if}</button
      >
    {/key}
  {/if}
  {#if songCount > 0}
    <button class="side" title="Songs on this page" aria-label="Songs on this page" onclick={onSongs}><Icon name="note" size={ICON} /></button>
  {/if}
  {#if sleep.until}
    <button class="side" title="Sleep timer: {sleepLabel()}" aria-label="Sleep timer: {sleepLabel()}" onclick={onSettings}><Icon name="moon" size={ICON} /></button>
  {/if}
  <button class="side" title="Settings" aria-label="Settings" onclick={onSettings}><Icon name="gear" size={ICON} /></button>
</header>

<style>
  header {
    height: var(--topbar-total);
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: var(--safe-top) max(10px, var(--safe-right)) 0
      max(10px, var(--safe-left));
    background: var(--surface);
    border-bottom: 1px solid var(--surface-2);
  }
  nav { display: flex; gap: 2px; }
  button {
    flex: none;
    width: 40px;
    height: 44px;
    padding: 0;
    border-radius: 8px;
    font-size: 16px;
    color: var(--text-dim);
    -webkit-tap-highlight-color: transparent;
  }
  button:not(.streams) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    line-height: 1;
  }
  button:not(.streams) { background: none; border: 0; }
  /* Plain icons: no box behind them, only a colour change. */
  @media (hover: hover) {
    button:not(.streams):hover:not(:disabled) { color: var(--text); }
  }
  button:not(.streams):active:not(:disabled) { opacity: 0.5; }
  button:disabled { opacity: 0.35; cursor: default; }
  .star.on { color: var(--accent); }
  .streams {
    width: auto;
    height: 32px;
    padding: 0 14px;
    font-size: 13px;
    font-weight: 600;
    color: var(--text);
    border-radius: 999px;
    animation: pop 0.25s ease-out;
    transition: transform 0.18s ease;
  }
  .streams:hover:not(:disabled) { background: var(--glass-fill-hover); transform: scale(1.03); }
  .streams:active:not(:disabled) { transform: scale(0.97); }
  .streams { display: inline-flex; align-items: center; gap: 6px; }
  .streams .count { font-size: 11px; font-weight: 700; opacity: 0.75; }
  /* Narrow screens (phones): keep room for the address bar. */
  @media (max-width: 560px) {
    /* Just the play icon (and how many videos) on phones. */
    .streams .long { display: none; }
    .streams { padding: 0 11px; gap: 3px; }
  }
  @keyframes pop { from { transform: scale(0.6); opacity: 0; } }
  form { flex: 1; position: relative; }
  input {
    width: 100%;
    height: 34px;
    padding: 0 14px;
    border-radius: 17px;
    border: 1px solid transparent;
    background: var(--surface-2);
    color: var(--text);
    font: inherit;
    outline: none;
    user-select: text;
    -webkit-user-select: text;
  }
  input:focus { border-color: #0a84ff; }
  button.cancel { display: none; }
  @media (max-width: 560px) {
    header { gap: 3px; padding-left: 5px; padding-right: 5px; }
    nav { gap: 0; }
    button:not(.streams) { width: 37px; }
    /* Swipe from the right edge goes forward, as in Safari. */
    button.fwd { display: none; }
    input { text-align: center; padding: 0 10px; }
    input:focus { text-align: left; }
    /* Typing: the address takes the whole bar. */
    header.editing nav,
    header.editing :global(.side) { display: none; }
    header.editing button.cancel {
      display: inline-flex;
      width: auto;
      padding: 0 4px;
      color: #0a84ff;
      font-size: 15px;
    }
  }
  .bar {
    position: absolute;
    left: 14px;
    right: 14px;
    bottom: 0;
    height: 2px;
    background: var(--accent);
    animation: pulse 1s ease-in-out infinite;
  }
  @keyframes pulse { 50% { opacity: 0.3; } }
  .suggest {
    position: absolute;
    top: calc(100% + 8px);
    left: 0;
    right: 0;
    z-index: 20;
    margin: 0;
    padding: 6px;
    list-style: none;
    background: var(--surface);
    border: 1px solid var(--surface-2);
    border-radius: 14px;
    box-shadow: 0 10px 30px rgba(0, 0, 0, 0.25);
  }
  .suggest li {
    display: flex;
    align-items: center;
    border-radius: 10px;
  }
  .suggest li.picked { background: var(--surface-2); }
  .suggest button.pick {
    flex: 1;
    min-width: 0;
    width: auto;
    height: auto;
    padding: 10px 10px;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    text-align: left;
  }
  .suggest .host { font-size: 15px; color: var(--text); }
  .suggest .name {
    max-width: 100%;
    font-size: 12px;
    color: var(--text-dim);
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .suggest .mark,
  .suggest button.forget {
    flex: none;
    width: 36px;
    height: 36px;
    font-size: 13px;
    color: var(--text-dim);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
</style>
