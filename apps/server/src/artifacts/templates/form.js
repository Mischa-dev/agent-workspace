// A short form; each submission is one response.
start(function (info) {
  app.appendChild(el('h1', { text: inputs.heading }))
  if (inputs.intro) app.appendChild(el('p', { class: 'muted', text: inputs.intro }))
  var form = el('form', { class: 'stack', novalidate: '' })
  var status = el('div', {})
  var controls = {}
  inputs.fields.forEach(function (field) {
    var control
    if (field.type === 'long_text') control = el('textarea', { maxlength: '4000' })
    else if (field.type === 'choice') {
      control = el('select', {}, [el('option', { value: '', text: 'Choose' })].concat(
        (field.options || []).map(function (option) { return el('option', { value: option, text: option }) }),
      ))
    } else control = el('input', { type: field.type === 'number' ? 'number' : 'text', maxlength: '500', step: 'any' })
    control.id = 'field-' + field.id
    if (field.required) control.setAttribute('aria-required', 'true')
    controls[field.id] = control
    form.appendChild(el('label', { for: control.id }, [field.label + (field.required ? '' : ' (optional)'), control]))
  })
  var send = el('button', { type: 'submit', class: 'primary', text: inputs.submitLabel || 'Send' })
  form.appendChild(el('div', { class: 'row' }, [send]))
  app.appendChild(form)
  app.appendChild(status)
  if (!info.collecting) {
    send.disabled = true
    status.appendChild(notice('This form takes responses once the artifact is kept.'))
  }

  // The form element can't submit anywhere (the frame allows no forms), so
  // the button's click sends the response.
  send.addEventListener('click', function (event) {
    event.preventDefault()
    status.textContent = ''
    var payload = {}
    var missing = null
    inputs.fields.forEach(function (field) {
      var raw = controls[field.id].value.trim()
      if (!raw) {
        if (field.required && !missing) missing = field
        return
      }
      payload[field.id] = field.type === 'number' ? Number(raw) : raw
    })
    if (missing) {
      status.appendChild(notice('Fill in “' + missing.label + '”.', true))
      controls[missing.id].focus()
      fit()
      return
    }
    send.disabled = true
    workspace.respond('responses', payload).then(
      function () {
        form.hidden = true
        status.appendChild(notice(inputs.thanks || 'Thanks. Your response was sent.'))
        fit()
      },
      function (error) {
        send.disabled = false
        status.appendChild(notice(error.message, true))
        fit()
      },
    )
  })
})
