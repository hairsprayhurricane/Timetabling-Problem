export const byId = (id) => document.getElementById(id)
export const dayNames = ['Понедельник', 'Вторник', 'Среда', 'Четверг', 'Пятница', 'Суббота', 'Воскресенье']
export const shortDays = ['Пн', 'Вт', 'Ср', 'Чт', 'Пт', 'Сб', 'Вс']
export const lessonTypes = { lecture: 'Лекция', practice: 'Практика', lab: 'Лабораторная' }

const errors = {
  college_stale: 'Расписание изменилось. Нажмите «Построить расписание» ещё раз.',
  college_staffing: 'Проверьте преподавателей и доступность в таблице. Для одного преподавателя нельзя указать разные часы в нескольких строках.',
  college_slot: 'В это время занятие проводить нельзя.',
  college_teacher: 'Выберите преподавателя, который ведёт эту дисциплину.',
  college_teacher_unavailable: 'Преподаватель недоступен на этой паре.',
  college_teacher_busy: 'У преподавателя в это время другая пара.',
  college_group_busy: 'У одной из групп в это время другая пара.',
  college_room_busy: 'Аудитория занята другой группой.',
  college_room: 'Аудитория недоступна или не подходит по местам и оборудованию.',
  college_gap: 'Перенос создаст окно в две пары или больше у группы или преподавателя.',
  invalid_week: 'Укажите дату понедельника.',
  invalid_project: 'Проверьте код группы, число студентов и курс.',
  project_not_found: 'Проект не найден.',
  room_not_found: 'Аудитория не найдена.',
  invalid_room: 'Вместимость и количество компьютеров должны быть неотрицательными числами.',
  slot_in_use: 'В отключаемых слотах есть занятия активного расписания.',
  invalid_teacher: 'Укажите имя преподавателя из этого проекта.',
  teacher_not_found: 'Преподаватель не найден.',
  invalid_workload: 'Проверьте дисциплину, число пар, формат и необходимое оборудование.',
  workload_not_found: 'Позиция нагрузки не найдена.',
  invalid_slots: 'Проверьте выбранные дни и пары.',
  empty_workload: 'Добавьте хотя бы одну позицию нагрузки.',
  schedule_failed: 'Произошла ошибка при составлении расписания. Повторите попытку.',
}

export function escapeHtml(value) {
  return String(value).replace(/[&<>"']/g, (character) => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;',
  })[character])
}

export async function request(path, method = 'GET', body, timeout = 10000) {
  const options = { method, cache: 'no-store', signal: AbortSignal.timeout(timeout) }
  if (body !== undefined) {
    options.headers = { 'Content-Type': 'application/json' }
    options.body = JSON.stringify(body)
  }
  let response
  try {
    response = await fetch('/api' + path, options)
  } catch {
    throw new Error('Сервер не ответил. Проверьте, запущен ли Timetabling.')
  }
  const data = await response.json().catch(() => undefined)
  if (!response.ok || data === undefined) {
    throw new Error(errors[data?.error] ?? 'Не удалось выполнить запрос. Повторите попытку.')
  }
  return data
}

export function showMessage(element, message = '') {
  element.textContent = message
  element.hidden = !message
}

let toastTimer
export function toast(message) {
  const element = byId('toast')
  element.textContent = message
  clearTimeout(toastTimer)
  toastTimer = setTimeout(() => { element.textContent = '' }, 3800)
}

export function formBusy(form, busy, submitLabel) {
  form.setAttribute('aria-busy', String(busy))
  for (const button of form.querySelectorAll('button')) button.disabled = busy
  form.querySelector('[type="submit"]').textContent = submitLabel
}

export function optionalText(value) {
  return value.trim() || null
}
