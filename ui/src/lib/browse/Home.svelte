<script lang="ts">
  import Icon from '../player/Icon.svelte'
  import { bookmarks, hostOf, removeBookmark } from './bookmarks.svelte'
  import { downloads, episodes, size, songCount } from './downloaded.svelte'
  import { isIOS, config } from '../player/config.svelte'
  import { closeNotice, notice } from '../update.svelte'
  import { forget, isFinished, watching, type Watched } from './history.svelte'

  let {
    onOpen,
    onResume,
    onDownloads,
    onRemote,
    last = null,
  }: {
    onOpen: (url: string) => void
    onResume: (w: Watched) => void
    onDownloads: () => void
    onRemote: () => void
    last?: { url: string; title: string } | null
  } = $props()

  const newer = $derived(isIOS ? notice() : null)

  const downloadLine = $derived.by(() => {
    const active = downloads.list.filter((d) => d.status === 'downloading' || d.status === 'queued')
    const songs = downloads.list.filter((d) => d.song).length
    const videos = downloads.list.length - songs
    if (active.length) return `Downloading ${active.length} · ${Math.floor(active[0].progress * 100)}%`
    const bytes = size(downloads.list.reduce((b, d) => b + d.bytes, 0))
    return [videos && episodes(videos), songs && songCount(songs), bytes].filter(Boolean).join(' · ')
  })

  /** Shows listed before "Show all". */
  const FEW = 4
  let showAll = $state(false)
  const shown = $derived(showAll ? watching.list : watching.list.slice(0, FEW))

  function episodeLine(w: Watched): string {
    if (w.number == null) return w.name ?? ''
    return `Episode ${w.number}${w.name ? ` · ${w.name}` : ''}`
  }

  function status(w: Watched): string {
    if (isFinished(w)) return w.nextUrl ? `Up next${w.number != null ? `: Episode ${w.number + 1}` : ''}` : 'Watched'
    const left = Math.max(1, Math.round((w.duration - w.position) / 60))
    return `${left} min left`
  }
</script>

