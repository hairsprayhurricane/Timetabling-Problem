"""Prepare the local college catalog from the two supplied Excel workbooks."""

import argparse
import collections
import json
import pathlib
import re
import xml.etree.ElementTree as ET
import zipfile


MAIN = '{http://schemas.openxmlformats.org/spreadsheetml/2006/main}'
REL = '{http://schemas.openxmlformats.org/officeDocument/2006/relationships}'
DAYS = ['понедельник', 'вторник', 'среда', 'четверг', 'пятница']
ALL = list(range(40))


def read_book(path):
    with zipfile.ZipFile(path) as book:
        def xml(name):
            return ET.fromstring(book.read(name))

        def rich_text(node):
            return ''.join(t.text or '' for t in node.iter(MAIN + 't'))

        strings = [rich_text(s) for s in xml('xl/sharedStrings.xml')] if 'xl/sharedStrings.xml' in book.namelist() else []
        links = {r.attrib['Id']: r.attrib['Target'].lstrip('/') for r in xml('xl/_rels/workbook.xml.rels')}
        sheets = {}
        for sheet in xml('xl/workbook.xml').iter(MAIN + 'sheet'):
            target = links[sheet.attrib[REL + 'id']]
            worksheet = xml(target if target.startswith('xl/') else 'xl/' + target)
            rows = []
            for row in worksheet.iter(MAIN + 'row'):
                values = {}
                for cell in row.findall(MAIN + 'c'):
                    col = re.sub(r'\d+', '', cell.attrib['r'])
                    value = cell.findtext(MAIN + 'v') or ''
                    if cell.get('t') == 's':
                        value = strings[int(value)] if value else ''
                    elif cell.get('t') == 'inlineStr':
                        value = rich_text(cell)
                    elif cell.get('t') == 'e':
                        value = ''
                    values[col] = ' '.join(value.split())
                rows.append((int(row.attrib['r']), values))
            sheets[sheet.attrib['name']] = rows
        return sheets


def key(text):
    return ' '.join(text.lower().replace('ё', 'е').replace('–', '-').replace('—', '-').split())


def discipline_key(text):
    value = key(text)
    corrections = {
        'основы бзеопасности и защиты родины': 'основы безопасности и защиты родины',
        'основы безопасности защиты родины': 'основы безопасности и защиты родины',
        'конфигурация windows 10': 'конфигурирование windows 10',
        'дискретная математика с элементами математической логике': 'дискретная математика с элементами математической логики',
        'основы программирования на с++': 'основы программирования на языке c++',
        'основы программирования на языке с++': 'основы программирования на языке c++',
    }
    return corrections.get(value, value)


def group_key(text):
    return key(text).replace(' ', '').replace('/гд', '/кгд')


def programme(code):
    if '11класс' in group_key(code):
        return 'рпо 11'
    return re.search(r'/([а-я]+)', group_key(code))[1]


def cohort(specialty):
    return {'дизайнер': 'кгд', 'программист': 'рпо', 'искусственный интеллект': 'ии',
            'искуственный интеллект': 'ии', 'кибербезопасность': 'кб', 'реклама': 'им',
            'юрист': 'цю'}.get(key(specialty), key(specialty))


def slots(days=range(5), pairs=range(8)):
    return [day * 8 + pair for day in days for pair in pairs]


