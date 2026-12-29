import { byId, dayNames, shortDays, lessonTypes, escapeHtml, request, showMessage, toast, formBusy, optionalText } from './ui.js'

export function attachPlanning({ groupSlots, onChanged }) {
  const form = byId('planning-form')
  const dialog = byId('planning-dialog')
  const fields = form.elements
  const table = byId('availability-table')
  let project = null
  let data = null
  let editor = null
  let loading = null

  function activate(nextProject) {
    project = nextProject
    data = null
    loading = null
    byId('planning-empty').hidden = Boolean(project)
    byId('planning-content').hidden = true
    byId('retry-planning').hidden = true
    showMessage(byId('planning-error'))
    if (project) void load()
  }

  function load() {
    if (!project) return Promise.resolve(null)
    if (loading) return loading
    const activeProject = project
    byId('retry-planning').hidden = true
    showMessage(byId('planning-error'))
    loading = request(`/projects/${project.id}/planning`).then((result) => {
      if (project !== activeProject) return null
      data = result
      render()
      return result
    }).catch((error) => {
      if (project === activeProject) {
        showMessage(byId('planning-error'), error.message)
        byId('retry-planning').hidden = false
      }
      return null
    }).finally(() => {
      if (project === activeProject) loading = null
    })
    return loading
  }

  function render() {
    byId('planning-content').hidden = false
    byId('planning-project').textContent = `${project.group_code} · Неделя с ${project.week_start.split('-').reverse().join('.')}`
    byId('teacher-list').innerHTML = data.teachers.map((teacher) => `<article class="project-row planning-row">
      <div><h2>${escapeHtml(teacher.name)}</h2><p>Доступных слотов: ${teacher.available_slots.length}</p>
        ${teacher.notes ? `<p>${escapeHtml(teacher.notes)}</p>` : ''}</div>
      <button type="button" class="button secondary" data-edit-teacher="${teacher.id}" aria-label="Изменить доступность: ${escapeHtml(teacher.name)}">Изменить</button>
    </article>`).join('') || '<p class="empty-list">Добавьте преподавателя и отметьте доступное время.</p>'
    const required = data.workload.reduce((total, work) => total + work.required_pairs, 0)
    byId('workload-summary').textContent = data.teachers.length ? `Требуемых пар: ${required}` : 'Сначала добавьте преподавателя.'
    byId('add-workload').disabled = data.teachers.length === 0
    byId('workload-list').innerHTML = data.workload.map((work) => `<article class="project-row planning-row">
      <div><h2>${escapeHtml(work.subject_title)} <span class="tag">${work.required_pairs} пар.</span></h2>
        <p>${escapeHtml(work.teacher_name)} · ${lessonTypes[work.lesson_type]} · ${work.format === 'online' ? 'Онлайн' : 'Очно'}${work.min_computer_seats ? ` · Компьютеров: ${work.min_computer_seats}` : ''}</p>
        ${work.avoid_consecutive || work.allowed_slots !== null ? `<p>${[
          work.avoid_consecutive ? 'Без пар подряд' : '',
          work.allowed_slots !== null ? `Разрешённых слотов: ${work.allowed_slots.length}` : '',
        ].filter(Boolean).join(' · ')}</p>` : ''}
      </div>
      <div class="actions">
        <button type="button" class="button secondary" data-edit-work="${work.id}">Изменить</button>
        <button type="button" class="button secondary danger" data-remove-work="${work.id}">Удалить</button>
      </div>
    </article>`).join('') || '<p class="empty-list">Укажите дисциплины, формат занятий и количество пар.</p>'
  }

  function open(type, record) {
    if (!data || dialog.open || !project) return
    const mode = {
      teacher: record ? 'Преподаватель' : 'Новый преподаватель',
      room: record?.title,
      work: record ? 'Изменить недельную нагрузку' : 'Добавить дисциплину на неделю',
    }[type]
    editor = {
      type, id: record?.id,
      slots: new Set(type === 'teacher' ? record?.available_slots : type === 'work' ? record?.allowed_slots : data.room_availability[record.id]),
    }
    form.reset()
    for (const [id, enabled] of [['teacher-fields', type === 'teacher'], ['workload-fields', type === 'work']]) {
      const fieldset = byId(id)
      fieldset.hidden = !enabled
      fieldset.disabled = !enabled
    }
    showMessage(byId('planning-form-error'))
    byId('planning-editor-heading').textContent = mode
    byId('planning-editor-subtitle').textContent = `${project.group_code} · Неделя с ${project.week_start.split('-').reverse().join('.')}`
    if (type === 'teacher') {
      fields.teacher_name.value = record?.name ?? ''
      fields.teacher_notes.value = record?.notes ?? ''
    }
    if (type === 'work') {
      fields.teacher_id.replaceChildren(...data.teachers.map((teacher) => new Option(teacher.name, teacher.id)))
      byId('known-subjects').replaceChildren(...Array.from(new Set(data.workload.map((work) => work.subject_title)), (title) => {
        const option = document.createElement('option')
        option.value = title
        return option
      }))
      fields.subject_title.value = record?.subject_title ?? ''
      fields.teacher_id.value = record?.teacher_id ?? data.teachers[0].id
      fields.lesson_type.value = record?.lesson_type ?? 'lecture'
      fields.format.value = record?.format ?? 'in_person'
      fields.required_pairs.value = record?.required_pairs ?? 1
      fields.min_computer_seats.value = record?.min_computer_seats ?? 0
      fields.avoid_consecutive.checked = record?.avoid_consecutive ?? false
      fields.restrict_slots.checked = record?.allowed_slots != null
    }
    byId('availability-heading').textContent = type === 'work' ? 'Допустимые дни и пары' : 'Доступность на неделю'
    byId('availability-help').textContent = type === 'work'
      ? 'Отметьте слоты, в которые можно поставить эту позицию нагрузки.'
      : 'Отметьте подтверждённые слоты. Занятые или неподтверждённые оставьте пустыми.'
    toggleFields()
    renderSlots()
    dialog.showModal()
    if (type !== 'room') (type === 'teacher' ? fields.teacher_name : fields.subject_title).focus()
  }

  function toggleFields() {
    const online = fields.format.value === 'online'
    byId('computer-input').hidden = online
    fields.min_computer_seats.disabled = online
    byId('availability-fields').hidden = editor.type === 'work' && !fields.restrict_slots.checked
  }

  function renderSlots(focus) {
    const enabled = new Set(groupSlots().filter(slot => slot.enabled).map(slot => (slot.weekday - 1) * 7 + slot.period - 1))
    byId('use-group-slots').disabled = enabled.size === 0
    byId('availability-count').textContent = `Отмечено: ${editor.slots.size}`
    const heads = shortDays.map((name, day) => {
      const all = Array.from({ length: 7 }, (_, period) => day * 7 + period).every(slot => editor.slots.has(slot))
      return `<th scope="col"><button type="button" data-availability-day="${day}" aria-pressed="${all}" aria-label="Все пары: ${dayNames[day]}">${name}</button></th>`
    }).join('')
    const rows = Array.from({ length: 7 }, (_, period) => {
      const cells = dayNames.map((day, weekday) => {
        const slot = weekday * 7 + period
        const checked = editor.slots.has(slot)
        return `<td><button type="button" class="${enabled.has(slot) ? '' : 'outside-week'}" data-availability-slot="${slot}"
          aria-label="${day}, пара ${period + 1}" aria-pressed="${checked}"><span aria-hidden="true">${checked ? '✓' : '·'}</span></button></td>`
      }).join('')
      return `<tr><th scope="row">${period + 1}</th>${cells}</tr>`
    }).join('')
    table.innerHTML = `<thead><tr><th scope="col">№</th>${heads}</tr></thead><tbody>${rows}</tbody>`
    if (focus) table.querySelector(focus)?.focus({ preventScroll: true })
  }

  async function save(event) {
    event.preventDefault()
    if (form.getAttribute('aria-busy') === 'true') return
    const slots = [...editor.slots].sort((a, b) => a - b)
    let path
    let payload
    if (editor.type === 'teacher') {
      path = 'teachers'
      payload = { name: fields.teacher_name.value.trim(), notes: optionalText(fields.teacher_notes.value), available_slots: slots }
    } else if (editor.type === 'room') {
      path = `rooms/${editor.id}/availability`
      payload = { available_slots: slots }
    } else {
      path = 'workload'
      payload = {
        subject_title: fields.subject_title.value.trim(),
        teacher_id: Number(fields.teacher_id.value),
        lesson_type: fields.lesson_type.value,
        format: fields.format.value,
        required_pairs: Number(fields.required_pairs.value),
        min_computer_seats: fields.format.value === 'online' ? 0 : Number(fields.min_computer_seats.value),
        avoid_consecutive: fields.avoid_consecutive.checked,
        allowed_slots: fields.restrict_slots.checked ? slots : null,
      }
    }
    if (editor.type !== 'room' && editor.id) path += `/${editor.id}`
    const message = byId('planning-form-error')
    formBusy(form, true, 'Сохраняем…')
    showMessage(message)
    try {
      await request(`/projects/${project.id}/${path}`, editor.id ? 'PUT' : 'POST', payload)
      dialog.close()
      toast('Данные сохранены')
      await load()
      onChanged()
    } catch (error) {
      showMessage(message, error.message)
    } finally {
      formBusy(form, false, 'Сохранить')
      if (dialog.open) renderSlots()
    }
  }

  byId('retry-planning').addEventListener('click', load)
  byId('add-teacher').addEventListener('click', () => open('teacher'))
  byId('add-workload').addEventListener('click', () => open('work'))
  byId('teacher-list').addEventListener('click', (event) => {
    const button = event.target.closest('[data-edit-teacher]')
    if (button) open('teacher', data.teachers.find(teacher => teacher.id === Number(button.dataset.editTeacher)))
  })
  byId('workload-list').addEventListener('click', async (event) => {
    const edit = event.target.closest('[data-edit-work]')
    if (edit) open('work', data.workload.find(work => work.id === Number(edit.dataset.editWork)))
    const remove = event.target.closest('[data-remove-work]')
    if (!remove || !window.confirm('Удалить эту позицию из нагрузки недели?')) return
    remove.disabled = true
    try {
      await request(`/projects/${project.id}/workload/${remove.dataset.removeWork}`, 'DELETE')
      await load()
      onChanged()
      toast('Позиция удалена')
    } catch (error) {
      showMessage(byId('planning-error'), error.message)
    } finally {
      remove.disabled = false
    }
  })
  fields.format.addEventListener('change', toggleFields)
  fields.restrict_slots.addEventListener('change', toggleFields)
  fields.subject_title.addEventListener('change', () => {
    const work = data.workload.find(work => work.subject_title === fields.subject_title.value.trim())
    if (work) fields.avoid_consecutive.checked = work.avoid_consecutive
  })
  byId('computers-for-all').addEventListener('click', () => { fields.min_computer_seats.value = project.student_count })
  byId('use-group-slots').addEventListener('click', () => {
    editor.slots = new Set(groupSlots().filter(slot => slot.enabled).map(slot => (slot.weekday - 1) * 7 + slot.period - 1))
    renderSlots()
  })
  byId('clear-availability').addEventListener('click', () => { editor.slots.clear(); renderSlots() })
  table.addEventListener('click', (event) => {
    const slot = event.target.closest('[data-availability-slot]')
    const day = event.target.closest('[data-availability-day]')
    if (slot) {
      const id = Number(slot.dataset.availabilitySlot)
      if (!editor.slots.delete(id)) editor.slots.add(id)
      renderSlots(`[data-availability-slot="${id}"]`)
    }
    if (day) {
      const id = Number(day.dataset.availabilityDay)
      const all = day.getAttribute('aria-pressed') === 'true'
      for (let period = 0; period < 7; period++) {
        if (all) editor.slots.delete(id * 7 + period)
        else editor.slots.add(id * 7 + period)
      }
      renderSlots(`[data-availability-day="${id}"]`)
    }
  })
  form.addEventListener('submit', save)

  return {
    activate,
    async openRoom(room) {
      if (data || await load()) open('room', room)
      else if (project) toast('Не удалось загрузить доступность аудитории')
    },
  }
}
