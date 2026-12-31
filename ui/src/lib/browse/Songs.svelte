<script lang="ts">
  // Downloaded songs and the user's playlists.
  import { downloads as api, type DownloadItem } from '../bridge'
  import Icon from '../player/Icon.svelte'
  import Cover from './Cover.svelte'
  import { downloads, isActive, isReady, size, songByKey, songCount } from './downloaded.svelte'
  import { music, playSongs } from './music.svelte'
  import { createPlaylist, deletePlaylist, playlists, renamePlaylist, swapInPlaylist, toggleInPlaylist } from './playlists.svelte'

  let { onClose, onOpenPage }: { onClose: () => void; onOpenPage: (url: string) => void } = $props()

  let openId = $state<string | null>(null)
  const list = $derived(playlists.list.find((p) => p.id === openId))
  const all = $derived(
    downloads.list
      .filter((d) => d.song)
      .sort((a, b) => a.song!.title.localeCompare(b.song!.title) || a.song!.artist.localeCompare(b.song!.artist)),
  )
  const inList = (keys: string[]) => keys.map(songByKey).filter((d) => d !== undefined)
  const shown = $derived(list ? inList(list.songs) : all)
  const ready = $derived(shown.filter(isReady))
  const bytes = $derived(shown.reduce((n, d) => n + d.bytes, 0))
  const playingKey = $derived(music.queue[music.at])

  /** Choosing songs for the open playlist. */
  let adding = $state(false)
  /** The song whose menu is open, and whether it shows the playlists. */
  let menu = $state<DownloadItem | null>(null)
  let choosing = $state(false)
  /** A name being typed: for a new playlist (with this song), or the open one. */
  let naming = $state<{ rename: boolean; song?: string } | null>(null)
  let name = $state('')
  /** What was asked to be deleted once: that needs a second tap. */
  let confirming = $state<'song' | 'list' | null>(null)
  let error = $state('')

  function back() {
    if (naming) naming = null
    else if (menu) closeMenu()
    else if (adding) adding = false
    else if (openId) openId = null
    else onClose()
  }
  function closeMenu() {
    menu = null
    choosing = false
    confirming = null
  }
  function askName(rename: boolean, song?: string) {
    closeMenu()
    name = rename ? (list?.name ?? '') : ''
    naming = { rename, song }
  }
  function saveName(e: SubmitEvent) {
    e.preventDefault()
    if (!naming || !name.trim()) return
    if (naming.rename && openId) renamePlaylist(openId, name)
    else {
      const id = createPlaylist(name, naming.song ? [naming.song] : [])
      if (!naming.song) openId = id
    }
    naming = null
  }
  async function act(p: Promise<void>) {
    closeMenu()
    error = ''
    try {
      await p
    } catch (e) {
      error = String(e)
    }
  }
  function move(d: DownloadItem, by: 1 | -1) {
    const other = shown[shown.indexOf(d) + by]
    if (list && other) swapInPlaylist(list.id, d.key, other.key)
  }
  function line(d: DownloadItem): string {
    if (d.missing) return 'The file was moved or deleted'
    const pct = `${Math.floor(d.progress * 100)}%`
    if (d.status === 'downloading') return `Downloading · ${pct}`
    if (d.status === 'queued') return 'Waiting'
    if (d.status === 'paused') return `Paused · ${pct}`
    if (d.status === 'failed') return d.error ?? 'Stopped'
    return d.song!.artist
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && !music.open && back()} />