def enrich(lessons, groups, teachers, workload, schedule, named_teacher, teacher_id):
    def topic(text):
        return discipline_key(text.strip(' "«»'))

    references = collections.defaultdict(list)
    rows_by_subject = collections.defaultdict(list)
    sources = ('РПО (КБ, ИИ) (2026)', 'Общеобраз', 'ДИЗ (КГД, Реклама)', 'Реклама', 'нагрузка на 2 сем. 3 курс РПО')
    for sheet in sources:
        for number, row in workload[sheet]:
            if sheet == sources[-1]:
                codes, year, subject = ['рпо'], 3, row.get('C')
                first, second = '', row.get('B', '')
            else:
                course = re.fullmatch(r'([1-4])\s*к', key(row.get('D', '')))
                if not course:
                    continue
                year, subject = int(course[1]), row.get('G')
                codes = ['им'] if sheet == 'Реклама' else re.findall(r'рпо 11|рпо|кгд|им|кб|ии|цю', key(row.get('F', '')))
                first, second = row.get('A', ''), row.get('B', '')
            if not subject or not (first or second):
                continue
            name, source = topic(subject), f'{sheet}!{"B" if second else "A"}{number}'
            rows_by_subject[name].append((first, second, source))
            for code in codes:
                references[code, year, name].append((first, second, source))

    current = dict(schedule['Предметы'])
    spring_staff = collections.defaultdict(set)
    for number, row in schedule['Преподы актуально весна 2027']:
        staff = named_teacher(row.get('D', ''))
        subject = topic(row.get('C', ''))
        for group in re.split(r'[,;]', row.get('E', '')):
            if group.strip() and staff:
                spring_staff[group_key(group), subject].update(staff)

    def candidates(name):
        if not name or key(name) in ('нет', 'вакансия', 'доп'):
            return set()
        # A plain name is separate from remarks about timing, vacancies or alternatives.
        cleaned = re.sub(r'^онлайн\s+|\s+\(?онлайн\)?$', '', name, flags=re.IGNORECASE).strip()
        found = named_teacher(cleaned)
        if found:
            return found
        if re.fullmatch(r'[А-ЯЁ][а-яё-]+ [А-ЯЁ][а-яё-]+(?: [А-ЯЁ][а-яё-]+)?', cleaned.title()) and not re.search(r'\b(или|анна от|не назначен|нет|препода|без)\b', key(cleaned)):
            return {teacher_id(cleaned.title())}
        return set()

    positions = collections.defaultdict(list)
    for lesson in lessons:
        positions[lesson['source'], tuple(lesson['groups'])].append(lesson)

    for (lesson_source, group_ids), position in positions.items():
        lesson = position[0]
        if lesson['teachers']:
            alternatives = {name for person in lesson['teachers'] for name in re.split(r'\s+или\s+', teachers[person]['name'], flags=re.IGNORECASE)}
            real = {person for name in alternatives for person in named_teacher(name)}
            if real - set(lesson['teachers']):
                for item in position:
                    item['teachers'] = sorted(real | set(lesson['teachers']))
                    item['clarification'] = 'В листе назначений перечислено несколько преподавателей. Подтвердите выбранного преподавателя для этой группы.'
            continue
        number = int(lesson_source.rsplit('E', 1)[1])
        row = current[number]
        group = groups[group_ids[0]]
        subject = topic(lesson['subject'])
        course = 2 if group['programme'] == 'рпо 11' else group['year']
        course_rows = references[group['programme'], course, subject]
        primary = candidates(row.get('I', ''))
        # The current spring roster is more specific than the old calendar plan.
        exact_staff = spring_staff[group_key(group['code']), subject]
        identified = exact_staff or primary
        source = f'Преподы актуально весна 2027' if exact_staff else f'Предметы!I{number}'
        from_load = False
        online = lesson['online']
        note = ''

        if not identified and course_rows and not row.get('I'):
            spring = [(second, ref) for _, second, ref in course_rows if second and key(second) != 'нет']
            candidates_by_person = collections.defaultdict(list)
            for name, ref in spring:
                for person in candidates(name):
                    candidates_by_person[person].append((name, ref))
            if len(candidates_by_person) == 1 and all(candidates(name) for name, _ in spring):
                identified = set(candidates_by_person)
                name, source = next(iter(candidates_by_person.values()))[0]
                from_load = True
                online = online or 'онлайн' in key(name)
            elif not spring and all(not second for _, second, _ in course_rows):
                # The weekly list confirms the discipline. A plain name in the
                # matching plan provides a qualified fallback for a blank spring cell.
                first_names = [(first, ref) for first, _, ref in course_rows if first]
                fall = {p for name, _ in first_names for p in candidates(name)}
                if len(fall) == 1 and all(candidates(name) for name, _ in first_names):
                    identified = fall
                    name, source = first_names[0]
                    from_load = True
                    online = online or 'онлайн' in key(name)
                    note = 'В графике назначение указано в первом семестре. Подтвердите преподавателя на текущий период.'

        if number == 203 and not identified:
            # The spring roster explicitly identifies the teacher for the online part.
            online_staff = {person for _, r in schedule['Преподы актуально весна 2027']
                            if discipline_key(r.get('C', '')) == 'код будущего онлайн'
                            for person in named_teacher(r.get('D', ''))}
            if len(online_staff) == 1:
                identified, source, online = online_staff, 'Преподы актуально весна 2027!C193:D193', True

        if number == 150 and not identified:
            note = 'Подтвердите преподавателя на текущий семестр. В листе «Предметы» указан Шевченко, в графике для I семестра — Сажина.'
        elif not identified and course_rows:
            hints = []
            for first, second, ref in course_rows:
                value = re.sub(r'\+?\d[\d ()-]{8,}\d', '', second or first).strip()
                if value:
                    term = 'II семестр' if second else 'I семестр'
                    if key(second) == 'нет' and first:
                        old = re.sub(r'\+?\d[\d ()-]{8,}\d', '', first).strip()
                        value = f'нет (в I семестре: {old})'
                    hints.append(f'{ref}, {term}: {value}')
            note = 'Подтвердите одного преподавателя для этой группы на текущий семестр. ' + ' | '.join(dict.fromkeys(hints))
        elif not identified:
            note = 'Укажите преподавателя для этой дисциплины и группы.'
            if row.get('I'):
                note += f' В недельной таблице: {row["I"]}.'
            if rows_by_subject[subject]:
                note += ' В графике совпадение есть для другого курса или направления.'

        for item in position:
            if identified:
                item['teachers'] = sorted(identified)
                item['teacher_source'] = ('График нагрузки · ' if from_load else '') + source
                item['online'] = online or (len(identified) == 1 and teachers[next(iter(identified))]['note'].lower().startswith('всегда онлайн'))
            if note:
                item['clarification'] = note


