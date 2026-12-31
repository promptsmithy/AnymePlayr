<script lang="ts">
  import { downloads as api, type DownloadItem } from '../bridge'
  import Icon from '../player/Icon.svelte'
  import { downloads, episodeName, episodes, folders, isActive, isReady, size, songCount } from './downloaded.svelte'

  let {
    onPlay,
    onOpenPage,
    onSongs,
    onClose,
  }: {
    onPlay: (d: DownloadItem) => void
    /** Open the episode's page on its site. */
    onOpenPage: (url: string) => void
    onSongs: () => void
    onClose: () => void
  } = $props()

  const shows = $derived(folders(downloads.list))
  /** The open folder; back to all of them once it's empty. */
  const folder = $derived(shows.find((f) => f.key === downloads.open))
  const songs = $derived(downloads.list.filter((d) => d.song))
  const videos = $derived(downloads.list.length - songs.length)
  const total = $derived(downloads.list.reduce((n, d) => n + d.bytes, 0))
  /** The download whose delete button was pressed once. */
  let confirming = $state<number | null>(null)
  let error = $state('')

  async function act(p: Promise<void>) {
    error = ''
    try {
      await p
    } catch (e) {
      error = String(e)
    }
  }
  function remove(d: DownloadItem) {
    if (confirming !== d.id) {
      confirming = d.id
      setTimeout(() => confirming === d.id && (confirming = null), 4000)
      return
    }
    confirming = null
    act(api.remove(d.id))
  }
  function back() {
    if (folder) downloads.open = null
    else onClose()
  }
  function status(d: DownloadItem): string {
    if (d.missing) return 'The file was moved or deleted'
    const pct = `${Math.floor(d.progress * 100)}%`
    switch (d.status) {
      case 'done':
        return size(d.bytes)
      case 'downloading':
        return `Downloading · ${pct} · ${size(d.bytes)}`
      case 'queued':
        return 'Waiting'
      case 'paused':
        return `Paused · ${pct}`
      case 'failed':
        return d.error ?? 'Stopped'
    }
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && back()} />

<main>
  <header>
    <div class="heading">
      {#if folder}
        <button class="up" onclick={back}><Icon name="chevronLeft" size={15} /> Downloads</button>
        <h1>{folder.show}</h1>
        <p class="total">{episodes(folder.items.length)} · {size(folder.bytes)}</p>
      {:else}
        <h1>Downloads</h1>
        {#if downloads.list.length}
          <p class="total">{[videos && episodes(videos), songs.length && songCount(songs.length), size(total)].filter(Boolean).join(' · ')}</p>
        {/if}
      {/if}
    </div>
    <button class="close" onclick={onClose}>Done</button>
  </header>
  {#if error}<p class="error">{error}</p>{/if}

  {#if folder}
    <ul>
      {#each folder.items as d (d.id)}
        <li>
          <button class="main" disabled={!isReady(d)} onclick={() => onPlay(d)}>
            <span class="name">{episodeName(d)}</span>
            <span class={['meta', { bad: d.status === 'failed' || d.missing }]}>{d.height ? `${d.height}p · ` : ''}{status(d)}</span>
            {#if !['done'].includes(d.status)}
              <span class="progress"><span style:width="{d.progress * 100}%"></span></span>
            {/if}
          </button>
          {#if d.missing || d.status === 'failed'}
            <button class="text" onclick={() => onOpenPage(d.pageUrl)}>Open page</button>
          {/if}
          {#if d.status === 'downloading' || d.status === 'queued'}
            <button class="icon" title="Pause" aria-label="Pause" onclick={() => act(api.pause(d.id))}><Icon name="pause" size={18} /></button>
          {:else if d.status === 'paused' || d.status === 'failed'}
            <button class="icon" title="Continue" aria-label="Continue" onclick={() => act(api.resume(d.id))}><Icon name="download" size={19} /></button>
          {/if}
          {#if confirming === d.id}
            <button class="text delete" onclick={() => remove(d)}>Delete</button>
          {:else}
            <button class="icon" title="Delete" aria-label="Delete" onclick={() => remove(d)}><Icon name="trash" size={18} /></button>
          {/if}
        </li>
      {/each}
    </ul>
  {:else if downloads.list.length}
    <ul>
      {#if songs.length}
        <li>
          <button class="show" onclick={onSongs}>
            <Icon name="note" size={19} />
            <span class="name">Songs</span>
            <span class="meta">{songs.some(isActive) ? 'Downloading' : songs.length}</span>
            <span class="arrow"><Icon name="chevronLeft" size={14} /></span>
          </button>
        </li>
      {/if}
      {#each shows as f (f.key)}
        <li>
          <button class="show" onclick={() => (downloads.open = f.key)}>
            <span class="name">{f.show}</span>
            {#if f.items.some(isActive)}<span class="meta">Downloading</span>{/if}
            <span class="arrow"><Icon name="chevronLeft" size={14} /></span>
          </button>
        </li>
      {/each}
    </ul>
  {:else}
    <p class="empty">Nothing here yet. Open an episode in AnymePlayr's player and press the download button. When a page has audio files, a note appears in the top bar.</p>
  {/if}
</main>

<style>
  main {
    position: fixed;
    inset: var(--topbar-total) 0 0 0;
    overflow: auto;
    padding: 20px max(16px, calc(50vw - 360px), var(--safe-right))
      calc(90px + var(--safe-bottom)) max(16px, calc(50vw - 360px), var(--safe-left));
    background: var(--bg);
  }
  header { display: flex; align-items: center; justify-content: space-between; }
  h1 { font-size: 28px; font-weight: 700; margin: 0; }
  .total { margin: 2px 0 0; font-size: 13px; color: var(--text-dim); }
  .close { padding: 7px 18px; border-radius: 999px; background: var(--surface-2); color: var(--text); font-weight: 600; }
  .heading { min-width: 0; }
  .up { display: inline-flex; align-items: center; gap: 4px; margin: 0 0 6px -4px; padding: 6px 8px 6px 0; font-size: 15px; color: #0a84ff; }
  .show { flex: 1; min-width: 0; display: flex; align-items: center; gap: 10px; min-height: 52px; padding: 0 8px 0 0; text-align: left; }
  .show:active { opacity: 0.6; }
  .show .name { flex: 1; }
  .arrow { display: grid; color: var(--text-dim); transform: scaleX(-1); }
  ul { list-style: none; margin: 22px 0 0; padding: 0 0 0 16px; border-radius: 14px; background: var(--surface); }
  li { display: flex; align-items: center; min-height: 58px; padding-right: 8px; }
  li:not(:last-child) { border-bottom: 0.5px solid color-mix(in srgb, var(--text-dim) 30%, transparent); }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 3px;
    padding: 10px 8px 10px 0;
    text-align: left;
    opacity: 1;
  }
  .main:active:not(:disabled) { opacity: 0.6; }
  .name { max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 15px; font-weight: 500; color: var(--text); }
  .meta { font-size: 12.5px; color: var(--text-dim); font-variant-numeric: tabular-nums; }
  .bad { color: #ff6961; }
  .progress { width: 100%; height: 4px; margin-top: 4px; border-radius: 2px; background: var(--surface-2); overflow: hidden; }
  .progress > span { display: block; height: 100%; background: #0a84ff; transition: width 0.4s; }
  .icon { display: grid; place-items: center; flex: none; width: 40px; height: 44px; color: var(--text-dim); }
  .text { flex: none; padding: 8px 10px; font-size: 14px; color: #0a84ff; }
  .delete { color: #ff453a; font-weight: 600; }
  .empty, .error { margin-top: 28px; color: var(--text-dim); }
</style>
