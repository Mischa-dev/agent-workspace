// Shared by the built-in templates: reads the inputs the template was
// filled with, follows the workspace's theme, and keeps the frame as tall
// as its content.
var inputs = JSON.parse(document.getElementById('inputs').textContent)
var app = document.getElementById('app')

function el(tag, props, children) {
  var node = document.createElement(tag)
  Object.keys(props || {}).forEach(function (key) {
    if (key === 'class') node.className = props[key]
    else if (key === 'text') node.textContent = props[key]
    else if (key.indexOf('on') === 0) node.addEventListener(key.slice(2), props[key])
    else if (props[key] !== undefined && props[key] !== null) node.setAttribute(key, props[key])
  })
  ;(children || []).forEach(function (child) {
    if (child) node.appendChild(typeof child === 'string' ? document.createTextNode(child) : child)
  })
  return node
}

function applyLook(info) {
  document.documentElement.dataset.theme = info.theme === 'dark' ? 'dark' : 'light'
  var tokens = info.tokens || {}
  Object.keys(tokens).forEach(function (name) {
    if (/^[a-z-]+$/.test(name)) document.documentElement.style.setProperty('--' + name, tokens[name])
  })
}

function fit() {
  workspace.resize(Math.ceil(document.documentElement.scrollHeight))
}

function notice(text, problem) {
  return el('p', { class: problem ? 'notice problem' : 'notice', role: problem ? 'alert' : 'status', text: text })
}

function start(render) {
  workspace.ready().then(
    function (info) {
      applyLook(info)
      workspace.on('theme', function () {
        workspace.ready().then(applyLook)
      })
      render(info)
      fit()
      new ResizeObserver(fit).observe(document.body)
    },
    function () {
      app.appendChild(notice('Open this artifact in the workspace to use it.', true))
    },
  )
}