def prepare(schedule_book, workload_book):
    groups, rooms, teachers, lessons, warnings = [], [], [], [], []
    group_ids, teacher_ids, notes, wishes = {}, {}, {}, {}
    room_plan = {}
    moscow_rooms = {}
    campus = None
    room_aliases = ['эпл', 'ютуб', 'вайбер', 'вк', 'яндекс', 'андройд', 'ебей', 'тинькоф',
                    'майнкрафт', 'виар', 'фючер', 'шпи']
    for _, row in workload_book['Кабинеты 26-27']:
        label = key(row.get('A', ''))
        if label in ('московская', 'цветной бульвар'):
            campus = label
        if row.get('A') and (row.get('B') or row.get('C') or row.get('F') or row.get('I')):
            room_plan[label] = row
            if campus == 'московская':
                moscow_rooms[label] = row

    for number, row in schedule_book['Группы']:
        if number == 1 or not row.get('C'):
            continue
        source = group_key(row['C'])
        if source in group_ids:
            raise ValueError(f'Группы!C{number}: повтор группы')
        group_ids[source] = len(groups)
        year, course = int(row['B'][0]), programme(row['C'])
        # The Moscow allocation covers third- and fourth-year design and software groups.
        # Current group codes and enrolments come from the spring group roster.
        building = 1 if year >= 3 and course in ('кгд', 'рпо') else 2
        groups.append({'code': row['C'], 'year': year, 'students': int(row['E']), 'building': building,
                       'programme': course, 'partner': group_key(row.get('G', ''))})

    second_floor = ['тг', 'билайн', 'ватсап', 'пайнтерест', '1с', 'амазон', '2гис', 'озон',
                    'глобал', 'майкрософт', 'дискорд', 'вайлдбериз', 'одноклассники', 'тесла', 'гугл', 'джибл', '']
    for number, row in schedule_book['Кабинеты']:
        if row.get('A') not in ('1 корпус', '2 корпус') or not row.get('B'):
            continue
        building = int(row['A'][0])
        alias = second_floor[number - 2] if building == 2 else room_aliases[number - 20]
        reference = room_plan.get(alias, {})
        count = row.get('C', '')
        seats = 24 if building == 2 else int(reference.get('B') or reference.get('C') or re.search(r'\((\d+)\)', row['B'])[1])
        periods = [p for p in range(8) if row.get('F' if p <= 3 else 'G') == 'да']
        used = slots([d for d, col in enumerate('HIJKL') if row.get(col) == 'да'], periods)
        # A workstation label such as «дизайнеры» does not confirm a discrete GPU.
        kind = 'PC' if count != '0' and (count or row.get('D')) else 'NO_PC'
        if re.search(r'дискретн|\bgpu\b', key(row.get('D', ''))):
            kind = 'GPU_PC'
        preferred = [group_ids.get(group_key(reference.get(col, ''))) for col in ('F', 'I')]
        rooms.append({'name': row['B'] if building == 2 else 'К1 ' + row['B'], 'capacity': seats, 'building': building,
                      'kind': kind, 'computer_seats': int(count) if count.isdigit() else None,
                      'slots': used, 'preferred': preferred})
    additional_names = {'нвидиа': 'NVIDIA', 'авито': 'AVITO', 'лджи': 'LG', 'интел': 'INTEL', 'линукс': 'LINUX'}
    for alias, name in additional_names.items():
        row = moscow_rooms.get(alias)
        if not row:
            continue
        capacity = row.get('B') or row.get('C')
        rooms.append({'name': 'К1 ' + name, 'capacity': int(capacity), 'building': 1,
                      'kind': 'NO_PC', 'computer_seats': None, 'slots': [], 'preferred': [None, None]})
    if any(room['building'] == 1 and not room['slots'] for room in rooms):
        warnings.append('Для кабинетов Московской без недельной доступности требуется подтвердить часы колледжа и оснащение.')

    # Apply unambiguous availability from the notes using their exact source rows.
    limits = {
        2: slots(range(5), range(1, 6)), 4: slots([2, 3, 4], [3, 4, 5]), 7: slots(range(1, 5)),
        8: slots([0, 1]) + slots([4], [1, 2]), 9: slots(range(1, 5), range(2, 8)),
        13: slots([0, 1, 2, 4], range(2, 8)), 15: slots(range(5), range(1, 6)),
        16: slots(range(3)), 19: slots([0, 2, 4], [2, 3, 4, 5]), 22: slots([1, 2, 4]),
        23: slots(range(4)), 24: slots([2], [1, 2, 3, 4]) + slots([3, 4], [2, 3, 4, 5]),
        26: slots([0, 1, 3, 4]), 28: slots([2]), 29: slots(range(2, 5), range(1, 6)),
        31: slots(range(1, 5), range(2, 8)), 32: slots([0, 2, 3]),
        34: [slot for slot in ALL if slot not in slots([0], [5, 6, 7]) + slots([2], [4, 5, 6, 7])],
        35: slots(range(4), range(1, 6)) + slots([4]),
        36: slots([0]) + slots(range(1, 5), range(4, 8)), 38: slots([1, 2]),
        39: slots([1, 3], range(3, 8)), 41: slots(range(5), range(2, 8)),
    }
    limits[2] = [slot for slot in limits[2] if slot not in (21, 33, 35)]
    for number, row in schedule_book['Преподы хотелки']:
        if 2 <= number <= 41 and row.get('A'):
            name, note = key(row['A']), row.get('B', '')
            notes[name] = note
            wishes[name] = limits.get(number, ALL)

    def teacher_id(name):
        n = key(name)
        if n not in teacher_ids:
            teacher_ids[n] = len(teachers)
            preferences = {
                'абрамян нона': [slots([3, 4], range(1, 6)), []],
                'алпатов андрей': [slots([1], [6, 7]) + slots([2], [5, 6, 7]) + slots([3], range(3, 8)), slots([0, 4])],
            }
            teachers.append({'name': name, 'note': notes.get(n, ''), 'slots': wishes.get(n, ALL),
                             'building_slots': preferences.get(n, [[], []])})
        return teacher_ids[n]

    assigned = collections.defaultdict(set)
    qualified = collections.defaultdict(set)
    assigned_source = schedule_book['Преподы актуально весна 2027']
    for number, row in assigned_source:
        subject, teacher = row.get('C', ''), row.get('D', '')
        if number == 1 or not subject or not teacher or not re.fullmatch(r'[А-Яа-яЁё -]+', teacher) or key(teacher) in ('нет', 'вакансия'):
            continue
        person = teacher_id(teacher)
        qualified[discipline_key(subject)].add(person)
        for group in re.split(r'[,;]', row.get('E', '')):
            if group_key(group) in group_ids:
                assigned[group_ids[group_key(group)], discipline_key(subject)].add(person)

    def named_teacher(name, single_only=False):
        normalized = key(name)
        if normalized in teacher_ids:
            return {teacher_ids[normalized]}
        if not re.fullmatch(r'[а-я-]+', normalized):
            return set()
        found = {person for name, person in teacher_ids.items()
                 if name.split()[0] == normalized and (not single_only or ' или ' not in name)}
        if len(found) == 1:
            return found
        known = [name for name in notes if name.split()[0] == normalized]
        return {teacher_id(known[0].title())} if not found and len(known) == 1 else set()

    # This sheet's spring column supplies a backup only if a single surname
    # matches an already known, qualified teacher. Its weekly cells are hours.
    backup = collections.defaultdict(set)
    for _, row in workload_book['РПО (КБ, ИИ) (2026)']:
        if re.fullmatch(r'\dк', row.get('D', '')) and re.fullmatch(r'[А-Яа-яЁё -]+', row.get('B', '')):
            subject = discipline_key(row.get('G', ''))
            backup[key(row.get('F', '')), int(row['D'][0]), subject].update(named_teacher(row['B']))

    plan = {}
    for number, row in schedule_book['Предметы']:
        if number == 1 or not row.get('E', '').isdigit() or int(row['E']) == 0:
            continue
        subject, category, year = row['C'], cohort(row['A']), int(row['B'][0])
        for gid, group in enumerate(groups):
            code = group['programme']
            if code != category or group['year'] != year:
                continue
            subject_key = discipline_key(subject)
            token = (gid, subject_key)
            if token in plan:
                warnings.append(f'Предметы!C{number}: повтор дисциплины «{subject}» для {group["code"]}, требуется сверка нагрузки.')
                continue
            candidates = (assigned[token] or named_teacher(row.get('I', ''))
                          or backup[code, 2 if code == 'рпо 11' else year, subject_key] or qualified[subject_key])
            online_text = key(row.get('G', ''))
            online = online_text.startswith('онлайн') or online_text == 'в идеале онлайн'
            preferred_day = key(row.get('H', ''))
            selected_slots = slots([DAYS.index(preferred_day)]) if online and preferred_day in DAYS else ALL
            confirmed = sorted(candidates)
            for person in confirmed:
                if notes.get(key(teachers[person]['name']), '').lower().startswith('всегда онлайн'):
                    if len(confirmed) == 1:
                        online = True
            plan[token] = (subject, int(row['E']), confirmed, online,
                           'PC' if key(row.get('D', '')) == 'да' else 'NO_PC', selected_slots, number)

    for (gid, subject_key), position in plan.items():
        subject, total, candidates, online, kind, allowed, source = position
        stream = [gid]
        partner = group_ids.get(groups[gid]['partner'])
        if online and partner is not None and partner != gid:
            other = plan.get((partner, subject_key))
            if other and other[1] == total and other[3] and set(other[2]) & set(candidates) and set(allowed) & set(other[5]):
                if partner < gid and groups[partner]['partner'] == group_key(groups[gid]['code']):
                    continue
                if groups[partner]['partner'] == group_key(groups[gid]['code']):
                    stream.append(partner)
                    candidates = sorted(set(candidates) & set(other[2]))
                    allowed = sorted(set(allowed) & set(other[5]))
        for _ in range(total):
            lessons.append({'subject': subject, 'groups': stream, 'teachers': candidates, 'online': online,
                            'kind': kind, 'slots': allowed, 'source': f'Предметы!E{source}'})

    for gid, group in enumerate(groups):
        if not any(gid in lesson['groups'] for lesson in lessons):
            warnings.append(f'{group["code"]}: в книге не найдена однозначная недельная нагрузка.')

    # Keep the original lesson IDs and room/group bindings when enriching a saved week.
    enrich(lessons, groups, teachers, workload_book, schedule_book,
           lambda name: named_teacher(name, single_only=True), teacher_id)
    if {'солопихина екатерина', 'солопихина екатерина борисовна'} <= teacher_ids.keys():
        warnings.append('На Московской нужно сверить записи «Солопихина Екатерина» и «Солопихина Екатерина Борисовна»: в ведомости они указаны раздельно.')
    return {'version': 3, 'groups': groups, 'rooms': rooms, 'teachers': teachers, 'lessons': lessons,
            'warnings': warnings}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('schedule', type=pathlib.Path)
    parser.add_argument('workload', type=pathlib.Path)
    parser.add_argument('output', type=pathlib.Path)
    args = parser.parse_args()
    result = prepare(read_book(args.schedule), read_book(args.workload))
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, ensure_ascii=False, separators=(',', ':')), encoding='utf-8')
    print(f'{len(result["groups"])} groups, {len(result["rooms"])} rooms, {len(result["lessons"])} weekly lessons')


if __name__ == '__main__':
    main()
