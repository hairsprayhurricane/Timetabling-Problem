import { byId, dayNames, shortDays, lessonTypes, escapeHtml, request, showMessage, toast, formBusy, optionalText } from './ui.js'
import { attachPlanning } from './planning.js'
import { attachCollege } from './college.js'
const dateFormat = new Intl.DateTimeFormat('ru', { day: 'numeric', month: 'short', timeZone: 'UTC' })
const weekFormat = new Intl.DateTimeFormat('ru', { day: 'numeric', month: 'long', year: 'numeric', timeZone: 'UTC' })
const numbers = new Intl.NumberFormat('ru')

const state = {
  view: 'week',
  projects: null,
  project: null,
  projectBusy: false,
  slots: null,
  draft: null,
  savingWeek: false,
  rooms: null,
  roomId: null,
  versions: null,
  scheduleRequest: 0,
  showPrevious: false,
  building: false,
}

const weekTable = byId('week-table')
const newProjectDialog = byId('new-project-dialog')
const roomDialog = byId('room-dialog')
const newProjectForm = byId('new-project-form')
const roomForm = byId('room-form')

function dayOfWeek(weekStart, offset) {
  const date = new Date(`${weekStart}T00:00:00Z`)
  date.setUTCDate(date.getUTCDate() + offset)
  return date
}

function weekRange(weekStart) {
  return weekFormat.formatRange(dayOfWeek(weekStart, 0), dayOfWeek(weekStart, 6))
}

function localMonday() {
  const today = new Date()
  today.setDate(today.getDate() - (today.getDay() + 6) % 7)
  const month = String(today.getMonth() + 1).padStart(2, '0')
  const day = String(today.getDate()).padStart(2, '0')
  return `${today.getFullYear()}-${month}-${day}`
}

function clock(minutes) {
  const hours = String(Math.floor(minutes / 60)).padStart(2, '0')
  return `${hours}:${String(minutes % 60).padStart(2, '0')}`
}

function showView(view) {
  if (state.savingWeek || state.projectBusy || state.building) return
  if (view === state.view) return
  state.view = view
  for (const button of document.querySelectorAll('[data-view]')) {
    const active = button.dataset.view === view
    byId(button.dataset.view).hidden = !active
    if (active) button.setAttribute('aria-current', 'page')
    else button.removeAttribute('aria-current')
  }
  const heading = byId(`${view}-heading`)
  document.title = `Timetabling · ${heading.textContent}`
  heading.focus()
  if (view === 'rooms' && state.rooms === null) void loadRooms()
}

async function checkConnection() {
  const indicator = byId('connection')
  try {
    await request('/health')
    indicator.dataset.state = 'ok'
    indicator.lastElementChild.textContent = 'SQLite подключена'
  } catch {
    indicator.dataset.state = 'error'
    indicator.lastElementChild.textContent = 'База недоступна'
  }
}

async function loadProjects() {
  byId('startup-error').hidden = true
  byId('week-loading').hidden = false
  byId('projects-loading').hidden = false
  const connected = checkConnection()
  try {
    const [projects, current] = await Promise.all([request('/projects'), request('/projects/current')])
    state.projects = projects
    activateProject(current)
    renderProjects()
  } catch {
    byId('startup-error').hidden = false
  } finally {
    byId('week-loading').hidden = true
    byId('projects-loading').hidden = true
  }
  await connected
}

function activateProject(project) {
  state.project = project
  state.slots = null
  state.draft = null
  state.versions = null
  state.showPrevious = false
  planning.activate(project)
  if (state.rooms) renderRooms()
  byId('all-projects').hidden = !project
  byId('first-project').hidden = Boolean(project)
  byId('first-grid').hidden = Boolean(project)
  byId('project-week').hidden = !project
  if (!project) return

  byId('current-group').textContent = project.group_code
  byId('project-details').textContent =
    `${project.study_year}-й курс · Студентов: ${numbers.format(project.student_count)} · Корпус ${project.building}`
  showMessage(byId('project-extra'), [project.specialty, project.institution].filter(Boolean).join(' · '))
  byId('current-week').textContent = weekRange(project.week_start)
  void loadSlots()
  void loadSchedule()
}

