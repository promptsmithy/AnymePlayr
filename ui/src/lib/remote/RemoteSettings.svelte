<script lang="ts">
  // The Phone remote page of Settings, on the computer.
  import { onMount } from 'svelte'
  import { remoteHost, type RemoteStatus } from '../bridge'
  import { config } from '../player/config.svelte'
  import { remoteProblem } from './host.svelte'

  let status = $state<RemoteStatus | null>(null)
  const refresh = () => remoteHost.status().then((s) => (status = s)).catch(() => {})

  onMount(() => {
    const unlisten = remoteHost.onPhones(refresh)
    return () => void unlisten.then((f) => f())
  })
  $effect(() => {
    void config.remote
    void remoteProblem.changes // it has been turned on or off
    refresh()
  })
</script>

<section>
  <h2>Phone remote</h2>
  <div class="group">
    <label class="row">
      <span>
        <b>Use a phone as the remote</b>
        <small>AnymePlayr on your iPhone, on the same Wi-Fi, can then find this computer. Windows may ask about its firewall once: allow private networks.</small>
        {#if remoteProblem.text}<small class="bad" role="alert">{remoteProblem.text}</small>{/if}
      </span>
      <input type="checkbox" bind:checked={config.remote} />
    </label>
    {#if status?.on}
      <div class="row">
        <span>
          <b>{status.name}</b>
          <small>
            The name on your phone. Open AnymePlayr there and tap Remote.
            {#if status.address}If it isn't in the list, type {status.address} there.{/if}
          </small>
        </span>
      </div>
    {/if}
  </div>
</section>

{#if status?.phones.length}
  <section>
    <h2>Paired phones</h2>
    <div class="group">
      {#each status.phones as p (p.id)}
        <div class="row">
          <span>
            <b>{p.name}</b>
            {#if p.connected}<small>Connected</small>{/if}
          </span>
          <button class="link" onclick={() => remoteHost.forget(p.id).catch(() => {})}>Remove</button>
        </div>
      {/each}
    </div>
  </section>
{/if}
<p class="note">A paired phone can use the player, see what's playing, continue it on the phone, and start the phone's own shows here. It can't see your files or your lists.</p>

<style>
  h2 { font-size: 13px; font-weight: 500; text-transform: uppercase; letter-spacing: 0.04em; color: var(--text-dim); margin: 26px 16px 7px; }
  section:first-child h2 { margin-top: 0; }
  .group { background: var(--surface); border-radius: 14px; padding: 0 16px; }
  .row { display: flex; align-items: center; justify-content: space-between; gap: 16px; min-height: 48px; padding: 11px 0; }
  .row > span:first-child { display: flex; flex-direction: column; gap: 3px; min-width: 0; flex: 1; overflow-wrap: anywhere; }
  b { font-weight: 500; font-size: 15px; }
  small, .note { color: var(--text-dim); font-size: 12.5px; line-height: 1.35; }
  .note { margin: 8px 16px; }
  .link { color: var(--control); font-size: 13px; font-weight: 500; }
  .bad { color: #ff453a; }
</style>
