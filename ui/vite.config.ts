import { svelte } from '@sveltejs/vite-plugin-svelte'
import { defineConfig } from 'vite'

// On a phone, the Tauri CLI sets TAURI_DEV_HOST to this Mac's network
// address so the device can reach the dev server.
// https://v2.tauri.app/start/frontend/vite/
const host = process.env.TAURI_DEV_HOST

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: 'ws', host, port: 5174 } : undefined,
    watch: { ignored: ['**/src-tauri/**'] },
  },
  envPrefix: ['VITE_', 'TAURI_ENV_'],
  build: { target: 'safari16', sourcemap: !!process.env.TAURI_ENV_DEBUG },
})