async function loadSlots() {
  const id = state.project.id
  byId('retry-week').hidden = true
  showMessage(byId('week-message'))
  renderWeek()
  byId('grid-summary').textContent = 'Загружаем сетку…'
  try {
    const slots = await request(`/projects/${id}/slots`)
    if (state.project.id !== id) return
    state.slots = slots
    renderWeek()
  } catch (error) {
    if (state.project.id !== id) return
    byId('grid-summary').textContent = ''
    showMessage(byId('week-message'), error.message)
    byId('retry-week').hidden = false
  }
}

function weekSettings() {
  const days = []
  const slots = Array.from({ length: 7 }, () => [])
  for (const slot of state.slots) {
    days[slot.weekday - 1] = slot.day_enabled
    slots[slot.weekday - 1][slot.period - 1] = slot.slot_enabled
  }
  return { days, slots }
}

function weekChanged() {
  return state.draft !== null && state.slots.some((slot) =>
    slot.day_enabled !== state.draft.days[slot.weekday - 1]
      || slot.slot_enabled !== state.draft.slots[slot.weekday - 1][slot.period - 1],
  )
}

function renderWeek(focusSelector) {
  const editing = state.draft !== null
  const ready = state.slots !== null
  byId('edit-week').hidden = !ready || editing
  byId('cancel-week').hidden = !editing
  byId('cancel-week').disabled = state.savingWeek
  byId('save-week').hidden = !editing
  byId('save-week').disabled = state.savingWeek || !weekChanged()
  byId('save-week').textContent = state.savingWeek ? 'Сохраняем…' : 'Сохранить'
  byId('week-instructions').hidden = !editing
  byId('week-scroller').hidden = !ready
  byId('week-legend').hidden = !ready
  if (!ready) return
  const schedule = !editing && displayedSchedule()
  const lessons = new Map((schedule?.lessons ?? []).map(lesson => [`${lesson.weekday}:${lesson.period}`, lesson]))
  weekTable.classList.toggle('has-schedule', Boolean(schedule))
  byId('grid-heading').textContent = schedule ? 'Занятия недели' : 'Сетка пар'
  byId('week-legend').hidden = Boolean(schedule)

  const config = state.draft ?? weekSettings()
  const dayCount = config.days.filter(Boolean).length
  const pairCount = config.slots.reduce((total, periods, day) =>
    config.days[day] ? total + periods.filter(Boolean).length : total, 0)
  byId('grid-summary').textContent = `Учебных дней: ${dayCount} · Доступных пар: ${pairCount} из ${state.slots.length}`

  if (state.savingWeek) {
    for (const button of weekTable.querySelectorAll('button')) button.disabled = true
    return
  }

  const headings = shortDays.map((name, day) => {
    const date = dateFormat.format(dayOfWeek(state.project.week_start, day))
    const enabled = config.days[day]
    const text = `<span>${name}</span><small>${date}</small>`
    const heading = editing
      ? `<button type="button" class="grid-button day-toggle" data-day="${day}" aria-pressed="${enabled}" aria-label="${dayNames[day]}, ${date}">${text}</button>`
      : `<span class="day-head" aria-label="${dayNames[day]}, ${date}${enabled ? '' : ', отключён'}">${text}</span>`
    return `<th scope="col" class="${enabled ? '' : 'day-off'}">${heading}</th>`
  }).join('')

  const rows = state.slots.filter((slot) => slot.weekday === 1).map((slot) => {
    const period = slot.period - 1
    const time = `${clock(slot.start_minute)}–${clock(slot.end_minute)}`
    const cells = config.days.map((dayEnabled, day) => {
      const enabled = dayEnabled && config.slots[day][period]
      const label = `${dayNames[day]}, пара ${slot.period}`
      const lesson = lessons.get(`${day + 1}:${slot.period}`)
      const classes = dayEnabled ? (enabled ? '' : 'slot-off') : 'day-off'
      if (schedule) {
        return `<td class="${classes}">${lesson ? lessonCard(lesson) : `<span class="visually-hidden">${enabled ? 'Свободно' : 'Отключено'}</span>`}</td>`
      }
      const mark = `<span class="slot-indicator ${enabled ? 'available' : 'unavailable'}" aria-hidden="true"></span>`
      const cell = editing && dayEnabled
        ? `<button type="button" class="grid-button" data-slot="${day}:${period}" aria-pressed="${enabled}" aria-label="${label}">${mark}</button>`
        : `${mark}<span class="visually-hidden">${enabled ? 'Доступно' : 'Отключено'}</span>`
      return `<td class="${classes}">${cell}</td>`
    }).join('')
    return `<tr><th scope="row">Пара ${slot.period}<span class="time-range">${time}</span></th>${cells}</tr>`
  }).join('')

  weekTable.innerHTML = `<thead><tr><th scope="col">Время</th>${headings}</tr></thead><tbody>${rows}</tbody>`
  if (focusSelector) weekTable.querySelector(focusSelector)?.focus({ preventScroll: true })
}

