<script lang="ts">
  // "− 20 min + Start" for the sleep timer in Settings.
  import { config } from './player/config.svelte'
  import { setSleep, sleep } from './sleep.svelte'

  const MIN = 5
  const MAX = 300
  const on = $derived(sleep.minutes !== null && !config.sleepMinutes.includes(sleep.minutes) && sleep.minutes === config.sleepCustom)

  function step(dir: 1 | -1) {
    // Bigger steps for longer times.
    const size = config.sleepCustom + (dir < 0 ? -1 : 0) >= 60 ? 10 : 5
    const next = dir > 0 ? Math.floor(config.sleepCustom / size) * size + size : Math.ceil(config.sleepCustom / size) * size - size
    config.sleepCustom = Math.min(MAX, Math.max(MIN, next))
  }
</script>

<div class="custom">
  <button class="step" aria-label="Less time" disabled={config.sleepCustom <= MIN} onclick={() => step(-1)}>−</button>
  <span class="time" aria-live="polite">{config.sleepCustom} min</span>
  <button class="step" aria-label="More time" disabled={config.sleepCustom >= MAX} onclick={() => step(1)}>+</button>
  <button
    class={['start', { on }]}
    aria-label="Start a timer of {config.sleepCustom} minutes"
    onclick={() => setSleep(config.sleepCustom)}>{on ? 'On ✓' : 'Start'}</button
  >
</div>

<style>
  .custom { display: flex; align-items: center; gap: 6px; flex: none; }
  button {
    display: grid;
    place-items: center;
    height: 34px;
    border-radius: 17px;
    padding: 0;
    color: inherit;
    background: color-mix(in srgb, currentColor 12%, transparent);
  }
  button:disabled { opacity: 0.35; }
  .step { width: 34px; font-size: 19px; line-height: 1; }
  .time { min-width: 60px; text-align: center; font-size: 14px; font-variant-numeric: tabular-nums; white-space: nowrap; }
  .start { padding: 0 13px; font-size: 13px; font-weight: 600; }
</style>
