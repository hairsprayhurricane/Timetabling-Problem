# Примеры ответов API

Ниже приведены сокращённые, но соответствующие реальной схеме примеры ответов
(полные наборы данных содержат сотни записей). Значения получены на реальных
файлах `data/raspisanie_gpt.xlsx` и `data/grafik_nagruzka_2026.xlsx`.

---

## 1. `GET /health`

```json
{
  "status": "ok",
  "service": "import-backend",
  "version": "0.1.0"
}
```

---

## 2. `POST /api/import/preview` — реальные файлы (только предупреждения)

Запрос:

```bash
curl -X POST http://127.0.0.1:3000/api/import/preview \
  -F "main=@data/raspisanie_gpt.xlsx" \
  -F "additional=@data/grafik_nagruzka_2026.xlsx"
```

Ответ `200 OK` (массив `issues` сокращён):

```json
{
  "import_id": "0f6a7c2e-4d1b-45a8-9a3f-3c5d8e91b2a4",
  "status": "pending_confirmation",
  "files": [
    {
      "name": "raspisanie_gpt.xlsx",
      "declared_role": "main",
      "size_bytes": 335472
    },
    {
      "name": "grafik_nagruzka_2026.xlsx",
      "declared_role": "additional",
      "size_bytes": 42743
    }
  ],
  "report": {
    "summary": {
      "total": 341,
      "errors": 0,
      "warnings": 341,
      "can_confirm": true
    },
    "statistics": {
      "files": [
        {
          "file": "raspisanie_gpt.xlsx",
          "format": "xlsx",
          "role": "main",
          "sheets_read": [
            "РПО (КБ, ИИ) (2026)",
            "Кабинеты 26-27",
            "HH",
            "Общеобраз",
            "нагрузка на 2 сем. 3 курс РПО",
            "РПО (КБ, ИИ)",
            "ДИЗ (КГД, Реклама)",
            "Реклама",
            "Распределение кабинетов",
            "Лист1 (копия) (копия)",
            "Лист2 (копия)"
          ],
          "sheets_skipped": []
        },
        {
          "file": "grafik_nagruzka_2026.xlsx",
          "format": "xlsx",
          "role": "additional",
          "sheets_read": [
            "Преподы актуально",
            "Кабинеты",
            "Группы",
            "Лист1",
            "Предметы"
          ],
          "sheets_skipped": ["Преподы хотелки"]
        }
      ],
      "dataset": {
        "groups": 48,
        "teachers": 94,
        "disciplines": 172,
        "offerings": 196,
        "rooms": 62,
        "assignments": 231,
        "workload": 402
      },
      "rows_read": {
        "Группы": 48,
        "ДИЗ (КГД, Реклама)": 53,
        "Кабинеты": 29,
        "Кабинеты 26-27": 33,
        "Общеобраз": 125,
        "Предметы": 196,
        "Преподы актуально": 231,
        "РПО (КБ, ИИ)": 42,
        "РПО (КБ, ИИ) (2026)": 127,
        "Реклама": 27,
        "нагрузка на 2 сем. 3 курс РПО": 28
      }
    },
    "issues": [
      {
        "severity": "warning",
        "code": "unknown_room_characteristic",
        "type": "Не указана характеристика аудитории",
        "file": "grafik_nagruzka_2026.xlsx",
        "sheet": "Кабинеты",
        "row": 3,
        "column": "Мощность компьютеров",
        "message": "Для аудитории «К2 BEELINE (24)(24)» (строка 3) не указана мощность компьютеров; характеристика сохранена как неизвестная (null)."
      },
      {
        "severity": "warning",
        "code": "workload_missing_for_offering",
        "type": "Не найдена нагрузка для дисциплины",
        "file": "grafik_nagruzka_2026.xlsx",
        "sheet": "Предметы",
        "row": 7,
        "column": "Предмет",
        "message": "Для дисциплины «Физическая культура/маркетинг» (специальность «дизайнер», 1 курс) не найдено строки учебной нагрузки в листах нагрузки основного файла. Проверьте, что нагрузка по дисциплине внесена в основной файл."
      }
    ]
  }
}
```