byId('edit-week').addEventListener('click', () => {
  state.draft = weekSettings()
  renderWeek('[data-day="0"]')
  renderSchedule()
})

byId('cancel-week').addEventListener('click', () => {
  state.draft = null
  showMessage(byId('week-message'))
  renderWeek()
  renderSchedule()
  byId('edit-week').focus()
})

weekTable.addEventListener('click', (event) => {
  const button = event.target.closest('button')
  if (!button || state.savingWeek || !state.draft) return
  const { day, slot } = button.dataset
  if (day !== undefined) {
    state.draft.days[day] = !state.draft.days[day]
    renderWeek(`[data-day="${day}"]`)
  } else {
    const [weekday, period] = slot.split(':')
    state.draft.slots[weekday][period] = !state.draft.slots[weekday][period]
    renderWeek(`[data-slot="${slot}"]`)
  }
})

byId('save-week').addEventListener('click', async () => {
  if (!weekChanged() || state.savingWeek) return
  state.savingWeek = true
  showMessage(byId('week-message'))
  renderWeek()
  try {
    state.slots = await request(`/projects/${state.project.id}/slots`, 'PUT', state.draft)
    state.draft = null
    toast('Сетка сохранена')
    void loadSchedule()
  } catch (error) {
    showMessage(byId('week-message'), error.message)
  } finally {
    state.savingWeek = false
    renderWeek()
    renderSchedule()
    byId(state.draft ? 'save-week' : 'edit-week').focus()
  }
})

const shortageMessages = {
  no_project_slots: 'В сетке группы нет включённых пар.',
  teacher_unavailable: 'У преподавателя нет подтверждённых слотов в учебной сетке.',
  lesson_restricted: 'Допустимые слоты занятия не совпадают с доступностью преподавателя.',
  no_room_capacity: 'В корпусе 2 нет аудитории с подтверждённой вместимостью для всей группы.',
  no_room_computers: 'В подходящих по вместимости аудиториях недостаточно подтверждённых компьютерных мест.',
  room_unavailable: 'График доступных аудиторий не совпадает с допустимыми слотами занятия.',
  not_enough_slots: 'Подтверждённых слотов меньше, чем требуемых пар этой позиции.',
  competing_slots: 'Пары конкурируют за одни и те же слоты или ограничены запретом на занятия подряд.',
}

function displayedSchedule() {
  return state.showPrevious ? state.versions?.previous_complete : state.versions?.latest
}

function lessonCard(lesson) {
  return `<article class="lesson-card ${lesson.format === 'online' ? 'online' : ''}">
    <strong>${escapeHtml(lesson.subject_title)}</strong>
    <span>${lessonTypes[lesson.lesson_type]} · ${escapeHtml(lesson.teacher_name)}</span>
    <span>${escapeHtml(lesson.room_title ?? 'Онлайн')}</span>
  </article>`
}

