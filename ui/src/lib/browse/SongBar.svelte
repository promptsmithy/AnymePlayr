<script lang="ts">
  // The song that's playing: a small bar at the bottom, and a large view.
  import Icon from '../player/Icon.svelte'
  import { config } from '../player/config.svelte'
  import { setSleep, sleep, sleepLabel } from '../sleep.svelte'
  import Cover from './Cover.svelte'
  import { currentSong, hasNext, music, nextSong, previousSong, seekSong, stopSong, toggleSong } from './music.svelte'

  const song = $derived(currentSong()?.song)
  /** Where the finger is on the seek bar, until it lets go. */
  let dragging = $state<number | null>(null)
  const time = $derived(dragging ?? music.time)

  // Its file was deleted.
  $effect(() => {
    if (music.at >= 0 && !song) stopSong()
  })

  function clock(t: number): string {
    const s = Math.floor(t)
    const [h, m] = [Math.floor(s / 3600), Math.floor((s % 3600) / 60)]
    const two = (n: number) => String(n).padStart(2, '0')
    return h ? `${h}:${two(m)}:${two(s % 60)}` : `${m}:${two(s % 60)}`
  }
  function pickSleep(e: Event & { currentTarget: HTMLSelectElement }) {
    const v = e.currentTarget.value
    setSleep(v === 'off' ? null : v === 'end' ? 'episode' : Number(v))
  }
  const sleepValue = $derived(sleep.episode ? 'end' : sleep.minutes ? String(sleep.minutes) : 'off')
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && (music.open = false)} />

{#if song && music.open}
  <div class="full" role="dialog" aria-label="Now playing">
    <button class="round down" aria-label="Close" onclick={() => (music.open = false)}><Icon name="chevronLeft" size={22} /></button>
    <div class="art"><Cover src={song.cover} size={Math.min(320, window.innerWidth - 96, window.innerHeight * 0.4)} /></div>
    <div class="words">
      <h1>{song.title}</h1>
      <p>{music.error || song.artist || song.album || ' '}</p>
    </div>
    <div class="seek">
      <input
        type="range"
        aria-label="Position"
        min="0"
        max={music.duration || 1}
        step="0.1"
        value={time}
        style:--done="{music.duration ? (time / music.duration) * 100 : 0}%"
        oninput={(e) => (dragging = Number(e.currentTarget.value))}
        onchange={(e) => {
          seekSong(Number(e.currentTarget.value))
          dragging = null
        }}
      />
      <span>{clock(time)}</span><span>-{clock(Math.max(0, music.duration - time))}</span>
    </div>
    <div class="buttons">
      <button class="round" aria-label="Previous song" onclick={previousSong}><Icon name="prev" size={30} /></button>
      <button class="round play" aria-label={music.playing ? 'Pause' : 'Play'} onclick={toggleSong}
        ><Icon name={music.playing ? 'pause' : 'play'} size={44} /></button
      >
      <button class="round" aria-label="Next song" disabled={!hasNext()} onclick={nextSong}><Icon name="next" size={30} /></button>
    </div>
    <div class="extra">
      <button class={['round', { off: !music.repeat }]} aria-label="Repeat" aria-pressed={music.repeat} onclick={() => (music.repeat = !music.repeat)}
        ><Icon name="repeat" size={22} /></button
      >
      <label class={['round', { off: sleepValue === 'off' }]}>
        <Icon name="moon" size={21} />
        {#if sleepValue !== 'off'}<small>{sleep.episode ? 'End of song' : sleepLabel()}</small>{/if}
        <select aria-label="Sleep timer" value={sleepValue} onchange={pickSleep}>
          <option value="off">Sleep timer off</option>
          {#each config.sleepMinutes as m (m)}<option value={String(m)}>{m} minutes</option>{/each}
          {#if sleep.minutes && !config.sleepMinutes.includes(sleep.minutes)}<option value={String(sleep.minutes)}>{sleep.minutes} minutes</option>{/if}
          <option value="end">End of song</option>
        </select>
      </label>
    </div>
  </div>
{:else if song}
  <div class="bar glass">
    <button class="open" aria-label="Show the song" onclick={() => (music.open = true)}>
      <Cover src={song.cover} size={40} />
      <span class="lines">
        <b>{song.title}</b>
        {#if music.error || song.artist}<small>{music.error || song.artist}</small>{/if}
      </span>
    </button>
    <button class="round" aria-label={music.playing ? 'Pause' : 'Play'} onclick={toggleSong}><Icon name={music.playing ? 'pause' : 'play'} size={22} /></button>
    <button class="round" aria-label="Next song" disabled={!hasNext()} onclick={nextSong}><Icon name="next" size={20} /></button>
    <button class="round" aria-label="Stop" onclick={stopSong}><Icon name="close" size={18} /></button>
  </div>
{/if}

<style>
  .bar {
    position: fixed;
    left: 50%;
    bottom: calc(10px + var(--safe-bottom));
    transform: translateX(-50%);
    z-index: 8;
    display: flex;
    align-items: center;
    width: min(560px, calc(100vw - 20px - var(--safe-left) - var(--safe-right)));
    padding: 7px 8px;
    border-radius: 20px;
  }
  .open { flex: 1; min-width: 0; display: flex; align-items: center; gap: 11px; text-align: left; color: var(--text); }
  .lines { min-width: 0; display: flex; flex-direction: column; gap: 1px; }
  .lines > * { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .lines b { font-size: 14.5px; font-weight: 600; }
  .lines small { font-size: 12.5px; color: var(--text-dim); }
  .round { flex: none; display: grid; place-items: center; min-width: 42px; height: 44px; color: var(--text); }
  .round:active:not(:disabled) { opacity: 0.5; }
  .round:disabled { opacity: 0.3; }
  .full {
    position: fixed;
    inset: 0;
    z-index: 12;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 22px;
    overflow: auto;
    padding: calc(56px + var(--safe-top)) 32px calc(20px + var(--safe-bottom));
    background: var(--bg);
  }
  .down { position: absolute; top: calc(8px + var(--safe-top)); left: calc(12px + var(--safe-left)); transform: rotate(-90deg); }
  .words, .seek, .buttons, .extra { width: min(420px, 100%); }
  .words { text-align: center; }
  .words > * { overflow: hidden; text-overflow: ellipsis; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; line-clamp: 2; }
  h1 { margin: 0; font-size: 21px; font-weight: 700; }
  .words p { margin: 5px 0 0; font-size: 15px; color: var(--text-dim); }
  .seek { display: flex; flex-wrap: wrap; justify-content: space-between; font-size: 12px; color: var(--text-dim); font-variant-numeric: tabular-nums; }
  .seek input {
    width: 100%;
    height: 30px;
    margin: 0;
    -webkit-appearance: none;
    appearance: none;
    background: linear-gradient(to right, var(--text) var(--done), var(--surface-2) var(--done)) center / 100% 5px no-repeat;
  }
  .seek input::-webkit-slider-thumb { -webkit-appearance: none; width: 15px; height: 15px; border-radius: 50%; background: var(--text); }
  .buttons { display: flex; justify-content: space-evenly; align-items: center; }
  .buttons .round { min-width: 64px; height: 64px; }
  .extra { display: flex; justify-content: space-evenly; }
  .extra .round { position: relative; display: flex; justify-content: center; align-items: center; gap: 6px; min-width: 64px; }
  .extra .off { color: var(--text-dim); opacity: 0.7; }
  select { position: absolute; inset: 0; opacity: 0; width: 100%; font-size: 16px; }
</style>
