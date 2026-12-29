const headers = ['Запись', 'Группы', 'Дисциплина', 'Преподаватели', 'Доступность', 'Версия']
const weekdays = ['пн', 'вт', 'ср', 'чт', 'пт']

export function staffingRows({ catalog, revision }) {
  const rows = new Map()
  catalog.lessons.forEach((lesson, id) => {
    const key = JSON.stringify([lesson.groups, lesson.subject, lesson.source])
    if (rows.has(key)) return
    const groups = lesson.groups.map((group) => catalog.groups[group].code).join(', ')
    const teachers = lesson.teachers.map((teacher) => catalog.teachers[teacher].name)
      .filter((name) => !name.toLowerCase().includes(' или ')).join(' | ')
    rows.set(key, [id, groups, lesson.subject, teachers, '', revision])
  })
  return [headers, ...rows.values()]
}

function parseCsv(text) {
  const source = text.replace(/^\uFEFF/, '')
  const separator = source.split(/\r?\n/, 1)[0].includes(';') ? ';' : ','
  const rows = [[]]
  let field = ''
  let quoted = false
  for (let i = 0; i < source.length; i++) {
    const c = source[i]
    if (quoted) {
      if (c === '"' && source[i + 1] === '"') { field += '"'; i++ }
      else if (c === '"') quoted = false
      else field += c
    } else if (c === '"' && field === '') {
      quoted = true
    } else if (c === separator || c === '\n' || c === '\r') {
      rows.at(-1).push(field)
      field = ''
      if (c !== separator) {
        rows.push([])
        if (c === '\r' && source[i + 1] === '\n') i++
      }
    } else {
      field += c
    }
  }
  if (quoted) throw new Error('В таблице есть незакрытая кавычка.')
  rows.at(-1).push(field)
  return rows.filter((row) => row.some((value) => value.trim()))
}

function parseSlots(text, row) {
  const slots = new Set()
  for (const part of text.split(',')) {
    const match = /^(пн|вт|ср|чт|пт)\s+([0-7])(?:\s*[-–]\s*([0-7]))?$/iu.exec(part.trim())
    if (!match || Number(match[2]) > Number(match[3] ?? match[2])) {
      throw new Error(`Строка ${row}: укажите пары в формате «Пн 1-3, Ср 4-6».`)
    }
    const day = weekdays.indexOf(match[1].toLowerCase())
    for (let pair = Number(match[2]); pair <= Number(match[3] ?? match[2]); pair++) slots.add(day * 8 + pair)
  }
  return [...slots].sort((a, b) => a - b)
}

export function staffingChanges(text, template) {
  const [header, ...rows] = parseCsv(text)
  if (header?.length !== headers.length || headers.some((value, i) => value !== header[i].trim())) {
    throw new Error('Откройте скачанную таблицу назначений и сохраните её как CSV UTF-8.')
  }
  const current = new Map(staffingRows(template).slice(1).map((row) => [String(row[0]), row]))
  const seen = new Set()
  const updates = []
  rows.forEach(([id, groups, subject, names, time, revision, ...extra], index) => {
    const row = index + 2
    const before = current.get(id.trim())
    if (!before || before[1] !== groups || before[2] !== subject || revision !== String(template.revision) || extra.length || seen.has(id.trim())) {
      throw new Error(`Строка ${row}: запись не совпадает с текущей нагрузкой или повторяется. Скачайте свежую таблицу назначений.`)
    }
    seen.add(id.trim())
    const teachers = names.split('|').map((name) => name.trim().replace(/\s+/gu, ' ')).filter(Boolean)
    if (teachers.some((name) => name.toLowerCase().includes(' или '))) {
      throw new Error(`Строка ${row}: разделите варианты преподавателей знаком «|».`)
    }
    const availability = time.trim()
    if (availability && teachers.length !== 1) {
      throw new Error(`Строка ${row}: доступность можно указать для одного преподавателя.`)
    }
    if (teachers.join(' | ') !== before[3] || availability) {
      const slots = availability ? parseSlots(availability, row) : null
      updates.push({ lesson: before[0], teachers, slots })
    }
  })
  return updates
}