function renderSchedule() {
  const schedule = displayedSchedule()
  const build = byId('build-schedule')
  build.disabled = state.building || Boolean(state.draft) || state.savingWeek
  build.textContent = state.building ? 'Составляем…' : schedule ? 'Пересоставить' : 'Составить расписание'
  byId('schedule-results').hidden = !schedule
  byId('schedule-status').textContent = state.building
    ? 'Подбираем время и аудитории…'
    : schedule
      ? state.showPrevious ? 'Последняя полная версия' : schedule.status === 'ready' ? 'Расписание составлено' : 'Неполный черновик'
      : 'Добавьте преподавателей и пары, чтобы составить расписание.'
  if (!schedule) return

  byId('schedule-totals').innerHTML = `
    <span>Требуется <strong>${numbers.format(schedule.required_pairs)}</strong></span>
    <span>Размещено <strong>${numbers.format(schedule.placed_pairs)}</strong></span>
    <span>Не размещено <strong>${numbers.format(schedule.unplaced_pairs)}</strong></span>`
  const switcher = byId('switch-schedule')
  switcher.hidden = !state.versions.previous_complete
  switcher.textContent = state.showPrevious ? 'Показать черновик' : 'Показать последнюю полную версию'
  showMessage(byId('schedule-warning'), [
    schedule.stale ? 'Исходные данные изменились после построения этой версии.' : '',
    schedule.search_limited ? 'Достигнут предел поиска. Возможно, при этих данных есть более полный вариант.' : '',
  ].filter(Boolean).join(' '))
  byId('schedule-unplaced').hidden = schedule.unplaced_pairs === 0
  byId('unplaced-list').innerHTML = schedule.unplaced.map((item) => `<li>
    <strong>${escapeHtml(item.subject_title)} · ${numbers.format(item.pair_count)} пар.</strong>
    ${escapeHtml(item.teacher_name)}. ${shortageMessages[item.reason] ?? 'Для этих пар не найдено назначения.'}
  </li>`).join('') || '<li>Подробности для этой версии не сохранены.</li>'

  const teacherTotals = new Map()
  for (const lesson of schedule.lessons) {
    const total = teacherTotals.get(lesson.teacher_id) ?? { teacher: lesson.teacher_name, pairs: 0 }
    total.pairs++
    teacherTotals.set(lesson.teacher_id, total)
  }
  byId('teacher-totals').hidden = teacherTotals.size === 0
  byId('teacher-total-list').innerHTML = Array.from(teacherTotals.values(), ({ teacher, pairs }) =>
    `<li>${escapeHtml(teacher)} · ${pairs} пар.</li>`).join('')
}

async function loadSchedule() {
  if (!state.project) return
  const requestId = ++state.scheduleRequest
  const id = state.project.id
  showMessage(byId('schedule-error'))
  byId('retry-schedule').hidden = true
  renderSchedule()
  try {
    const versions = await request(`/projects/${id}/schedule`)
    if (requestId !== state.scheduleRequest) return
    state.versions = versions
    state.showPrevious = state.showPrevious && Boolean(versions.previous_complete)
    renderSchedule()
    // Keep an in-progress edit and its keyboard focus while refreshing the saved version.
    if (!state.draft) renderWeek()
  } catch (error) {
    if (requestId !== state.scheduleRequest) return
    showMessage(byId('schedule-error'), error.message)
    byId('retry-schedule').hidden = false
  }
}

byId('build-schedule').addEventListener('click', async () => {
  if (!state.project || state.building || state.draft || state.savingWeek) return
  state.scheduleRequest++
  state.building = true
  showMessage(byId('schedule-error'))
  byId('retry-schedule').hidden = true
  renderSchedule()
  try {
    state.versions = await request(`/projects/${state.project.id}/schedule`, 'POST')
    state.showPrevious = false
    toast(state.versions.latest.status === 'ready' ? 'Расписание сохранено' : 'Черновик сохранён')
    renderWeek()
  } catch (error) {
    showMessage(byId('schedule-error'), error.message)
  } finally {
    state.building = false
    renderSchedule()
  }
})

byId('switch-schedule').addEventListener('click', () => {
  state.showPrevious = !state.showPrevious
  renderSchedule()
  if (!state.draft) renderWeek()
})
byId('retry-schedule').addEventListener('click', loadSchedule)

