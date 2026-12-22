// A what-if over a sheet's numbers: each row's value can be nudged, and
// the total follows. The sheet itself is never changed.
start(function () {
  app.appendChild(el('h1', { text: inputs.heading }))
  if (inputs.intro) app.appendChild(el('p', { class: 'muted', text: inputs.intro }))
  var body = el('div', { class: 'stack' })
  app.appendChild(body)
  var format = new Intl.NumberFormat(undefined, { maximumFractionDigits: 2 })
  function shown(value) {
    return (inputs.unit ? inputs.unit + ' ' : '') + format.format(value)
  }

  function draw(source, saved) {
    body.textContent = ''
    if (source.state !== 'ok') {
      var why = {
        unavailable: 'You can’t see the sheet these numbers come from.',
        module_off: 'Sheets is turned off where these numbers live.',
        range_missing: 'The range these numbers came from is gone from the sheet.',
        needs_review: 'Whoever made this can no longer read the sheet. Someone who can must save it again.',
      }
      body.appendChild(notice(why[source.state] || 'The numbers can’t be read right now.', true))
      fit()
      return
    }
    var label = (inputs.labelColumn || 1) - 1
    var value = (inputs.valueColumn || 2) - 1
    var rows = source.rows
      .map(function (row) { return { label: row[label], base: row[value] } })
      .filter(function (row) { return typeof row.base === 'number' && row.label !== null && row.label !== '' })
    var factors = rows.map(function (row) {
      var kept = saved && saved[String(row.label)]
      return typeof kept === 'number' ? kept : 100
    })
    var total = el('strong', { class: 'num' })
    var change = el('span', { class: 'muted num' })
    var cells = []
    var table = el('table', {}, [
      el('thead', {}, [el('tr', {}, [
        el('th', { scope: 'col', text: 'Item' }),
        el('th', { scope: 'col', class: 'num', text: 'Now' }),
        el('th', { scope: 'col', text: 'Adjust' }),
        el('th', { scope: 'col', class: 'num', text: 'What if' }),
      ])]),
    ])
    var tbody = el('tbody', {})
    table.appendChild(tbody)

    function update() {
      var base = 0
      var next = 0
      rows.forEach(function (row, index) {
        var adjusted = (row.base * factors[index]) / 100
        base += row.base
        next += adjusted
        cells[index].textContent = shown(adjusted)
      })
      total.textContent = shown(next)
      var delta = next - base
      change.textContent = delta === 0 ? 'same as now' : (delta > 0 ? '+' : '−') + shown(Math.abs(delta)) + ' against now'
    }

    function keep() {
      var kept = {}
      rows.forEach(function (row, index) {
        if (factors[index] !== 100) kept[String(row.label)] = factors[index]
      })
      workspace.state.set('factors', kept).catch(function () {})
    }

    rows.forEach(function (row, index) {
      var cell = el('td', { class: 'num' })
      cells.push(cell)
      var percent = el('span', { class: 'muted num', text: factors[index] + '%' })
      var slider = el('input', {
        type: 'range', min: '0', max: '200', step: '5', value: String(factors[index]),
        'aria-label': 'Adjust ' + row.label,
        oninput: function () {
          factors[index] = Number(slider.value)
          percent.textContent = factors[index] + '%'
          update()
        },
        onchange: keep,
      })
      tbody.appendChild(el('tr', {}, [
        el('th', { scope: 'row', text: String(row.label) }),
        el('td', { class: 'num', text: shown(row.base) }),
        el('td', {}, [el('div', { class: 'row' }, [slider, percent])]),
        cell,
      ]))
    })
    body.appendChild(table)
    body.appendChild(el('div', { class: 'card row' }, [el('span', { text: 'Total' }), total, change]))
    body.appendChild(el('div', { class: 'row' }, [
      el('button', { type: 'button', text: 'Reset', onclick: function () {
        workspace.state.set('factors', null).catch(function () {})
        draw(source, null)
      } }),
      el('button', { type: 'button', text: 'Open the sheet', onclick: function () { workspace.open('numbers') } }),
      el('span', { class: 'muted', text: 'From ' + (source.sourceTitle || 'a sheet') + (source.sourceRange ? ', ' + source.sourceRange : '') + (source.truncated ? ' (first rows only)' : '') }),
    ]))
    update()
    fit()
  }

  function load() {
    Promise.all([workspace.read('numbers'), workspace.state.get('factors').catch(function () { return null })]).then(
      function (loaded) { draw(loaded[0], loaded[1]) },
      function (error) {
        body.textContent = ''
        body.appendChild(notice(error.message, true))
        fit()
      },
    )
  }
  workspace.on('data', load)
  load()
})