<main class="page">
  <header>
    <div class="heading">
      <button class="up" onclick={back}><Icon name="chevronLeft" size={15} /> {adding ? list?.name : list ? 'Songs' : 'Back'}</button>
      <h1>{adding ? 'Add songs' : (list?.name ?? 'Songs')}</h1>
      {#if !adding}<p class="total">{songCount(shown.length)}{shown.length ? ` · ${size(bytes)}` : ''}</p>{/if}
    </div>
    {#if adding}<button class="close" onclick={() => (adding = false)}>Done</button>{/if}
  </header>
  {#if error}<p class="error">{error}</p>{/if}

  {#if adding && list}
    <ul>
      {#each all as d (d.id)}
        <li>
          <button class="main" aria-pressed={list.songs.includes(d.key)} onclick={() => toggleInPlaylist(list.id, d.key)}>
            <Cover src={d.song!.cover} />
            <span class="text"><span class="name">{d.song!.title}</span><span class="meta">{d.song!.artist}</span></span>
            <span class="icon">{#if list.songs.includes(d.key)}<Icon name="downloaded" size={21} />{:else}<span class="ring"></span>{/if}</span>
          </button>
        </li>
      {/each}
    </ul>
  {:else}
    {#if ready.length}
      <div class="actions">
        <button onclick={() => playSongs(ready)}><Icon name="play" size={15} /> Play</button>
        <button onclick={() => playSongs(ready, 0, true)}><Icon name="shuffle" size={17} /> Shuffle</button>
      </div>
    {/if}
    {#if list}
      <div class="links">
        <button onclick={() => (adding = true)}>Add songs</button>
        <button onclick={() => askName(true)}>Rename</button>
        <button
          class={{ delete: confirming === 'list' }}
          onclick={() => {
            if (confirming !== 'list') {
              confirming = 'list'
              setTimeout(() => confirming === 'list' && (confirming = null), 4000)
              return
            }
            confirming = null
            const id = list.id
            openId = null
            deletePlaylist(id)
          }}>{confirming === 'list' ? 'Tap again to delete' : 'Delete playlist'}</button
        >
      </div>
    {:else}
      <h2>Playlists</h2>
      <ul>
        {#each playlists.list as p (p.id)}
          <li>
            <button class="main" onclick={() => (openId = p.id)}>
              <span class="text"><span class="name">{p.name}</span></span>
              <span class="meta">{songCount(inList(p.songs).length)}</span>
              <span class="arrow"><Icon name="chevronLeft" size={14} /></span>
            </button>
          </li>
        {/each}
        <li><button class="main new" onclick={() => askName(false)}>New playlist</button></li>
      </ul>
      <h2>All songs</h2>
    {/if}

    {#if shown.length}
      <ul>
        {#each shown as d (d.id)}
          <li>
            <button class="main" disabled={!isReady(d)} onclick={() => playSongs(ready, ready.indexOf(d))}>
              <Cover src={d.song!.cover} />
              <span class="text">
                <span class={['name', { now: d.key === playingKey }]}>{d.song!.title}</span>
                {#if line(d)}<span class={['meta', { bad: d.status === 'failed' || d.missing }]}>{line(d)}</span>{/if}
              </span>
            </button>
            <button class="icon" aria-label="More for {d.song!.title}" onclick={() => (menu = d)}><Icon name="more" size={20} /></button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="empty">
        {list ? 'No songs in this playlist yet.' : 'No songs yet. When a page has audio files, a note appears in the top bar to download them.'}
      </p>
    {/if}
  {/if}
</main>

{#if menu || naming}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="ask" onclick={(e) => e.target === e.currentTarget && back()}>
    {#if naming}
      <form class="box" onsubmit={saveName}>
        <b>{naming.rename ? 'Rename playlist' : 'New playlist'}</b>
        <!-- svelte-ignore a11y_autofocus -->
        <input bind:value={name} placeholder="Name" maxlength="80" autofocus autocomplete="off" />
        <button class="strong" disabled={!name.trim()}>Save</button>
        <button type="button" onclick={() => (naming = null)}>Cancel</button>
      </form>
    {:else if menu}
      {const d = $derived(menu)}
      <div class="box" role="dialog" aria-label={d.song!.title}>
        <b>{d.song!.title}</b>
        {#if choosing}
          {#each playlists.list as p (p.id)}
            <button onclick={() => toggleInPlaylist(p.id, d.key)}>{p.name}{p.songs.includes(d.key) ? ' ✓' : ''}</button>
          {/each}
          <button onclick={() => askName(false, d.key)}>New playlist</button>
          <button class="strong" onclick={closeMenu}>Done</button>
        {:else}
          <button onclick={() => (choosing = true)}>Add to playlist</button>
          {#if list}
            {#if shown[0]?.id !== d.id}<button onclick={() => move(d, -1)}>Move up</button>{/if}
            {#if shown.at(-1)?.id !== d.id}<button onclick={() => move(d, 1)}>Move down</button>{/if}
            <button onclick={() => (toggleInPlaylist(list.id, d.key), closeMenu())}>Remove from playlist</button>
          {/if}
          {#if isActive(d)}
            <button onclick={() => act(api.pause(d.id))}>Pause the download</button>
          {:else if d.status === 'paused' || d.status === 'failed'}
            <button onclick={() => act(api.resume(d.id))}>Continue the download</button>
          {/if}
          {#if d.pageUrl}<button onclick={() => (closeMenu(), onOpenPage(d.pageUrl))}>Open its page</button>{/if}
          <button class="delete" onclick={() => (confirming === 'song' ? act(api.remove(d.id)) : (confirming = 'song'))}
            >{confirming === 'song' ? 'Tap again to delete' : 'Delete the song'}</button
          >
          <button class="strong" onclick={closeMenu}>Cancel</button>
        {/if}
      </div>
    {/if}
  </div>
{/if}

<style>
  .now { color: #0a84ff; }
  .new { color: #0a84ff; font-size: 15px; }
  .actions { display: flex; gap: 10px; margin-top: 18px; }
  .actions button {
    flex: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    height: 44px;
    border-radius: 14px;
    background: var(--surface-2);
    font-size: 15px;
    font-weight: 600;
  }
  .actions button:active, .links button:active { opacity: 0.6; }
  .links { display: flex; flex-wrap: wrap; gap: 4px 22px; margin-top: 10px; }
  .links button { padding: 8px 0; font-size: 14px; color: #0a84ff; }
  .links .delete, .box .delete { color: #ff453a; }
  .ring { width: 18px; height: 18px; border-radius: 50%; border: 1.6px solid var(--text-dim); }
  .ask { position: fixed; inset: 0; z-index: 11; display: grid; place-items: center; background: rgba(0, 0, 0, 0.45); }
  .box {
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: min(320px, calc(100vw - 48px));
    max-height: calc(100vh - 120px - var(--safe-top) - var(--safe-bottom));
    overflow: auto;
    padding: 18px;
    border-radius: 24px;
    background: var(--surface);
    text-align: center;
  }
  .box b { margin-bottom: 6px; font-size: 15px; overflow-wrap: anywhere; }
  .box button { flex: none; padding: 11px; border-radius: 999px; background: var(--surface-2); font-size: 15px; }
  .box button:disabled { opacity: 0.4; }
  .box .strong { font-weight: 600; }
  .box input {
    height: 42px;
    padding: 0 14px;
    border: 0;
    border-radius: 12px;
    background: var(--surface-2);
    color: var(--text);
    font: inherit;
    font-size: 16px;
    outline: none;
    user-select: text;
    -webkit-user-select: text;
  }
</style>
