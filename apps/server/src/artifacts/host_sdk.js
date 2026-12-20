// The host interface for a bundle, version 1. A bundle loads it with
//   <script src="_aw/host.js"></script>
// and then talks to the workspace through `window.workspace`. Everything
// here goes to the viewer page around the frame, which asks the server as
// the person looking; a bundle gets only what its manifest declares and
// that person may read.
//
//   const info = await workspace.ready()
//     { interface, title, revision, theme, tokens, bindings, channels, polls, state, collecting }
//   await workspace.read('budget')          a declared binding's values
//   await workspace.state.get('key')        this viewer's own value
//   await workspace.state.set('key', value) (null forgets it)
//   await workspace.respond('feedback', {...})
//   await workspace.vote('favourite', 'b')
//   await workspace.polls()                 each poll as this viewer sees it
//   workspace.open('budget')                show a binding's source in the workspace
//   workspace.resize(480)                   ask for a frame this tall
//   workspace.on('theme', fn) / on('data', fn)
(function () {
  'use strict'
  if (window.workspace) return

  var MARK = 'workspace-artifact'
  var port = null
  var info = null
  var waiting = new Map()
  var listeners = { theme: [], data: [] }
  var nextId = 1
  var readyResolve
  var readyReject
  var ready = new Promise(function (resolve, reject) {
    readyResolve = resolve
    readyReject = reject
  })

  function fail(code, message) {
    var error = new Error(message)
    error.code = code
    return error
  }

  function onPortMessage(event) {
    var data = event.data
    if (!data || typeof data !== 'object') return
    if (data.event) {
      if (data.event === 'theme' && info) {
        info.theme = data.value
        if (data.tokens) info.tokens = data.tokens
      }
      ;(listeners[data.event] || []).forEach(function (listener) {
        try {
          listener(data.value)
        } catch (error) {
          setTimeout(function () {
            throw error
          })
        }
      })
      return
    }
    var pending = waiting.get(data.id)
    if (!pending) return
    waiting.delete(data.id)
    if (data.ok) pending.resolve(data.result)
    else pending.reject(fail(data.error && data.error.code, (data.error && data.error.message) || 'The workspace refused that.'))
  }

  window.addEventListener('message', function (event) {
    // Only the page around this frame is listened to, and only once.
    if (port || event.source !== window.parent) return
    var data = event.data
    if (!data || data.mark !== MARK || data.type !== 'port' || !event.ports || !event.ports[0]) return
    port = event.ports[0]
    port.onmessage = onPortMessage
    info = data.info
    readyResolve(info)
  })

  function call(method, params) {
    return ready.then(function () {
      return new Promise(function (resolve, reject) {
        var id = nextId++
        waiting.set(id, { resolve: resolve, reject: reject })
        port.postMessage({ id: id, method: method, params: params || {} })
      })
    })
  }

  window.workspace = {
    interface: 1,
    ready: function () {
      return ready
    },
    read: function (name) {
      return call('read', { name: String(name) })
    },
    state: {
      get: function (key) {
        return call('state.get', { key: String(key) })
      },
      set: function (key, value) {
        return call('state.set', { key: String(key), value: value === undefined ? null : value })
      },
    },
    respond: function (channel, payload) {
      return call('respond', { channel: String(channel), payload: payload === undefined ? null : payload })
    },
    vote: function (poll, choice) {
      return call('vote', { poll: String(poll), choice: String(choice) })
    },
    polls: function () {
      return call('polls')
    },
    open: function (name) {
      return call('open', { name: String(name) })
    },
    resize: function (height) {
      return call('resize', { height: Number(height) })
    },
    on: function (event, listener) {
      if (!listeners[event] || typeof listener !== 'function') return function () {}
      listeners[event].push(listener)
      return function () {
        listeners[event] = listeners[event].filter(function (kept) {
          return kept !== listener
        })
      }
    },
  }

  if (window.parent === window) {
    readyReject(fail('no_host', 'This artifact is not inside the workspace viewer.'))
  } else {
    // The frame has an origin of its own, so the page around it can't be
    // named: the hello carries nothing but the fact that this frame is
    // ready, and the viewer answers only the frame it made.
    window.parent.postMessage({ mark: MARK, type: 'hello', interface: 1 }, '*')
  }
})()