function renderProjects() {
  const list = byId('project-list')
  list.hidden = false
  list.innerHTML = state.projects.map((project) => {
    const active = project.id === state.project?.id
    return `<article class="project-row">
      <div>
        <div class="project-name"><h2>${escapeHtml(project.group_code)}</h2>${active ? '<span class="tag current">Текущий</span>' : ''}</div>
        <p>${weekRange(project.week_start)} · ${project.study_year}-й курс · Студентов: ${numbers.format(project.student_count)}</p>
      </div>
      <button type="button" class="button secondary" data-select-project="${project.id}" aria-label="Открыть проект ${escapeHtml(project.group_code)}, ${weekRange(project.week_start)}">Открыть <span aria-hidden="true">→</span></button>
    </article>`
  }).join('') || '<p class="empty-list">Сохранённых проектов пока нет.</p>'
}

byId('project-list').addEventListener('click', async (event) => {
  const button = event.target.closest('[data-select-project]')
  if (!button || state.projectBusy) return
  const id = Number(button.dataset.selectProject)
  if (id === state.project?.id) {
    showView('week')
    return
  }
  if (weekChanged() && !window.confirm('Открыть другой проект и сбросить изменения сетки?')) return

  state.projectBusy = true
  button.disabled = true
  showMessage(byId('projects-message'))
  try {
    activateProject(await request(`/projects/${id}/select`, 'PUT'))
    renderProjects()
  } catch (error) {
    showMessage(byId('projects-message'), error.message)
    return
  } finally {
    state.projectBusy = false
    button.disabled = false
  }
  showView('week')
})

for (const dialog of document.querySelectorAll('dialog')) {
  dialog.addEventListener('click', (event) => {
    if (event.target.closest('[data-close-dialog]')) dialog.close()
  })
  dialog.addEventListener('cancel', (event) => {
    if (dialog.querySelector('form').getAttribute('aria-busy') === 'true') event.preventDefault()
  })
}

document.querySelectorAll('[data-new-project]').forEach((button) => {
  button.addEventListener('click', () => {
    if (state.projectBusy) return
    if (weekChanged() && !window.confirm('Создать новый проект и сбросить изменения сетки?')) return
    newProjectForm.reset()
    newProjectForm.elements.week_start.value = localMonday()
    newProjectForm.elements.group_code.setCustomValidity('')
    byId('week-start').setCustomValidity('')
    showMessage(newProjectForm.querySelector('.form-error'))
    newProjectDialog.showModal()
  })
})

newProjectForm.addEventListener('input', (event) => {
  event.target.setCustomValidity('')
})

newProjectForm.addEventListener('submit', async (event) => {
  event.preventDefault()
  if (state.projectBusy) return
  const values = new FormData(newProjectForm)
  const group = values.get('group_code').trim()
  const weekStart = values.get('week_start')
  if (!group || dayOfWeek(weekStart, 0).getUTCDay() !== 1) {
    const field = group ? byId('week-start') : newProjectForm.elements.group_code
    field.setCustomValidity(group ? 'Укажите дату понедельника.' : 'Укажите код группы.')
    field.reportValidity()
    return
  }

  const message = newProjectForm.querySelector('.form-error')
  state.projectBusy = true
  formBusy(newProjectForm, true, 'Создаём…')
  showMessage(message)
  try {
    const project = await request('/projects', 'POST', {
      group_code: group,
      study_year: Number(values.get('study_year')),
      student_count: Number(values.get('student_count')),
      week_start: weekStart,
      specialty: optionalText(values.get('specialty')),
      institution: optionalText(values.get('institution')),
    })
    state.projects = [project, ...(state.projects ?? [])]
    newProjectDialog.close()
    activateProject(project)
    renderProjects()
    toast('Проект создан')
  } catch (error) {
    showMessage(message, error.message)
    return
  } finally {
    state.projectBusy = false
    formBusy(newProjectForm, false, 'Создать проект')
  }
  showView('week')
  byId('week-heading').focus()
})

async function loadRooms() {
  byId('rooms-error').hidden = true
  byId('retry-rooms').hidden = true
  byId('room-summary').textContent = 'Загружаем аудитории…'
  try {
    state.rooms = await request('/rooms')
    renderRooms()
  } catch {
    byId('room-summary').textContent = ''
    byId('rooms-error').hidden = false
    byId('retry-rooms').hidden = false
  }
}

