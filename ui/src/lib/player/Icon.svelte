<script lang="ts" module>
  export type IconName =
    | 'play'
    | 'pause'
    | 'prev'
    | 'next'
    | 'volume0'
    | 'volume1'
    | 'volume2'
    | 'muted'
    | 'fullscreen'
    | 'exitFullscreen'
    | 'back'
    | 'forward'
    | 'chevronLeft'
    | 'sun'
    | 'gear'
    | 'download'
    | 'downloaded'
    | 'trash'
    | 'pip'
    | 'arrowLeft'
    | 'arrowRight'
    | 'reload'
    | 'close'
    | 'home'
    | 'star'
    | 'starred'
    | 'moon'
    | 'note'
    | 'more'
    | 'repeat'
    | 'shuffle'
    | 'remote'
    | 'computer'
</script>

<script lang="ts">
  // Minimal line icons in the style of SF Symbols: 24×24, rounded strokes,
  // `currentColor`, so they follow the text colour.
  let { name, size = 20, label = '' }: { name: IconName; size?: number; label?: string } = $props()
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.8"
  stroke-linecap="round"
  stroke-linejoin="round"
  role={label ? 'img' : undefined}
  aria-label={label || undefined}
  aria-hidden={label ? undefined : 'true'}
>
  {#if name === 'play'}
    <path d="M7.5 4.8v14.4c0 .8.9 1.3 1.6.8l11-7.2c.6-.4.6-1.2 0-1.6l-11-7.2c-.7-.5-1.6 0-1.6.8z" fill="currentColor" stroke="none" />
  {:else if name === 'pause'}
    <rect x="6" y="4.5" width="4" height="15" rx="1.2" fill="currentColor" stroke="none" />
    <rect x="14" y="4.5" width="4" height="15" rx="1.2" fill="currentColor" stroke="none" />
  {:else if name === 'prev'}
    <path d="M18 6.2v11.6c0 .7-.8 1.1-1.4.7L8.5 12.7a.85.85 0 0 1 0-1.4l8.1-5.8c.6-.4 1.4 0 1.4.7z" fill="currentColor" stroke="none" />
    <path d="M6 6v12" stroke-width="2.2" />
  {:else if name === 'next'}
    <path d="M6 6.2v11.6c0 .7.8 1.1 1.4.7l8.1-5.8a.85.85 0 0 0 0-1.4L7.4 5.5C6.8 5.1 6 5.5 6 6.2z" fill="currentColor" stroke="none" />
    <path d="M18 6v12" stroke-width="2.2" />
  {:else if name.startsWith('volume') || name === 'muted'}
    <path d="M4 9.5v5c0 .4.3.7.7.7h2.8l4.3 3.6c.5.4 1.2.1 1.2-.5V5.7c0-.6-.7-.9-1.2-.5L7.5 8.8H4.7c-.4 0-.7.3-.7.7z" fill="currentColor" stroke="none" />
    {#if name === 'muted'}
      <path d="M16.5 9.5l5 5M21.5 9.5l-5 5" />
    {:else}
      {#if name !== 'volume0'}<path d="M16 9.2a4 4 0 0 1 0 5.6" />{/if}
      {#if name === 'volume2'}<path d="M18.8 6.6a7.6 7.6 0 0 1 0 10.8" />{/if}
    {/if}
  {:else if name === 'fullscreen'}
    <path d="M4 9V5.5C4 4.7 4.7 4 5.5 4H9M15 4h3.5c.8 0 1.5.7 1.5 1.5V9M20 15v3.5c0 .8-.7 1.5-1.5 1.5H15M9 20H5.5C4.7 20 4 19.3 4 18.5V15" />
  {:else if name === 'exitFullscreen'}
    <path d="M9 4v3.5C9 8.3 8.3 9 7.5 9H4M20 9h-3.5C15.7 9 15 8.3 15 7.5V4M15 20v-3.5c0-.8.7-1.5 1.5-1.5H20M4 15h3.5c.8 0 1.5.7 1.5 1.5V20" />
  {:else if name === 'back'}
    <path d="M4.6 9.5A8 8 0 1 1 4 12" />
    <path d="M4 5v4.5h4.5" />
  {:else if name === 'forward'}
    <path d="M19.4 9.5A8 8 0 1 0 20 12" />
    <path d="M20 5v4.5h-4.5" />
  {:else if name === 'chevronLeft'}
    <path d="M14.5 5.5L8 12l6.5 6.5" stroke-width="2.2" />
  {:else if name === 'download'}
    <path d="M12 4v11M7.5 11L12 15.5 16.5 11M5 19.5h14" />
  {:else if name === 'downloaded'}
    <circle cx="12" cy="12" r="8.6" />
    <path d="M8.2 12.3l2.6 2.6 5-5.4" />
  {:else if name === 'trash'}
    <path d="M4.5 6.5h15M9.5 6.5V4.8c0-.4.4-.8.8-.8h3.4c.4 0 .8.4.8.8v1.7M6.5 6.5l.8 12c0 .8.7 1.5 1.5 1.5h6.4c.8 0 1.5-.7 1.5-1.5l.8-12M10.2 10.2v6M13.8 10.2v6" />
  {:else if name === 'gear'}
    <path d="M18.83 10.47 L21.12 10.81 L21.12 13.19 L18.83 13.53 L17.91 15.75 L19.29 17.61 L17.61 19.29 L15.75 17.91 L13.53 18.83 L13.19 21.12 L10.81 21.12 L10.47 18.83 L8.25 17.91 L6.39 19.29 L4.71 17.61 L6.09 15.75 L5.17 13.53 L2.88 13.19 L2.88 10.81 L5.17 10.47 L6.09 8.25 L4.71 6.39 L6.39 4.71 L8.25 6.09 L10.47 5.17 L10.81 2.88 L13.19 2.88 L13.53 5.17 L15.75 6.09 L17.61 4.71 L19.29 6.39 L17.91 8.25Z" />
    <circle cx="12" cy="12" r="3" />
  {:else if name === 'arrowLeft'}
    <path d="M20 12H4.5M11 5.5L4.5 12l6.5 6.5" />
  {:else if name === 'arrowRight'}
    <path d="M4 12h15.5M13 5.5l6.5 6.5-6.5 6.5" />
  {:else if name === 'reload'}
    <path d="M19.4 9.5A8 8 0 1 0 20 12" />
    <path d="M20 4.5v5h-5" />
  {:else if name === 'close'}
    <path d="M6 6l12 12M18 6L6 18" />
  {:else if name === 'home'}
    <path d="M3.5 11.2L12 4l8.5 7.2M5.8 9.5v9c0 .8.6 1.4 1.4 1.4h9.6c.8 0 1.4-.6 1.4-1.4v-9M10 19.9v-5.2h4v5.2" />
  {:else if name === 'star' || name === 'starred'}
    <path d="M12 3.6l2.6 5.3 5.8.8-4.2 4.1 1 5.8-5.2-2.7-5.2 2.7 1-5.8-4.2-4.1 5.8-.8z" fill={name === 'starred' ? 'currentColor' : 'none'} />
  {:else if name === 'pip'}
    <path d="M20 11V6.5C20 5.7 19.3 5 18.5 5h-13C4.7 5 4 5.7 4 6.5v11c0 .8.7 1.5 1.5 1.5H10" />
    <rect x="13" y="13.5" width="8" height="5.5" rx="1.2" fill="currentColor" stroke="none" />
    <path d="M8 8.5l3.5 3.5M8 12V8.5h3.5" />
  {:else if name === 'moon'}
    <path d="M19.5 14.2A8 8 0 0 1 9.8 4.5a8 8 0 1 0 9.7 9.7z" />
  {:else if name === 'note'}
    <path d="M9 17.5V6.2l10-2v11.3" />
    <circle cx="6.6" cy="17.5" r="2.4" />
    <circle cx="16.6" cy="15.5" r="2.4" />
  {:else if name === 'more'}
    <path d="M5.5 12h.01M12 12h.01M18.5 12h.01" stroke-width="2.8" />
  {:else if name === 'repeat'}
    <path d="M4.5 11V9.5a3 3 0 0 1 3-3h11M15.5 3.5l3 3-3 3M19.5 13v1.5a3 3 0 0 1-3 3h-11M8.5 20.5l-3-3 3-3" />
  {:else if name === 'shuffle'}
    <path d="M3.5 7h3c1.4 0 2.6.7 3.4 1.8l4.2 6.4A4 4 0 0 0 17.5 17h3M3.5 17h3a4 4 0 0 0 3.4-1.8l.6-.9M13.5 9.700l.6-.9A4 4 0 0 1 17.5 7h3M18 4.5L20.5 7 18 9.5M18 14.5l2.5 2.5-2.5 2.5" />
  {:else if name === 'computer'}
    <rect x="3" y="4.5" width="18" height="12" rx="2" />
    <path d="M8.5 20h7M12 16.500v3.500" />
  {:else if name === 'remote'}
    <rect x="7.5" y="3" width="9" height="18" rx="3" />
    <circle cx="12" cy="8" r="1.9" />
    <path d="M12 13.500h.01M12 16.800h.01" stroke-width="2.4" />
  {:else if name === 'sun'}
    <circle cx="12" cy="12" r="3.8" />
    <path d="M12 2.8v2M12 19.2v2M2.8 12h2M19.2 12h2M5.5 5.5l1.4 1.4M17.1 17.1l1.4 1.4M5.5 18.5l1.4-1.4M17.1 6.9l1.4-1.4" />
  {/if}
</svg>
