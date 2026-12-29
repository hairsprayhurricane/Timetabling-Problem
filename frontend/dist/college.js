import { scheduleExcel } from './college-excel.js'
import { staffingChanges, staffingRows } from './college-staffing.js'
import { byId, dayNames, escapeHtml, request, showMessage, toast } from './ui.js'

const days = dayNames.slice(0, 5)
const intervals = ['Резерв', '08:30–09:50', '10:00–11:20', '11:50–13:10', '13:20–14:40', '14:50–16:10', '16:20–17:40', '17:50–19:10']
const option = (value, label) => `<option value="${value}">${escapeHtml(label)}</option>`

function dayList(slots) {
  return [...new Set(slots.map((slot) => Math.floor(slot / 8)))].map((day) => days[day].toLowerCase()).join(', ')
}

function explain(reason, lesson, teachers, groups) {
  const allowed = dayList(lesson.slots)
  const names = lesson.teachers.filter((id) => !teachers[id].name.includes(' или ')).map((id) => teachers[id].name).join(', ')
  if (reason === 'college_teacher') return lesson.clarification || 'Укажите преподавателя для этой дисциплины и группы.'
  if (reason === 'college_teacher_unavailable') {
    const available = lesson.teachers.map((id) => `${teachers[id].name}: ${dayList(teachers[id].slots) || 'нет доступных дней'}`).join(' · ')
    const volume = lesson.source === 'Предметы!E40' ? ' В таблице стоит 8 пар на группу: проверьте недельный объём.' : ''
    return `Занятие можно провести ${allowed ? `в следующие дни: ${allowed}` : 'после подтверждения допустимого времени'}. Доступность преподавателя: ${available}. Уточните другой день или преподавателя.${volume}`
  }
  if (reason === 'college_room') {
    const count = lesson.groups.reduce((sum, id) => sum + groups[id].students, 0)
    return `Подтвердите доступную аудиторию на ${count} мест${lesson.kind === 'NO_PC' ? '' : ` класса ${lesson.kind}`}.`
  }
  if (reason === 'placed_review') return lesson.clarification
  if (lesson.source === 'Предметы!E88') {
    return `В графике занятия ограничены вторником${names ? ` (${names})` : ''}. Уточните другой день или подтвердите, какие группы можно объединить на эту дисциплину.`
  }
  if (new Set(lesson.slots.map((slot) => Math.floor(slot / 8))).size === 1) {
    return `Свободный слот на этот день не найден${names ? ` (${names})` : ''}. Уточните, возможен ли другой день, другой преподаватель или поток для групп.`
  }
  return `При текущих ограничениях свободный слот не найден${names ? ` (${names})` : ''}. Уточните дополнительные доступные пары преподавателя или допустимый перенос соседних занятий.`
}

