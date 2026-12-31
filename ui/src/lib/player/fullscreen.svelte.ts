import { getCurrentWindow } from '@tauri-apps/api/window'

// The window's fullscreen, shared by all videos: the next episode opens in a
// new player and must find the screen as the last one left it.
export const fullscreen = $state({ on: false })

export async function setFullscreen(on: boolean) {
  if (fullscreen.on === on) return
  fullscreen.on = on
  await getCurrentWindow().setFullscreen(on)
}
