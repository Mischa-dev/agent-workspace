// Asks for everything a page's first screen reads in one request, before the
// app's own code has loaded, and hands each answer to the part of the app
// that asks for it (src/api/client.ts). The server works the reads out from
// the page's address: apps/server/src/start says how it answers, and its
// screens.rs lists what each page reads.
//
// Nothing depends on it. A read it doesn't hold goes to the server as usual,
// and so does everything where it can't answer (an app served from another
// origin, a device that's offline, an older server).
;(function () {
  var FIRST_MS = 60000
  var WARM_MS = 10000
  var LISTED_MS = 2500
  // Pages for people who aren't signed in read nothing at start.
  var SIGNED_OUT = /^\/(sign-in|setup|forgot-password|reset-password|verify-email|join|p|forms)(\/|$)/
  // Answers promised or here and not asked for yet, by what asks for them.
  var held = new Map()
  // Pages whose list hasn't come yet, and when each page was last opened.
  var opening = []
  var opened = {}
  // Pages whose answers are still coming.
  var arriving = new Set()

  function inOrder(key, value) {
    if (!value || typeof value !== 'object' || Array.isArray(value)) return value
    var sorted = {}
    Object.keys(value).sort().forEach(function (name) {
      sorted[name] = value[name]
    })
    return sorted
  }

  // One name for a request, whatever order its parameters came in. An operation
  // that names no workspace answers for the one on screen, so another
  // workspace's answer is never taken for this one's.
  function nameOf(method, path, input, onScreen) {
    var parts = path.split('?')
    var query = new URLSearchParams(parts[1] || '')
    query.sort()
    return method + ' ' + parts[0] + '?' + query + ' ' + (input === undefined ? '' : JSON.stringify(input, inOrder)) + ' ' + (onScreen || '')
  }

  function open(path, from) {
    var pathname = path.split(/[?#]/)[0]
    var now = Date.now()
    // Idle Home can follow a hover. Join its list before taking any reads,
    // or use the answers already held if the list has arrived.
    var previous = opened[path]
    if (from !== undefined && previous && now - previous.at < WARM_MS) return previous.listed || Promise.resolve()
    var visit = { at: now }
    opened[path] = visit
    var parameters = new URLSearchParams({ path: path })
    if (from !== undefined) parameters.set('from', from)
    try {
      var last = window.localStorage.getItem('agent-workspace:workspace')
      if (last) parameters.set('last', last)
    } catch (error) {
      // Only a hint for an address that names no workspace.
    }
    var until = now + (from === undefined ? FIRST_MS : WARM_MS)
    var mine = []
    var page = { pathname: from === undefined ? null : pathname, stop: new AbortController(), dropped: false }
    page.listed = new Promise(function (listed) {
      // What was promised and didn't come is asked for the usual way.
      page.end = function () {
        mine.forEach(function (entry) {
          entry.settle(null)
        })
        listed()
      }
      fetch('/api/v1/start?' + parameters, { credentials: 'same-origin', headers: { accept: 'application/x-ndjson' }, signal: page.stop.signal })
        .then(function (response) {
          var kind = response.headers.get('content-type') || ''
          if (!response.ok || !response.body || kind.indexOf('application/x-ndjson') < 0) return
          var reader = response.body.getReader()
          var decoder = new TextDecoder()
          var rest = ''
          var head = null
          function line(text) {
            // What came in before the stop took hold is as out of date as the rest.
            if (page.dropped) return
            if (!mine.length) {
              mine = JSON.parse(text).reads.map(function (read) {
                var entry = { name: nameOf(read[0], read[1], read[2], read[3]), until: until }
                entry.answer = new Promise(function (settle) {
                  entry.settle = settle
                })
                held.set(entry.name, entry)
                return entry
              })
              // What nobody asked for goes when its time is up.
              window.setTimeout(function () {
                mine.forEach(function (entry) {
                  if (held.get(entry.name) === entry) held.delete(entry.name)
                })
              }, Math.max(0, until - Date.now()))
              listed()
            } else if (!head) {
              head = JSON.parse(text)
            } else {
              mine[head.read].settle(new Response(text, { status: head.status, headers: { 'content-type': 'application/json' } }))
              head = null
            }
          }
          function next() {
            return reader.read().then(function (part) {
              if (part.done) return
              var lines = (rest + decoder.decode(part.value, { stream: true })).split('\n')
              rest = lines.pop()
              lines.forEach(line)
              return next()
            })
          }
          return next()
        })
        .catch(function () {})
        .then(function () {
          page.end()
          arriving.delete(page)
        })
    }).then(function () {
      opening.splice(opening.indexOf(page), 1)
      visit.listed = null
    })
    visit.listed = page.listed
    opening.push(page)
    arriving.add(page)
    return page.listed
  }

  function give(name) {
    var entry = held.get(name)
    held.delete(name)
    return entry && Date.now() < entry.until ? entry.answer : null
  }

  // The answer to a request, once: a promise of its Response, or null when
  // the app should ask the server itself.
  function take(method, path, input, onScreen) {
    var name = nameOf(method, path, input, onScreen)
    if (held.has(name)) return give(name)
    // The first page's list, or the list of the page just opened, may be on its way.
    var lists = opening
      .filter(function (page) {
        return page.pathname === null || page.pathname === window.location.pathname
      })
      .map(function (page) {
        return page.listed
      })
    if (!lists.length) return null
    return Promise.race([
      Promise.all(lists),
      new Promise(function (resolve) {
        window.setTimeout(resolve, LISTED_MS)
      }),
    ]).then(function () {
      return give(name)
    })
  }

  window.awStart = {
    open: open,
    take: take,
    // Something changed, or someone else signed in: what is still held may be out of date.
    // What is still on its way is stopped, and whoever waits for it asks the server.
    drop: function () {
      arriving.forEach(function (page) {
        page.dropped = true
        page.stop.abort()
        page.end()
      })
      held.clear()
      opened = {}
    },
    // Where the API answers (src/app/clientConfig.ts), asked for at the same time.
    config: fetch('/client-config', { credentials: 'omit', signal: window.AbortSignal && AbortSignal.timeout ? AbortSignal.timeout(4000) : undefined }),
  }
  // Handled where it's read; a failure before that isn't an error of its own.
  window.awStart.config.catch(function () {})
  if (!SIGNED_OUT.test(window.location.pathname)) open(window.location.pathname + window.location.search)
})()
