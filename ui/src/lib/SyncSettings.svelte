<script lang="ts">
  // The Sync part of Settings. The access key and the password go straight to
  // Rust and are never kept here.
  import { startSync, stopSync, sync, syncNow } from './sync.svelte'

  let address = $state('')
  let token = $state('')
  let password = $state('')
  let working = $state(false)
  let error = $state('')

  const note = $derived.by(() => {
    if (sync.busy) return 'Syncing…'
    if (sync.error) return sync.error
    if (!sync.last) return ''
    return `Last synced at ${new Date(sync.last).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}.`
  })

  async function start(e: Event) {
    e.preventDefault()
    working = true
    error = ''
    try {
      await startSync(address, token, password)
      token = password = ''
    } catch (e) {
      error = String(e)
    } finally {
      working = false
    }
  }

  async function stop() {
    error = ''
    await stopSync().catch((e) => (error = String(e)))
  }
</script>

<section>
  <h2>Sync</h2>
  <div class="group">
    {#if sync.repo}
      <div class="row">
        <span>
          <b>{sync.repo}</b>
          {#if note}<small class={{ bad: !!sync.error && !sync.busy }} aria-live="polite">{note}</small>{/if}
          {#if error}<small class="bad">{error}</small>{/if}
        </span>
        <button class="link" onclick={stop}>Turn off</button>
        <button class="link" disabled={sync.busy} onclick={syncNow}>Sync now</button>
      </div>
    {:else}
      <details>
        <summary class="row">
          <span>
            <b>Sync between devices</b>
            <small>Continue watching and favourites, encrypted, through a private GitHub repo of your own.</small>
          </span>
          <span class="arrow" aria-hidden="true">›</span>
        </summary>
        <form onsubmit={start}>
          <label>
            <b>Repo</b>
            <input type="text" bind:value={address} placeholder="name/anymeplayr-sync" autocapitalize="off" autocomplete="off" spellcheck="false" required />
          </label>
          <label>
            <b>Access key</b> <small>A fine-grained token for only that repo, with Contents: Read and write.</small>
            <input type="password" bind:value={token} autocomplete="off" required />
          </label>
          <label>
            <b>Password</b> <small>Make one up, and use the same on every device. It encrypts your lists and nobody can recover it.</small>
            <input type="password" bind:value={password} minlength="8" autocomplete="off" required />
          </label>
          {#if error}<small class="bad" role="alert">{error}</small>{/if}
          <button class="link" type="submit" disabled={working}>{working ? 'Connecting…' : 'Turn on sync'}</button>
        </form>
      </details>
    {/if}
  </div>
</section>

<style>
  h2 { font-size: 13px; font-weight: 500; text-transform: uppercase; letter-spacing: 0.04em; color: var(--text-dim); margin: 26px 16px 7px; }
  .group { background: var(--surface); border-radius: 14px; padding: 0 16px; }
  .row { display: flex; align-items: center; justify-content: space-between; gap: 16px; min-height: 48px; padding: 11px 0; }
  .row > span:first-child { display: flex; flex-direction: column; gap: 3px; min-width: 0; flex: 1; overflow-wrap: anywhere; }
  summary { list-style: none; cursor: pointer; }
  summary::-webkit-details-marker { display: none; }
  .arrow { flex: none; font-size: 22px; line-height: 1; color: var(--text-dim); transform: rotate(90deg); transition: transform 0.2s; }
  details[open] .arrow { transform: rotate(-90deg); }
  form { display: flex; flex-direction: column; gap: 14px; padding: 4px 0 14px; }
  label { display: flex; flex-direction: column; gap: 4px; }
  b { font-weight: 500; font-size: 15px; }
  small { color: var(--text-dim); font-size: 12.5px; line-height: 1.35; }
  /* 16px: iOS zooms in on smaller fields. */
  input { padding: 9px 11px; border: 0; border-radius: 9px; background: var(--surface-2); color: inherit; font: inherit; font-size: 16px; }
  .link { color: var(--control); font-size: 13px; font-weight: 500; }
  form .link { align-self: flex-end; padding: 6px 0; font-size: 15px; }
  .link:disabled { opacity: 0.5; }
  .bad { color: #ff453a; }
</style>
