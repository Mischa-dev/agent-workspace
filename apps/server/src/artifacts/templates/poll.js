// One question, one vote for each person.
start(function (info) {
  var list = el('div', { class: 'stack', role: 'group', 'aria-label': inputs.question })
  var status = el('div', {})
  app.appendChild(el('h1', { text: inputs.question }))
  if (inputs.detail) app.appendChild(el('p', { class: 'muted', text: inputs.detail }))
  app.appendChild(list)
  app.appendChild(status)

  function draw(poll) {
    list.textContent = ''
    var total = poll.total || 0
    inputs.choices.forEach(function (choice) {
      var count = poll.tally ? poll.tally[choice.id] || 0 : null
      var picked = poll.myChoice === choice.id
      var button = el(
        'button',
        {
          type: 'button',
          'aria-pressed': picked ? 'true' : 'false',
          disabled: poll.canVote ? null : '',
          onclick: function () {
            vote(choice.id)
          },
        },
        [
          el('div', { class: 'row' }, [
            el('span', { text: choice.label }),
            count === null ? null : el('span', { class: 'muted num', text: count + (count === 1 ? ' vote' : ' votes') }),
          ]),
          count === null
            ? null
            : el('div', { class: 'bar', 'aria-hidden': 'true' }, [
                el('span', { style: 'width:' + (total ? Math.round((count / total) * 100) : 0) + '%' }),
              ]),
        ],
      )
      list.appendChild(button)
    })
    status.textContent = ''
    if (!info.collecting) status.appendChild(notice('Voting opens once this artifact is kept.'))
    else if (poll.myChoice && !poll.canVote) status.appendChild(notice('Your vote is in.'))
    else if (poll.myChoice) status.appendChild(notice('Your vote is in. You can change it.'))
    fit()
  }

  function load() {
    return workspace.polls().then(function (polls) {
      draw(polls.filter(function (poll) { return poll.id === 'choice' })[0] || { canVote: false })
    })
  }

  function vote(choice) {
    workspace.vote('choice', choice).then(load, function (error) {
      status.textContent = ''
      status.appendChild(notice(error.message, true))
      fit()
    })
  }

  // Someone else voted: the counts follow.
  workspace.on('data', load)
  load()
})