function renderRooms() {
  if (!state.rooms) return
  const query = byId('room-search').value.trim().toLocaleLowerCase('ru')
  const rooms = state.rooms.filter((room) => room.title.toLocaleLowerCase('ru').includes(query))
  const confirmed = state.rooms.filter((room) => room.capacity !== null).length
  byId('room-summary').textContent = query
    ? `Найдено аудиторий: ${rooms.length}`
    : `Аудиторий: ${state.rooms.length} · Вместимость подтверждена: ${confirmed}`
  byId('rooms-scroller').hidden = false
  byId('room-list').innerHTML = rooms.map((room) => `<tr>
    <th scope="row">${escapeHtml(room.title)}</th>
    ${roomValue(room.capacity, 'Не указана')}
    ${roomValue(room.computer_seats, 'Не указаны')}
    ${roomValue(room.floor, '—')}
    <td><div class="room-actions">
      ${state.project ? `<button type="button" class="button secondary" data-room-availability="${room.id}" aria-label="Доступность ${escapeHtml(room.title)}">Доступность</button>` : ''}
      <button type="button" class="button secondary" data-edit-room="${room.id}" aria-label="Изменить ${escapeHtml(room.title)}">Изменить</button>
    </div></td>
  </tr>`).join('') || '<tr><td class="empty-list" colspan="5">Аудитории не найдены.</td></tr>'
}

function roomValue(value, unknown) {
  return value === null
    ? `<td class="unknown">${unknown}</td>`
    : `<td>${numbers.format(value)}</td>`
}

byId('room-list').addEventListener('click', (event) => {
  const availability = event.target.closest('[data-room-availability]')
  if (availability) {
    void planning.openRoom(state.rooms.find((entry) => entry.id === Number(availability.dataset.roomAvailability)))
    return
  }
  const button = event.target.closest('[data-edit-room]')
  if (!button) return
  const room = state.rooms.find((entry) => entry.id === Number(button.dataset.editRoom))
  state.roomId = room.id
  byId('room-heading').textContent = room.title
  for (const field of ['capacity', 'computer_seats', 'floor', 'notes']) {
    roomForm.elements[field].value = room[field] ?? ''
  }
  showMessage(roomForm.querySelector('.form-error'))
  roomDialog.showModal()
})

roomForm.addEventListener('submit', async (event) => {
  event.preventDefault()
  if (roomForm.getAttribute('aria-busy') === 'true') return
  const values = new FormData(roomForm)
  const numeric = (field) => values.get(field) === '' ? null : Number(values.get(field))
  const message = roomForm.querySelector('.form-error')
  formBusy(roomForm, true, 'Сохраняем…')
  showMessage(message)
  try {
    const room = await request(`/rooms/${state.roomId}`, 'PUT', {
      capacity: numeric('capacity'),
      computer_seats: numeric('computer_seats'),
      floor: numeric('floor'),
      notes: optionalText(values.get('notes')),
    })
    state.rooms = state.rooms.map((entry) => entry.id === room.id ? room : entry)
    roomDialog.close()
    renderRooms()
    byId('room-list').querySelector(`[data-edit-room="${room.id}"]`)?.focus()
    toast('Характеристики аудитории сохранены')
    void loadSchedule()
  } catch (error) {
    showMessage(message, error.message)
  } finally {
    formBusy(roomForm, false, 'Сохранить')
  }
})

document.querySelectorAll('[data-view], [data-go]').forEach((button) => {
  button.addEventListener('click', () => showView(button.dataset.view ?? button.dataset.go))
})
byId('room-search').addEventListener('input', renderRooms)
byId('retry-rooms').addEventListener('click', loadRooms)
byId('retry-week').addEventListener('click', loadSlots)
byId('retry-startup').addEventListener('click', loadProjects)
window.addEventListener('beforeunload', (event) => {
  if (weekChanged()) {
    event.preventDefault()
    event.returnValue = true
  }
})
const planning = attachPlanning({ groupSlots: () => state.slots ?? [], onChanged: loadSchedule })
void attachCollege(() => { if (state.view === 'week') showView('college') })
void loadProjects()
