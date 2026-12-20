// A starting point: replace this file with your own script.
start(function (info) {
  app.appendChild(el('h1', { text: inputs.heading }))
  app.appendChild(el('p', { class: 'muted', text: inputs.body || 'Edit index.html and app.js to make this yours.' }))
})