<main>
  <h1>AnymePlayr</h1>
  <p class="tag">Open a site. Watch its videos in your own player.</p>

  {#if newer}
    <div class="update">
      <div class="card note" role="status">
        <span class="show">AnymePlayr {newer.version} is available</span>
        {#if newer.notes}<span class="notes">{newer.notes}</span>{/if}
      </div>
      <button class="remove" aria-label="Close" onclick={closeNotice}>✕</button>
    </div>
  {/if}

  {#if downloads.list.length}
    <button class="downloads" onclick={onDownloads}>
      <Icon name="download" size={20} />
      <span class="name">Downloads</span>
      <span class="host">{downloadLine}</span>
    </button>
  {/if}

  {#if isIOS}
    <button class="downloads" onclick={onRemote}>
      <Icon name="remote" size={20} />
      <span class="name">Remote</span>
      <span class="host">For AnymePlayr on your computer</span>
    </button>
  {/if}

  {#if watching.list.length}
    <div class="head">
      <h2>Continue watching</h2>
      {#if watching.list.length > FEW}
        <button class="all" onclick={() => (showAll = !showAll)}>{showAll ? 'Show less' : 'Show all'}</button>
      {/if}
    </div>
    <ul class="watching">
      {#each shown as w (w.key)}
        <li>
          <button class="card" onclick={() => onResume(w)}>
            <span class="show">{w.show}</span>
            {#if episodeLine(w)}<span class="ep">{episodeLine(w)}</span>{/if}
            <span class="meta">{hostOf(w.pageUrl)} · {status(w)}</span>
            <span class="progress"
              ><span style:width="{isFinished(w) ? 100 : Math.min(100, (w.position / w.duration) * 100)}%"></span></span
            >
          </button>
          <button class="remove" title="Remove from Continue watching" aria-label="Remove" onclick={() => forget(w.key)}
            >✕</button
          >
        </li>
      {/each}
    </ul>
  {:else if last}
    <h2>Continue</h2>
    <button class="continue" onclick={() => onOpen(last.url)}>
      <span class="name">{last.title || hostOf(last.url)}</span>
      <span class="host">{last.url}</span>
    </button>
  {/if}

  {#if bookmarks.list.length}
    <h2>My sites</h2>
    <ul>
      {#each bookmarks.list as b (b.url)}
        <li>
          <button class="tile" onclick={() => onOpen(b.url)}>
            <span class="icon">{hostOf(b.url).charAt(0).toUpperCase()}</span>
            <span class="name">{b.title}</span>
            <span class="host">{hostOf(b.url)}</span>
          </button>
          <button class="remove" title="Remove" onclick={() => removeBookmark(b.url)}>✕</button>
        </li>
      {/each}
    </ul>
  {:else}
    <p class="empty">Type a site in the address bar above. Press ☆ to add it here.</p>
  {/if}
</main>

<style>
  main {
    flex: 1;
    overflow: auto;
    padding: 56px 40px;
    max-width: 900px;
    width: 100%;
    margin: 0 auto;
  }
  h1 { margin: 0; font-size: 40px; letter-spacing: -0.02em; }
  .tag { margin: 6px 0 40px; color: var(--text-dim); }
  h2 {
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--text-dim);
  }
  ul {
    list-style: none;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
    gap: 12px;
  }
  li { position: relative; }
  .continue {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 4px;
    width: 100%;
    margin-bottom: 28px;
    padding: 14px 16px;
    border-radius: var(--radius);
    background: var(--surface);
    text-align: left;
  }
  .downloads {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    margin-bottom: 28px;
    padding: 14px 16px;
    border-radius: var(--radius);
    background: var(--surface);
  }
  .downloads:has(+ .downloads) { margin-bottom: 10px; }
  .downloads:active { opacity: 0.7; }
  .downloads .host { margin-left: auto; font-variant-numeric: tabular-nums; }
  .continue:hover { background: var(--surface-2); }
  .continue .host { max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tile {
    width: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 18px 10px;
    border-radius: var(--radius);
    background: var(--surface);
  }
  .tile:hover { background: var(--surface-2); }
  .icon {
    width: 44px;
    height: 44px;
    display: grid;
    place-items: center;
    border-radius: 12px;
    background: var(--accent);
    color: #fff;
    font-size: 20px;
    font-weight: 600;
  }
  .name { font-weight: 500; max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .host { font-size: 12px; color: var(--text-dim); }
  .remove {
    position: absolute;
    top: 6px;
    right: 6px;
    width: 22px;
    height: 22px;
    border-radius: 11px;
    font-size: 11px;
    color: var(--text-dim);
    opacity: 0;
  }
  li:hover .remove { opacity: 1; }
  .remove:hover { background: var(--surface-2); color: var(--text); }
  .empty { color: var(--text-dim); }

  /* Continue watching: newest at the top */
  .head { display: flex; align-items: center; justify-content: space-between; min-height: 30px; margin-bottom: 6px; }
  .head h2 { margin: 0; }
  .head + ul { margin-top: 0; }
  .all { padding: 6px 0 6px 12px; font-size: 13px; color: #0a84ff; }
  .watching {
    grid-template-columns: minmax(0, 1fr);
    gap: 10px;
    margin-bottom: 28px;
  }
  .card {
    width: 100%;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 3px;
    padding: 14px 16px 16px;
    border-radius: var(--radius);
    background: var(--surface);
    text-align: left;
    -webkit-tap-highlight-color: transparent;
  }
  .card:active { opacity: 0.7; }
  @media (hover: hover) {
    .card:hover { background: var(--surface-2); }
  }
  .card > span:not(.progress) { max-width: calc(100% - 18px); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .update { position: relative; margin-bottom: 16px; }
  .card.note { opacity: 1; background: var(--surface); padding-bottom: 14px; }
  .card > .notes { font-size: 13px; white-space: normal; }
  .show { font-weight: 600; font-size: 15px; }
  .ep { font-size: 13px; }
  .meta { font-size: 12px; color: var(--text-dim); }
  .progress {
    width: 100%;
    height: 4px;
    margin-top: 8px;
    border-radius: 2px;
    background: var(--surface-2);
    overflow: hidden;
  }
  .progress > span { display: block; height: 100%; border-radius: 2px; background: #0a84ff; }
  /* No hover on touch screens: keep the remove button visible, but quiet. */
  @media (hover: none) {
    .remove { opacity: 0.6; }
  }
  @media (max-width: 560px) {
    main { padding: 28px 16px calc(28px + var(--safe-bottom)); }
    .tag { margin-bottom: 28px; }
  }
  @media (orientation: landscape) and (max-height: 600px) {
    main { padding-left: max(24px, var(--safe-left)); padding-right: max(24px, var(--safe-right)); }
  }
</style>