Распределение предупреждений по кодам на реальных файлах (341 всего):
`ambiguous_teacher_choice` 7, `assignment_course_mismatch` 3,
`assignment_specialty_mismatch` 1, `discipline_attribute_conflict` 19,
`discipline_name_mismatch` 1, `multiple_teachers` 1,
`offering_without_teacher` 4, `possible_duplicate_discipline` 2,
`possible_duplicate_teacher` 6, `specialty_missing` 2,
`teacher_mismatch_between_files` 54, `teacher_name_variant` 35,
`unknown_discipline_characteristic` 2, `unknown_group_reference` 2,
`unknown_load_kind` 5, `unknown_pair_count` 1,
`unknown_room_characteristic` 4, `unrecognized_teacher` 12,
`workload_missing_for_offering` 42, `workload_without_teacher` 137,
`zero_pair_count` 1.

Критических ошибок нет (`errors: 0`, `can_confirm: true`), импорт можно
подтвердить.

---

## 3. `POST /api/import/preview` — критическая ошибка (нет обязательного листа)

Ответ всё равно `200 OK`, но `can_confirm: false`:

```json
{
  "import_id": "8b2d4e6f-1a3c-4e5d-9f70-2a4b6c8d0e12",
  "status": "pending_confirmation",
  "files": [
    {
      "name": "raspisanie_gpt.xlsx",
      "declared_role": null,
      "size_bytes": 2841
    },
    {
      "name": "grafik_nagruzka_2026.xlsx",
      "declared_role": null,
      "size_bytes": 2650
    }
  ],
  "report": {
    "summary": {
      "total": 2,
      "errors": 2,
      "warnings": 0,
      "can_confirm": false
    },
    "statistics": { "...": "..." },
    "issues": [
      {
        "severity": "error",
        "code": "missing_sheet",
        "type": "Отсутствует обязательный лист",
        "file": "grafik_nagruzka_2026.xlsx",
        "sheet": "Группы",
        "row": null,
        "column": null,
        "message": "В файле «grafik_nagruzka_2026.xlsx» отсутствует обязательный лист «Группы». Проверьте структуру исходного файла."
      },
      {
        "severity": "error",
        "code": "assignment_without_groups",
        "type": "Назначение не привязано ни к одной группе",
        "file": "grafik_nagruzka_2026.xlsx",
        "sheet": "Преподы актуально",
        "row": 2,
        "column": "Группы, которые ведет преподаватель",
        "message": "В строке 2 листа «Преподы актуально» для дисциплины «Математика» не указаны учебные группы."
      }
    ]
  }
}
```

Попытка подтвердить такой импорт возвращает `409 Conflict`:

```json
{
  "error": "confirmation_blocked",
  "message": "Подтверждение невозможно: в отчёте предварительной проверки есть критические ошибки (2). Исправьте исходные файлы и повторите предварительную проверку.",
  "import_id": "8b2d4e6f-1a3c-4e5d-9f70-2a4b6c8d0e12",
  "status": "pending_confirmation",
  "summary": {
    "total": 2,
    "errors": 2,
    "warnings": 0,
    "can_confirm": false
  },
  "errors": [
    {
      "severity": "error",
      "code": "missing_sheet",
      "type": "Отсутствует обязательный лист",
      "file": "grafik_nagruzka_2026.xlsx",
      "sheet": "Группы",
      "row": null,
      "column": null,
      "message": "В файле «grafik_nagruzka_2026.xlsx» отсутствует обязательный лист «Группы». Проверьте структуру исходного файла."
    }
  ]
}
```

---

## 4. `GET /api/import/{id}/data` — фрагмент подготовленного набора