export async function attachCollege(open) {
  const view = byId('college-view')
  const person = byId('college-person')
  const monday = byId('college-monday')
  const week = byId('college-week')
  const grid = byId('college-grid')
  const complete = byId('college-complete')
  const excel = byId('college-excel')
  const staffingForm = byId('college-staffing-form')
  const staffingImport = byId('college-staffing-import')
  let template

  async function load() {
    try {
      const saved = await request('/college/template')
      if (!saved) return false
      template = saved
      showMessage(byId('college-error'))
      return true
    } catch (error) {
      showMessage(byId('college-error'), error.message)
      return false
    }
  }

  function people() {
    const previous = person.value
    person.innerHTML = template.catalog[view.value].map((entry, index) => option(index, entry.code ?? entry.name)).join('')
    if (previous !== '' && Number(previous) < person.options.length) person.value = previous
    render()
  }

  function selected(assignment, id, type = view.value) {
    return type === 'groups' ? template.catalog.lessons[assignment.lesson].groups.includes(id) : assignment.teacher === id
  }

  function dateLabel(day) {
    const date = new Date(`${monday.value}T00:00:00Z`)
    if (!Number.isFinite(date.getTime()) || date.getUTCDay() !== 1) return ''
    date.setUTCDate(date.getUTCDate() + 7 * Number(week.value) + day)
    return date.toLocaleDateString('ru', { day: 'numeric', month: 'short', timeZone: 'UTC' })
  }

  function lessonLabels(assignment, type) {
    const { groups, rooms, teachers, lessons } = template.catalog
    const lesson = lessons[assignment.lesson]
    return [lesson.subject, type === 'groups' ? teachers[assignment.teacher].name : lesson.groups.map((g) => groups[g].code).join(', '),
      assignment.room === null ? 'Онлайн' : rooms[assignment.room].name]
  }

  function clarifications(id, forGroup = true) {
    const { groups, lessons, teachers } = template.catalog
    const items = new Map()
    const belongs = (lesson) => (forGroup ? lesson.groups : lesson.teachers).includes(id)
    function add(index, reason) {
      const lesson = lessons[index]
      const question = explain(reason, lesson, teachers, groups)
      const key = [lesson.subject, lesson.source, lesson.teacher_source, reason, question].join('\0')
      if (!items.has(key)) items.set(key, { lesson, reason, question, indexes: [] })
      items.get(key).indexes.push(index)
    }
    template.remaining.forEach(({lesson, reason}) => {
      if (belongs(lessons[lesson])) add(lesson, reason)
    })
    template.assignments.forEach(({lesson, teacher}) => {
      if (lessons[lesson].clarification && (forGroup ? belongs(lessons[lesson]) : id === teacher)) add(lesson, 'placed_review')
    })
    return [...items.values()]
  }

  function render() {
    const id = Number(person.value)
    const { groups, rooms, teachers, lessons, warnings } = template.catalog
    const forGroup = view.value === 'groups'
    const entry = forGroup ? groups[id] : teachers[id]
    if (!entry) return
    const assigned = new Map(template.assignments.filter((a) => selected(a, id)).map((a) => [a.slot, a]))
    const items = clarifications(id, forGroup)
    const remaining = items.filter((item) => item.reason !== 'placed_review').reduce((n, item) => n + item.indexes.length, 0)
    byId('college-label').textContent = entry.code ?? entry.name
    byId('college-summary').textContent = `${forGroup ? `${entry.year} курс · ${entry.students} чел. · ` : ''}${assigned.size} пар в сетке${remaining ? ` · ${remaining} не размещено` : ''}`
    grid.innerHTML = `<thead><tr><th scope="col">Пара</th>${days.map((day, i) => `<th scope="col"><span class="day-head">${day}<small>${dateLabel(i)}</small></span></th>`).join('')}</tr></thead><tbody>${intervals.map((time, pair) => {
      const cells = days.map((_, day) => {
        const a = assigned.get(day * 8 + pair)
        if (!a) return '<td></td>'
        const [title, resource, room] = lessonLabels(a, view.value)
        return `<td><div class="college-lesson"><strong>${escapeHtml(title)}</strong><span>${escapeHtml(resource)}</span><small>${escapeHtml(room)}</small></div></td>`
      }).join('')
      return `<tr><th scope="row">${pair}-я пара<br><small>${time}</small></th>${cells}</tr>`
    }).join('')}</tbody>`
    const clarificationPanel = byId('college-remaining')
    clarificationPanel.hidden = items.length === 0
    clarificationPanel.open = items.length > 0
    byId('college-remaining-title').textContent = `${forGroup ? 'Что уточнить по группе' : 'Что уточнить по преподавателю'} · ${items.length}`
    byId('college-remaining-items').innerHTML = items.map(({ lesson, reason, question, indexes }) => {
      const placed = reason === 'placed_review'
      const label = placed ? 'В сетке, требуется подтверждение' : 'Не размещено'
      const sources = [lesson.source, lesson.teacher_source].filter(Boolean).join(' · ')
      return `<li><strong>${escapeHtml(lesson.subject)} · ${indexes.length} пар</strong><br><span>${label}. ${escapeHtml(question)}<br>${escapeHtml(sources)}</span></li>`
    }).join('')
    const allWarnings = [`${template.remaining.length ? 'Черновик колледжа' : 'Шаблон колледжа'} · ${template.assignments.length} из ${lessons.length} занятий · ${groups.length} групп · ${rooms.length} аудиторий.`, ...warnings]
    byId('college-warnings').hidden = false
    byId('college-warning-items').innerHTML = allWarnings.map((warning) => `<li>${escapeHtml(warning)}</li>`).join('')
    byId('college-export-status').textContent = template.remaining.length
      ? `Расставлено ${template.assignments.length} из ${lessons.length} занятий. В выгрузке будут черновик и список уточнений.`
      : `Расставлены все ${template.assignments.length} занятий. Ручные правки можно внести в Excel.`
  }

  function reportRows() {
    const rows = [['Группа', 'Дисциплина', 'Пар', 'Состояние', 'Что уточнить', 'Строка нагрузки', 'Источник назначения']]
    template.catalog.groups.forEach((group, id) => {
      const items = clarifications(id)
      if (!items.length) rows.push([group.code, '', 0, 'Уточнений по сетке нет', '', '', ''])
      for (const {lesson, reason, question, indexes} of items) {
        rows.push([group.code, lesson.subject, indexes.length, reason === 'placed_review' ? 'В сетке, требуется подтверждение' : 'Не размещено',
          question, lesson.source, lesson.teacher_source ?? ''])
      }
    })
    return rows
  }

  function download(blob, name) {
    const url = URL.createObjectURL(blob)
    const link = document.createElement('a')
    link.href = url
    link.download = name
    link.click()
    setTimeout(() => URL.revokeObjectURL(url), 30000)
  }

  function downloadCsv(rows, name) {
    const escapeCell = (value) => {
      let text = String(value)
      if (/^[\s]*[=+@-]/.test(text)) text = "'" + text
      return `"${text.replaceAll('"', '""')}"`
    }
    const content = '\uFEFF' + rows.map((row) => row.map(escapeCell).join(';')).join('\r\n')
    download(new Blob([content], { type: 'text/csv;charset=utf-8' }), name)
  }

  function csv(type) {
    const { groups, teachers, lessons } = template.catalog
    const rows = type === 'clarifications' ? reportRows() : []
    if (type === 'registry') {
      rows.push(['День', 'Пара', 'Время', 'Группы', 'Дисциплина', 'Преподаватель', 'Аудитория'])
      for (const a of [...template.assignments].sort((a, b) => a.slot - b.slot)) {
        const [subject, teacher, room] = lessonLabels(a, 'groups')
        rows.push([days[Math.floor(a.slot / 8)], a.slot % 8, intervals[a.slot % 8],
          lessons[a.lesson].groups.map((id) => groups[id].code).join(', '), subject, teacher, room])
      }
    } else if (type !== 'clarifications') {
      const section = type === 'groups' ? groups : teachers
      section.forEach((entry, id) => {
        rows.push([entry.code ?? entry.name, ...days])
        const bySlot = new Map(template.assignments.filter((a) => selected(a, id, type)).map((a) => [a.slot, a]))
        intervals.forEach((time, pair) => rows.push([`${pair}-я / ${time}`, ...days.map((_, day) => {
          const a = bySlot.get(day * 8 + pair)
          return a ? [...lessonLabels(a, type), time].join(' · ') : ''
        })]))
        rows.push([])
      })
    }
    downloadCsv(rows, `timetabling-${type}.csv`)
  }

  if (!await load()) return
  byId('college-nav').hidden = false
  people()
  open()
  view.addEventListener('change', () => { person.value = ''; people() })
  for (const input of [person, monday, week]) input.addEventListener('change', render)
  monday.addEventListener('change', () => {
    monday.setCustomValidity(!monday.value || dateLabel(0) ? '' : 'Укажите дату понедельника.')
    monday.reportValidity()
  })
  function busy(value) {
    complete.disabled = value
    excel.disabled = value
    staffingImport.disabled = value
  }
  complete.addEventListener('click', async () => {
    busy(true)
    complete.textContent = 'Строим расписание…'
    showMessage(byId('college-error'))
    try {
      if (!await load()) return
      const result = await request('/college/template/complete', 'POST', { revision: template.revision })
      if (!await load()) return
      people()
      toast(result.added || result.moved
        ? `Добавлено пар: ${result.added}. Изменено назначений: ${result.moved}.`
        : `Расписание рассчитано. ${template.remaining.length ? `Не размещено пар: ${template.remaining.length}.` : 'Все пары размещены.'}`)
    } catch (error) {
      showMessage(byId('college-error'), error.message)
    } finally {
      busy(false)
      complete.textContent = 'Построить расписание'
    }
  })
  byId('college-staffing-export').addEventListener('click', () => {
    downloadCsv(staffingRows(template), 'Назначения преподавателей.csv')
  })
  staffingForm.addEventListener('submit', async (event) => {
    event.preventDefault()
    const file = byId('college-staffing-file').files[0]
    if (!file || staffingImport.disabled) return
    busy(true)
    staffingImport.textContent = 'Пересчитываем…'
    const errorBox = byId('college-staffing-error')
    showMessage(errorBox)
    try {
      if (file.size > 2_000_000) throw new Error('Файл назначений слишком большой.')
      if (!await load()) return
      const text = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer())
      const rows = staffingChanges(text, template)
      if (!rows.length) {
        toast('В назначениях нет изменений.')
        return
      }
      const changed = await request('/college/template/staffing', 'POST', { revision: template.revision, rows }, 30000)
      if (!await load()) return
      people()
      staffingForm.reset()
      toast(changed ? `Расписание пересчитано. Расставлено пар: ${template.assignments.length}.` : 'В назначениях нет изменений.')
    } catch (error) {
      showMessage(errorBox, error.name === 'TypeError' ? 'Сохраните таблицу в Excel как CSV UTF-8.' : error.message)
    } finally {
      busy(false)
      staffingImport.textContent = 'Загрузить и пересчитать'
    }
  })
  excel.addEventListener('click', () => {
    if (!monday.reportValidity()) return
    try {
      const dates = days.map((_, day) => dateLabel(day))
      const weekLabel = dates[0] ? `Неделя ${dates[0]} — ${dates[4]}` : 'Типовая учебная неделя'
      const period = `${weekLabel} · ${template.assignments.length} из ${template.catalog.lessons.length} занятий`
      const blob = scheduleExcel({ template, days, intervals, labels: lessonLabels, dates, period, reportRows: reportRows() })
      download(blob, template.remaining.length ? 'Расписание - черновик.xlsx' : 'Расписание.xlsx')
    } catch (error) {
      console.error(error)
      showMessage(byId('college-error'), 'Не удалось сформировать книгу Excel.')
    }
  })
  byId('college').addEventListener('click', (event) => {
    const exportButton = event.target.closest('[data-college-csv]')
    if (exportButton) csv(exportButton.dataset.collegeCsv)
  })
}
