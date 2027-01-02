// Collects the page's links and clickable items, for Previous / Next episode
// and the server list. A function of one argument: whether it runs in an
// embedded frame. Its output is hostile input: Rust limits its size and parses
// it strictly. The items are kept in `__anymeplayrClick`, to click one later.
((inFrame) => {
  // "12 Filler" is episode 12 with a badge.
  const bare = (s) => s.replace(/^(\D{0,9}\d{1,4})\s*(mixed |partly |part )?filler$/i, '$1')
  const text = (el) =>
    bare(((el.getAttribute('aria-label') || el.innerText || el.title || el.value || '') + '').trim().replace(/\s+/g, ' ')).slice(0, 80)
  // First line of the visible text: "2. Episode name" without "SUB | DUB | 2 years ago".
  const line = (el) => {
    const first = bare((el.innerText || '').split('\n').map((s) => s.trim()).find(Boolean) || '').slice(0, 150)
    // Buttons that show only "12" often keep the episode's name in a tooltip.
    if (/^\d{1,4}$/.test(first)) {
      const tip = (el.getAttribute('title') || el.getAttribute('data-title') || el.getAttribute('aria-label') || '').trim()
      if (tip && tip !== first) return /\d/.test(tip) ? tip.slice(0, 150) : `${first}. ${tip.slice(0, 140)}`
    }
    return first
  }
  const shown = (el) => { const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0 }
  // Whole class names only: "active", "is-current", "ep--selected"; not "active:scale-95".
  const CUR = /^(.*[-_])?(active|current|selected|playing)$/i
  const marked = (cls) => cls.split(/\s+/).some((c) => CUR.test(c))
  // Does the site itself mark this episode as filler? By a class such as
  // "ep-filler", a data attribute, a tooltip or a small "Filler" badge.
  const MARK = /(^|[-_])filler($|[-_])/i, NOT = /(^|[-_])(no|non|not|hide|has)[-_]?filler/i, PART = /mixed|part(ly|ial)?[-_ ]/i
  const mark = (el) => {
    const d = el.getAttribute('data-filler')
    if (d !== null) return /^(|1|true|yes|filler)$/i.test(d) ? 'filler' : /mixed|part/i.test(d) ? 'mixed' : ''
    const said = (e) => (typeof e.className === 'string' ? e.className : '').split(/\s+/).find((c) => MARK.test(c) && !NOT.test(c))
    let found = said(el)
    for (const e of found ? [] : Array.from(el.querySelectorAll('[class],[title]')).slice(0, 12)) {
      if (!shown(e)) continue
      const words = (e.children.length ? '' : e.textContent || '').trim()
      found = said(e) || (/^(mixed |partly |part )?filler$/i.test(words) ? words : '')
      if (found) break
    }
    if (!found) found = (((el.getAttribute('title') || '') + ' ' + (el.getAttribute('aria-label') || '')).match(/[([](mixed |partly |part )?filler[)\]]/i) || [''])[0]
    return !found ? '' : PART.test(found) ? 'mixed' : 'filler'
  }
  const SEL = 'button,[role=button],[role=tab],[role=option],[role=menuitem],[role=radio],a:not([href]),a[href="#"],' +
    'a[href^="javascript:"],li[onclick],div[onclick],span[onclick],[data-episode],[data-ep],[data-number],[data-id][tabindex]' +
    // Opening a frame's link in AnymePlayr would lose the page around it: click it.
    (inFrame ? ',a[href]' : '')
  const parents = new Map(), groups = [], clicks = [], items = []
  for (const el of document.querySelectorAll(SEL)) {
    if (items.length >= 3000) break
    if (!shown(el) || el.closest('anymeplayr-overlay')) continue
    // Group by the element holding the list (skip wrappers with one child).
    let p = el.parentElement
    for (let i = 0; i < 3 && p && p.children.length === 1; i++) p = p.parentElement
    if (!p) continue
    let g = parents.get(p)
    if (g === undefined) {
      g = groups.length
      parents.set(p, g)
      const before = p.previousElementSibling
      groups.push(before ? text(before).slice(0, 40) : '')
    }
    const cls = typeof el.className === 'string' ? el.className : ''
    const aria = (k) => { const v = el.getAttribute(k); return v !== null && v !== 'false' }
    items.push({ index: clicks.length, label: text(el), line: line(el), group: g, class: cls.slice(0, 300), mark: mark(el),
      current: !!(el.disabled || aria('aria-current') || aria('aria-selected') || aria('aria-pressed') || aria('aria-checked') || marked(cls)) })
    clicks.push(el)
  }
  window.__anymeplayrClick = clicks
  return JSON.stringify({
    url: location.href,
    title: document.title,
    visibility: document.visibilityState,
    links: inFrame ? [] : Array.from(document.querySelectorAll('a[href]')).slice(0, 3000).map((a) => ({ href: a.href, rel: a.rel || '', label: text(a).slice(0, 60), line: line(a), mark: mark(a) })),
    headings: Array.from(document.querySelectorAll('h1,h2,h3')).slice(0, 40).map(line),
    items, groups,
    player: !!document.querySelector('video,iframe'),
    // Tells the same document apart when it's asked twice.
    doc: (window.__anymeplayrDoc = window.__anymeplayrDoc || Math.random()),
  })
})