```json
{
  "import_id": "0f6a7c2e-4d1b-45a8-9a3f-3c5d8e91b2a4",
  "status": "pending_confirmation",
  "summary": {
    "groups": 48,
    "teachers": 94,
    "disciplines": 172,
    "offerings": 196,
    "rooms": 62,
    "assignments": 231,
    "workload": 402
  },
  "dataset": {
    "groups": [
      {
        "id": "group-1",
        "name": "26/КГД 1",
        "course": 1,
        "course_raw": "1 курс",
        "specialty": "дизайнер",
        "student_count": 22,
        "student_count_raw": "22",
        "online_coalescing_raw": "26/КГД 2",
        "online_coalescing_group_ids": ["group-2"],
        "online_coalescing_unresolved": [],
        "sources": [
          {
            "file": "grafik_nagruzka_2026.xlsx",
            "sheet": "Группы",
            "row": 2
          }
        ]
      }
    ],
    "teachers": [
      {
        "id": "teacher-1",
        "full_name": "Абрамян Нона",
        "name_variants": ["Абрамян Нона", "Абрамян"],
        "in_assignments": true,
        "in_workload": true,
        "sources": [
          {
            "file": "grafik_nagruzka_2026.xlsx",
            "sheet": "Преподы актуально",
            "row": 2
          },
          {
            "file": "raspisanie_gpt.xlsx",
            "sheet": "Общеобраз",
            "row": 90
          }
        ]
      }
    ],
    "disciplines": [
      {
        "id": "disc-1",
        "name": "Русский язык",
        "name_variants": ["Русский язык"],
        "has_computer": false,
        "pairs_per_week": 1.0,
        "pairs_per_week_raw": ["1"],
        "offering_ids": ["off-1", "off-37", "off-50"],
        "sources": [
          {
            "file": "grafik_nagruzka_2026.xlsx",
            "sheet": "Предметы",
            "row": 2
          }
        ]
      }
    ],
    "offerings": [
      {
        "id": "off-1",
        "discipline_id": "disc-1",
        "specialty": "дизайнер",
        "course": 1,
        "course_raw": "1 курс",
        "has_computer": false,
        "pairs_per_week": 1.0,
        "pairs_per_week_raw": "1",
        "pairs_note": "18",
        "online": null,
        "online_day": null,
        "teacher_surname_raw": null,
        "source": {
          "file": "grafik_nagruzka_2026.xlsx",
          "sheet": "Предметы",
          "row": 2
        }
      }
    ],
    "rooms": [
      {
        "id": "room-1",
        "name": "К2 TELEGRAM (24)",
        "building": "2 корпус",
        "capacity": 15,
        "capacity_raw": "15 (16)",
        "computers_power": "обычные",
        "floor": "1 этаж",
        "shift1_available": true,
        "shift2_available": true,
        "days": [
          { "day": "понедельник", "available": true },
          { "day": "вторник", "available": true },
          { "day": "среда", "available": true },
          { "day": "четверг", "available": true },
          { "day": "пятница", "available": true }
        ],
        "sources": [
          {
            "file": "grafik_nagruzka_2026.xlsx",
            "sheet": "Кабинеты",
            "row": 2
          }
        ]
      }
    ],
    "assignments": [
      {
        "id": "assign-1",
        "discipline_id": "disc-4",
        "offering_id": "off-4",
        "group_ids": ["group-1", "group-2", "group-3", "group-4", "group-5"],
        "unresolved_groups": [],
        "teacher_ids": ["teacher-1"],
        "teachers_raw": "Абрамян Нона",
        "alternative_teachers": false,
        "specialty_raw": "дизайнер",
        "course_raw": "1 курс",
        "subject_raw": "Иностранный язык",
        "groups_raw": "26/КГД 1, 26/КГД 2, 26/КГД 3, 26/КГД 4, 26/КГД 5",
        "sources": [
          {
            "file": "grafik_nagruzka_2026.xlsx",
            "sheet": "Преподы актуально",
            "row": 2
          }
        ]
      }
    ],
    "workload": [
      {
        "id": "workload-1",
        "discipline_id": "disc-38",
        "discipline_name": "Введение в специальность",
        "teacher_ids": ["teacher-36", "teacher-38"],
        "teachers_raw": "Репин? Савченко | нет",
        "kind": "academic_load",
        "kind_raw": "аудит. нагр.",
        "index_raw": "РПО",
        "year": 2026,
        "course": 1,
        "course_raw": "1к",
        "groups_count": 3,
        "groups_count_raw": "3 гр",
        "hours_sem1": 36.0,
        "hours_sem2": 0.0,
        "total_hours": 36.0,
        "source": {
          "file": "raspisanie_gpt.xlsx",
          "sheet": "РПО (КБ, ИИ) (2026)",
          "row": 12
        }
      }
    ]
  }
}
```

