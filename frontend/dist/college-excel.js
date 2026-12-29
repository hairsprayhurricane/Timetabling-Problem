const spreadsheet = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'
const relationships = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
const packageRelationships = 'http://schemas.openxmlformats.org/package/2006/relationships'
const contentTypes = 'http://schemas.openxmlformats.org/package/2006/content-types'
const workbookType = 'application/vnd.openxmlformats-officedocument.spreadsheetml'
const declaration = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
const encoder = new TextEncoder()

const xml = (value) => String(value)
  .replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F\uFFFE\uFFFF]/g, '')
  .replace(/[&<>"]/g, (character) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[character])

function column(index) {
  // The schedule sheets have at most nine columns.
  return String.fromCharCode(65 + index)
}

function worksheet({ rows, widths, filter = false, freeze = 0, merges = [] }) {
  const cols = widths.map((width, i) => `<col min="${i + 1}" max="${i + 1}" width="${width}" customWidth="1"/>`).join('')
  const data = rows.map(({ values, style = 0, height }, index) => {
    const row = index + 1
    const cells = values.map((value, i) => {
      if (value === '' || value === null || value === undefined) return ''
      const start = `<c r="${column(i)}${row}" s="${style}"`
      if (typeof value === 'number') return `${start}><v>${value}</v></c>`
      if (typeof value === 'object') {
        const type = typeof value.cached === 'number' ? 'n' : 'str'
        return `${start} t="${type}"><f>${xml(value.formula)}</f><v>${xml(value.cached)}</v></c>`
      }
      return `${start} t="inlineStr"><is><t xml:space="preserve">${xml(value)}</t></is></c>`
    }).join('')
    return `<row r="${row}"${height ? ` ht="${height}" customHeight="1"` : ''}>${cells}</row>`
  }).join('')
  const pane = freeze ? `<pane ySplit="${freeze}" topLeftCell="A${freeze + 1}" activePane="bottomLeft" state="frozen"/>` : ''
  const autofilter = filter ? `<autoFilter ref="A${freeze}:${column(widths.length - 1)}${rows.length}"/>` : ''
  const mergedCells = merges.length ? `<mergeCells count="${merges.length}">${merges.map((ref) => `<mergeCell ref="${ref}"/>`).join('')}</mergeCells>` : ''
  return `${declaration}<worksheet xmlns="${spreadsheet}"><sheetViews><sheetView workbookViewId="0">${pane}</sheetView></sheetViews><cols>${cols}</cols><sheetData>${data}</sheetData>${autofilter}${mergedCells}</worksheet>`
}

const styles = `${declaration}<styleSheet xmlns="${spreadsheet}">
  <fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><color rgb="FFFFFFFF"/><sz val="11"/><name val="Calibri"/></font></fonts>
  <fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FF194E4C"/><bgColor indexed="64"/></patternFill></fill></fills>
  <borders count="2"><border/><border><bottom style="thin"><color rgb="FFE1E9E8"/></bottom></border></borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="3">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="0" xfId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
    <xf numFmtId="0" fontId="0" fillId="0" borderId="1" xfId="0" applyBorder="1" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf>
  </cellXfs>
  <cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>
</styleSheet>`

const crcTable = Uint32Array.from({ length: 256 }, (_, value) => {
  for (let bit = 0; bit < 8; bit++) value = (value >>> 1) ^ (value & 1 ? 0xedb88320 : 0)
  return value
})

function zip(entries) {
  const files = []
  const directory = []
  let offset = 0
  let directorySize = 0
  for (const [path, content] of entries) {
    const name = encoder.encode(path)
    const data = encoder.encode(content)
    let crc = 0xffffffff
    for (const byte of data) crc = (crc >>> 8) ^ crcTable[(crc ^ byte) & 255]
    crc ^= 0xffffffff

    // Store UTF-8 XML without compression so the export runs entirely offline.
    const local = new DataView(new ArrayBuffer(30))
    local.setUint32(0, 0x04034b50, true)
    local.setUint16(4, 20, true)
    local.setUint16(12, 33, true)
    local.setUint32(14, crc, true)
    local.setUint32(18, data.length, true)
    local.setUint32(22, data.length, true)
    local.setUint16(26, name.length, true)
    files.push(local.buffer, name, data)

    const record = new DataView(new ArrayBuffer(46))
    record.setUint32(0, 0x02014b50, true)
    record.setUint16(4, 20, true)
    new Uint8Array(record.buffer, 6, 26).set(new Uint8Array(local.buffer, 4, 26))
    record.setUint32(42, offset, true)
    directory.push(record.buffer, name)
    directorySize += 46 + name.length
    offset += 30 + name.length + data.length
  }
  const end = new DataView(new ArrayBuffer(22))
  end.setUint32(0, 0x06054b50, true)
  end.setUint16(8, entries.length, true)
  end.setUint16(10, entries.length, true)
  end.setUint32(12, directorySize, true)
  end.setUint32(16, offset, true)
  return new Blob([...files, ...directory, end.buffer], { type: `${workbookType}.sheet` })
}

function workbook(sheets) {
  const rel = (id, type, target) => `<Relationship Id="${id}" Type="${relationships}/${type}" Target="${target}"/>`
  const relationshipsXml = (content) => `${declaration}<Relationships xmlns="${packageRelationships}">${content}</Relationships>`
  const override = (path, type) => `<Override PartName="/${path}" ContentType="${workbookType}.${type}+xml"/>`
  const sheetPath = (i) => `worksheets/sheet${i + 1}.xml`
  return zip([
    ['[Content_Types].xml', `${declaration}<Types xmlns="${contentTypes}">
      <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
      <Default Extension="xml" ContentType="application/xml"/>
      ${override('xl/workbook.xml', 'sheet.main')}${override('xl/styles.xml', 'styles')}
      ${sheets.map((_, i) => override('xl/' + sheetPath(i), 'worksheet')).join('')}</Types>`],
    ['_rels/.rels', relationshipsXml(rel('rId1', 'officeDocument', 'xl/workbook.xml'))],
    ['xl/workbook.xml', `${declaration}<workbook xmlns="${spreadsheet}" xmlns:r="${relationships}">
      <bookViews><workbookView/></bookViews><sheets>${sheets.map(({ name }, i) => `<sheet name="${xml(name)}" sheetId="${i + 1}" r:id="rId${i + 1}"/>`).join('')}</sheets>
      <calcPr calcMode="auto" fullCalcOnLoad="1"/></workbook>`],
    ['xl/_rels/workbook.xml.rels', relationshipsXml(sheets.map((_, i) => rel(`rId${i + 1}`, 'worksheet', sheetPath(i))).join('')
      + rel(`rId${sheets.length + 1}`, 'styles', 'styles.xml'))],
    ['xl/styles.xml', styles],
    ...sheets.map((sheet, i) => ['xl/' + sheetPath(i), worksheet(sheet)]),
  ])
}

export function scheduleExcel({ template, days, intervals, labels, dates, period, reportRows }) {
  const { catalog, assignments } = template
  const registry = [
    { values: [period], style: 1, height: 24 },
    { values: ['Фильтр «Корпус» показывает занятия на каждой площадке. У неразмещённых пар пустые день и номер. Сетки обновляются из реестра.'], style: 2, height: 24 },
    { values: ['День', 'Пара', 'Время', 'Группы', 'Дисциплина', 'Преподаватель', 'Аудитория', 'Дата', 'Корпус'], style: 1, height: 24 },
  ]
  const excelText = (value) => '"' + value.replaceAll('"', '""') + '"'
  const dayChoices = days.map(excelText).join(',')
  const timeChoices = intervals.map(excelText).join(',')
  const dateChoices = dates.map(excelText).join(',')
  function registryRow(lesson, day, pair, teacher, room, building = '') {
    const groupNames = lesson.groups.map((id) => catalog.groups[id].code).join(', ')
    const row = registry.length + 1
    registry.push({ values: [days[day], pair,
      { formula: `IF(B${row}="","",IFERROR(CHOOSE(B${row}+1,${timeChoices}),""))`, cached: intervals[pair] ?? '' },
      groupNames, lesson.subject, teacher, room,
      dates[0] ? { formula: `IFERROR(CHOOSE(MATCH(A${row}, {${dayChoices}},0),${dateChoices}),"")`, cached: dates[day] ?? '' } : '',
      { formula: `IFERROR(MATCH(LEFT(G${row},2),{"К1","К2"},0),"")`, cached: building },
    ], style: 2, height: 32 })
  }
  for (const assignment of [...assignments].sort((a, b) => a.slot - b.slot)) {
    const [, teacher, room] = labels(assignment, 'groups')
    registryRow(catalog.lessons[assignment.lesson], Math.floor(assignment.slot / 8), assignment.slot % 8, teacher, room,
      catalog.rooms[assignment.room]?.building ?? '')
  }
  for (const { lesson: index } of template.remaining) {
    const lesson = catalog.lessons[index]
    const candidates = lesson.teachers.map((id) => catalog.teachers[id].name).filter((name) => !name.includes(' или '))
    registryRow(lesson, null, null, candidates.length === 1 ? candidates[0] : '', lesson.online ? 'Онлайн' : '')
  }
  const last = Math.max(4, registry.length)
  const range = (letter) => `'Реестр'!$${letter}$4:$${letter}$${last}`
  const byGroup = catalog.groups.map(() => new Map())
  const byTeacher = catalog.teachers.map(() => new Map())
  for (const assignment of assignments) {
    byTeacher[assignment.teacher].set(assignment.slot, assignment)
    for (const id of catalog.lessons[assignment.lesson].groups) byGroup[id].set(assignment.slot, assignment)
  }

  function grid(type, name, byPerson) {
    const forGroup = type === 'groups'
    const rows = [{ values: [period], style: 1, height: 24 }]
    catalog[type].forEach((person, id) => {
      const heading = rows.length + 1
      rows.push({ values: [person.code ?? person.name, person.building ? `Корпус ${person.building}` : ''], style: 1, height: 32 })
      const dayRow = heading + 1
      rows.push({ values: ['Пара', 'Время', ...days], style: 1, height: 24 })
      intervals.forEach((time, pair) => {
        const row = rows.length + 1
        const slots = days.map((_, day) => {
          const membership = forGroup
            ? `ISNUMBER(FIND(", "&$A$${heading}&", ",", "&${range('D')}&", "))`
            : `(${range('F')}=$A$${heading})`
          const match = `(${range('A')}=${column(day + 2)}$${dayRow})*(${range('B')}=$A${row})*(${range('B')}<>"")*${membership}`
          const value = `${range('E')}&CHAR(10)&${range(forGroup ? 'F' : 'D')}&CHAR(10)&${range('G')}`
          const assignment = byPerson[id].get(day * 8 + pair)
          return {
            formula: `IF(SUMPRODUCT(${match})>1,"Накладка — проверьте реестр",IFERROR(LOOKUP(2,1/(${match}),${value}),""))`,
            cached: assignment ? labels(assignment, type).join('\n') : '',
          }
        })
        rows.push({ values: [pair, time, ...slots], style: 2, height: 67 })
      })
      rows.push({ values: [] })
    })
    return { name, rows, widths: [29, 17, 34, 34, 34, 34, 34], freeze: 1, merges: ['A1:G1'] }
  }
  const warnings = catalog.warnings.map(value => ({ values: [value], style: 2, height: 28 }))
  const report = [
    { values: ['Причины по группам'], style: 1, height: 24 },
    ...warnings,
    ...reportRows.map((values, i) => ({ values, style: i === 0 ? 1 : 2, height: i === 0 ? 24 : 56 })),
  ]
  return workbook([
    { name: 'Реестр', rows: registry, widths: [27, 8, 17, 34, 49, 28, 29, 17, 10], freeze: 3, filter: true, merges: ['A1:I1', 'A2:I2'] },
    grid('groups', 'По группам', byGroup),
    grid('teachers', 'По преподавателям', byTeacher),
    { name: 'Уточнения', rows: report, widths: [26, 48, 8, 24, 84, 20, 38, 17], freeze: warnings.length + 2, filter: true,
      merges: ['A1:H1', ...warnings.map((_, i) => `A${i + 2}:H${i + 2}`)] },
  ])
}
