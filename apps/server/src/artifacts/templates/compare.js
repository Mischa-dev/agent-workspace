// Alternatives side by side, with a vote and room for a note.
start(function (info) {
  app.appendChild(el('h1', { text: inputs.heading }))
  if (inputs.intro) app.appendChild(el('p', { class: 'muted', text: inputs.intro }))
  var list = el('div', { class: 'stack' })
  var status = el('div', {})
  app.appendChild(list)
  app.appendChild(status)

  function draw(poll) {
    list.textContent = ''
    inputs.options.forEach(function (option) {
      var count = poll && poll.tally ? poll.tally[option.id] || 0 : null
      var picked = poll && poll.myChoice === option.id
      list.appendChild(el('section', { class: 'card stack' }, [
        el('h2', { text: option.title }),
        option.description ? el('p', { class: 'muted', text: option.description }) : null,
        option.image ? el('img', { src: option.image, alt: option.imageAlt || option.title }) : null,
        inputs.vote === false ? null : el('div', { class: 'row' }, [
          el('button', {
            type: 'button',
            class: picked ? 'primary' : '',
            'aria-pressed': picked ? 'true' : 'false',
            disabled: poll && poll.canVote ? null : '',
            text: picked ? 'Your pick' : 'Pick this one',
            onclick: function () {
              workspace.vote('pick', option.id).then(load, function (error) {
                status.textContent = ''
                status.appendChild(notice(error.message, true))
                fit()
              })
            },
          }),
          count === null ? null : el('span', { class: 'muted num', text: count + (count === 1 ? ' pick' : ' picks') }),
        ]),
      ]))
    })
    fit()
  }

  function load() {
    if (inputs.vote === false) return draw(null)
    return workspace.polls().then(function (polls) {
      draw(polls.filter(function (poll) { return poll.id === 'pick' })[0] || { canVote: false })
    })
  }

  if (inputs.notes !== false) {
    var note = el('textarea', { id: 'note', maxlength: '2000' })
    var send = el('button', { type: 'button', class: 'primary', text: 'Send note', disabled: info.collecting ? null : '' })
    send.addEventListener('click', function () {
      var text = note.value.trim()
      status.textContent = ''
      if (!text) {
        status.appendChild(notice('Write a note first.', true))
        note.focus()
        return fit()
      }
      send.disabled = true
      workspace.respond('notes', { note: text }).then(
        function () {
          note.value = ''
          send.disabled = false
          status.appendChild(notice('Your note was sent.'))
          fit()
        },
        function (error) {
          send.disabled = false
          status.appendChild(notice(error.message, true))
          fit()
        },
      )
    })
    app.insertBefore(el('div', { class: 'stack' }, [el('label', { for: 'note' }, ['A note for whoever decides (optional)', note]), el('div', { class: 'row' }, [send])]), status)
  }
  if (!info.collecting) status.appendChild(notice('Picks and notes open once this artifact is kept.'))
  // Someone else picked: the counts follow.
  workspace.on('data', load)
  load()
})
