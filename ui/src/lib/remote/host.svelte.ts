// The computer's side of the remote: turning it on, and the pairing code.
import { remoteHost, type RemoteCode } from '../bridge'

/** Why it couldn't start; `changes` counts each time it was turned on or off. */
export const remoteProblem = $state({ text: '', changes: 0 })
/** The code to show while a phone pairs. */
export const pairing = $state<{ now: RemoteCode | null }>({ now: null })

export async function setRemote(on: boolean) {
  try {
    await remoteHost.set(on)
    remoteProblem.text = ''
  } catch (e) {
    remoteProblem.text = String(e)
  }
  remoteProblem.changes++
}

/** Keeps `pairing` up to date. Returns how to stop. */
export function watchPairing(): () => void {
  const unlisten = remoteHost.onCode((c) => (pairing.now = c))
  return () => void unlisten.then((f) => f())
}
