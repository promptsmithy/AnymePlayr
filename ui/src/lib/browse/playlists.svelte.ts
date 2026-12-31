// The user's own lists of downloaded songs. Kept in localStorage, like My sites.
export type Playlist = {
  id: string
  name: string
  /** Song keys (`DownloadItem.key`): they stay the same if a song is deleted
   *  and downloaded again. */
  songs: string[]
}

const KEY = 'anymeplayr.playlists'

function load(): Playlist[] {
  try {
    const list = JSON.parse(localStorage.getItem(KEY) ?? '[]')
    return Array.isArray(list) ? list : []
  } catch {
    return []
  }
}

export const playlists = $state<{ list: Playlist[] }>({ list: load() })

function save() {
  localStorage.setItem(KEY, JSON.stringify(playlists.list))
}

function edit(id: string, change: (p: Playlist) => void) {
  const p = playlists.list.find((p) => p.id === id)
  if (!p) return
  change(p)
  save()
}

export function createPlaylist(name: string, songs: string[] = []): string {
  const id = `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`
  playlists.list.push({ id, name: name.trim() || 'Playlist', songs })
  save()
  return id
}

export const renamePlaylist = (id: string, name: string) => edit(id, (p) => (p.name = name.trim() || p.name))

export function deletePlaylist(id: string) {
  playlists.list = playlists.list.filter((p) => p.id !== id)
  save()
}

/** Add the song, or take it out if it's there. */
export function toggleInPlaylist(id: string, key: string) {
  edit(id, (p) => (p.songs = p.songs.includes(key) ? p.songs.filter((k) => k !== key) : [...p.songs, key]))
}

/** Put the song in the place of `other`, a neighbour on screen. */
export function swapInPlaylist(id: string, key: string, other: string) {
  edit(id, (p) => {
    const [a, b] = [p.songs.indexOf(key), p.songs.indexOf(other)]
    if (a >= 0 && b >= 0) [p.songs[a], p.songs[b]] = [p.songs[b], p.songs[a]]
  })
}
