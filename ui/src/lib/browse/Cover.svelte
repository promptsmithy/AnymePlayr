<script lang="ts">
  import Icon from '../player/Icon.svelte'
  let { src = null, size = 44 }: { src?: string | null; size?: number } = $props()
  let broken = $state('')
</script>

<span class="cover" style:--s="{size}px">
  {#if src && broken !== src}
    <img {src} alt="" onerror={() => (broken = src)} />
  {:else}
    <Icon name="note" size={size * 0.45} />
  {/if}
</span>

<style>
  .cover {
    flex: none;
    display: grid;
    place-items: center;
    width: var(--s);
    height: var(--s);
    overflow: hidden;
    border-radius: calc(4px + var(--s) * 0.05);
    background: var(--surface-2);
    color: var(--text-dim);
  }
  img { width: 100%; height: 100%; object-fit: cover; }
</style>
