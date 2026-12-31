<script lang="ts">
  // Audio files on the page being looked at, to download.
  import type { SongInfo } from '../bridge'
  import Icon from '../player/Icon.svelte'
  import { downloads, isActive, isReady } from './downloaded.svelte'

  let { songs, onDownload, onClose }: { songs: SongInfo[]; onDownload: (s: SongInfo) => Promise<void>; onClose: () => void } = $props()

  /** Asked for, but not in the list of downloads yet. */
  let asked = $state<number[]>([])
  async function get(s: SongInfo) {
    asked.push(s.id)
    await onDownload(s)
    asked = asked.filter((id) => id !== s.id)
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && onClose()} />

<main class="page">
  <header>
    <div class="heading">
      <h1>Songs on this page</h1>
      <p class="total">Only download what you have the right to keep.</p>
    </div>
    <button class="close" onclick={onClose}>Done</button>
  </header>
  <ul>
    {#each songs as s (s.id)}
      {const d = $derived(downloads.list.findLast((d) => d.key === s.key))}
      <li>
        <span class="text">
          <span class="name">{s.title}</span>
          {#if s.artist || (d && isActive(d))}
            <span class="meta">{d && isActive(d) ? `Downloading · ${Math.floor(d.progress * 100)}%` : s.artist}</span>
          {/if}
        </span>
        {#if d && isReady(d)}
          <span class="icon" role="img" aria-label="Downloaded"><Icon name="downloaded" size={20} /></span>
        {:else}
          <button class="icon" aria-label="Download {s.title}" disabled={asked.includes(s.id) || (d && isActive(d))} onclick={() => get(s)}
            ><Icon name="download" size={20} /></button
          >
        {/if}
      </li>
    {:else}
      <li><span class="text meta">No audio files found here.</span></li>
    {/each}
  </ul>
</main>
