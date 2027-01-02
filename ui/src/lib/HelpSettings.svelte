<script lang="ts">
  // The Help part of Settings: the log, for someone who helps.
  import { helpLog } from './bridge'

  let sending = $state(false)
  let note = $state('')
  let bad = $state(false)

  async function run(work: () => Promise<unknown>, done: string) {
    note = ''
    bad = false
    try {
      await work()
      note = done
    } catch (e) {
      note = String(e)
      bad = true
    }
  }
  const copy = (text: () => Promise<string>, done: string) => run(async () => navigator.clipboard.writeText(await text()), done)
  async function send() {
    sending = true
    await run(helpLog.send, 'Sent. It can be read for about 12 hours with your log code.')
    sending = false
  }
</script>

<section>
  <h2>Help</h2>
  <div class="group">
    <div class="row">
      <span>
        <b>Log</b>
        <small>Versions, crashes and player errors. No websites, titles or file paths.</small>
      </span>
      <button class="link" onclick={() => copy(helpLog.text, 'Log copied.')}>Copy log</button>
    </div>
    <div class="row">
      <span>
        <b>Send the log to someone who helps you</b>
        <small>Encrypted, through ntfy.sh, and deleted after about 12 hours. They need your log code once. Give it only to them.</small>
        {#if note}<small class={{ bad }} aria-live="polite">{note}</small>{/if}
      </span>
      <button class="link" onclick={() => copy(helpLog.code, 'Log code copied.')}>Copy log code</button>
      <button class="link" disabled={sending} onclick={send}>{sending ? 'Sending…' : 'Send log'}</button>
    </div>
  </div>
</section>

<style>
  h2 { font-size: 13px; font-weight: 500; text-transform: uppercase; letter-spacing: 0.04em; color: var(--text-dim); margin: 26px 16px 7px; }
  .group { background: var(--surface); border-radius: 14px; padding: 0 16px; }
  .row { display: flex; align-items: center; justify-content: space-between; gap: 16px; min-height: 48px; padding: 11px 0; }
  .row > span:first-child { display: flex; flex-direction: column; gap: 3px; min-width: 0; flex: 1; overflow-wrap: anywhere; }
  b { font-weight: 500; font-size: 15px; }
  small { color: var(--text-dim); font-size: 12.5px; line-height: 1.35; }
  .link { color: var(--control); font-size: 13px; font-weight: 500; }
  .link:disabled { opacity: 0.5; }
  .bad { color: #ff453a; }
</style>
