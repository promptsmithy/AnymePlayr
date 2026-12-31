// Windows: the names used in this document, for the ad blocker to pick the
// boxes to hide (platform/windows.rs). Returned as text; the page may lie.
(() => {
  const max = 20000
  const classes = new Set()
  const ids = new Set()
  for (const el of document.querySelectorAll('[class], [id]')) {
    if (el.id && ids.size < max) ids.add(String(el.id).slice(0, 200))
    for (const c of el.classList) if (classes.size < max) classes.add(c.slice(0, 200))
  }
  return JSON.stringify({ url: location.href, classes: [...classes], ids: [...ids] })
})()