Неизвестные характеристики (например, мощность компьютеров или количество мест)
всегда приходят как `null`, а исходное значение, если оно было, — в поле
`*_raw`.

---

## 5. `POST /api/import/{id}/confirm` — успех

```json
{
  "import_id": "0f6a7c2e-4d1b-45a8-9a3f-3c5d8e91b2a4",
  "status": "confirmed",
  "saved": true,
  "confirmed_at": "2026-12-21T10:05:12.345Z",
  "dataset": {
    "groups": 48,
    "teachers": 94,
    "disciplines": 172,
    "offerings": 196,
    "rooms": 62,
    "assignments": 231,
    "workload": 402
  },
  "report": {
    "total": 341,
    "errors": 0,
    "warnings": 341,
    "can_confirm": true
  }
}
```

Повторное подтверждение:

```json
{
  "error": "already_confirmed",
  "message": "Импорт 0f6a7c2e-4d1b-45a8-9a3f-3c5d8e91b2a4 уже подтверждён; повторное подтверждение невозможно.",
  "import_id": "0f6a7c2e-4d1b-45a8-9a3f-3c5d8e91b2a4",
  "status": "confirmed",
  "confirmed_at": "2026-12-21T10:05:12.345Z"
}
```

---

## 6. Ошибка сохранения при подтверждении (`500 save_failed`)

```json
{
  "error": "save_failed",
  "message": "Не удалось сохранить импорт: хранилище недоступно: диск переполнен. Основное хранилище не изменено; подготовленный набор остался в статусе ожидания подтверждения.",
  "import_id": "0f6a7c2e-4d1b-45a8-9a3f-3c5d8e91b2a4",
  "status": "pending_confirmation"
}
```

После ответа `GET /api/import/{id}` по-прежнему показывает
`"status": "pending_confirmation"`, `"confirmed_at": null`; в основном
хранилище ничего не записано, ранее сохранённые данные не изменены. Повторный
`confirm` после устранения причины сохраняет набор целиком.

---

## 7. `DELETE /api/import/{id}` — отмена

```json
{
  "import_id": "0f6a7c2e-4d1b-45a8-9a3f-3c5d8e91b2a4",
  "status": "cancelled",
  "cancelled": true
}
```

Повторный запрос по тому же `id` или запрос статуса после отмены:

```json
{
  "error": "not_found",
  "message": "Импорт с идентификатором 0f6a7c2e-4d1b-45a8-9a3f-3c5d8e91b2a4 не найден."
}
```

Отмена подтверждённого импорта (`409`):

```json
{
  "error": "cannot_cancel_confirmed",
  "message": "Импорт 0f6a7c2e-4d1b-45a8-9a3f-3c5d8e91b2a4 уже подтверждён и сохранён в основном хранилище; отмена невозможна.",
  "import_id": "0f6a7c2e-4d1b-45a8-9a3f-3c5d8e91b2a4",
  "status": "confirmed",
  "confirmed_at": "2026-12-21T10:05:12.345Z"
}
```

---

## 8. Ошибки некорректного запроса

Неверный идентификатор (`400`):

```json
{
  "error": "invalid_id",
  "message": "Идентификатор импорта «not-a-uuid» имеет неверный формат (ожидается UUID)."
}
```

Пустой запрос (`400`):

```json
{
  "error": "empty_request",
  "message": "Не передано ни одного исходного файла. Передайте основной и дополнительный файлы."
}
```

Некорректный JSON (`400`):

```json
{
  "error": "invalid_json",
  "message": "Не удалось разобрать JSON-запрос: ..."
}
```

Некорректное содержимое JSON (`400`) — например, неизвестная роль:

```json
{
  "error": "invalid_request",
  "message": "В files[0] указана неизвестная роль «непонятная» (допустимо main или additional)."
}
```

Неподдерживаемый `Content-Type` (`415`):

```json
{
  "error": "unsupported_content_type",
  "message": "Ожидается multipart/form-data или application/json."
}
```
