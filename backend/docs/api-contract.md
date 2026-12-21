# API-контракт сервиса импорта

Базовый адрес по умолчанию: `http://127.0.0.1:3000` (переопределяется переменной
окружения `IMPORT_BIND`). Все ответы — JSON в UTF-8 (`Content-Type:
application/json`).

## Общая модель двухэтапного импорта

1. `POST /api/import/preview` — сервис читает исходные файлы, нормализует и
   проверяет данные, формирует отчёт и **временно** сохраняет подготовленный
   набор в памяти. В основное хранилище ничего не записывается.
2. Клиент показывает отчёт пользователю.
   * Если `report.summary.can_confirm == true` (критических ошибок нет),
     пользователь может подтвердить импорт.
   * Если `can_confirm == false`, подтверждение будет отклонено с кодом 409;
     пользователь должен исправить файлы и повторить предварительную проверку.
   * Временный набор можно удалить в любой момент до подтверждения через
     `DELETE /api/import/{id}`.
3. `POST /api/import/{id}/confirm` — сервис повторно проверяет подготовленный
   набор и **атомарно** сохраняет его в основном хранилище (`ImportRepository`).
   При ошибке проверки или сохранения основные данные не меняются; при ошибке
   сохранения набор остаётся во временном хранилище в статусе
   `pending_confirmation`, и подтверждение можно повторить после устранения
   причины.
4. После успешного подтверждения импорт имеет статус `confirmed`; повторное
   подтверждение и отмена подтверждённого импорта запрещены (409).

Статусы импорта:

| Статус | Значение |
| --- | --- |
| `pending_confirmation` | Данные подготовлены и ждут подтверждения (хранятся временно, в памяти). |
| `confirmed` | Импорт подтверждён и сохранён в основном хранилище. |
| `cancelled` | Временный набор удалён запросом отмены (возвращается только в ответе на `DELETE`; после этого импорт не существует — 404). |

## Формат проблемы (`Issue`)

Каждая ошибка и предупреждение в отчёте имеет поля:

| Поле | Тип | Описание |
| --- | --- | --- |
| `severity` | `"error"` \| `"warning"` | Критическая ошибка блокирует подтверждение; предупреждение — нет. |
| `code` | строка (`snake_case`) | Машиночитаемый тип проблемы, например `missing_sheet`, `invalid_pair_count`. |
| `type` | строка | Человекочитаемый тип проблемы на русском языке. |
| `file` | строка | Имя исходного файла (или `(набор данных)` для ошибок повторной проверки без привязки к файлу). |
| `sheet` | строка \| `null` | Имя листа, если применимо. |
| `row` | число \| `null` | Номер строки исходного листа (с единицы), если известен. |
| `column` | строка \| `null` | Имя столбца, если применимо. |
| `message` | строка | Понятное человеку описание проблемы. |

В отчёте критические ошибки идут первыми, затем предупреждения; внутри группы —
сортировка по файлу, листу, строке, коду и тексту.

## Эндпоинты

### `GET /health`

Проверка доступности сервиса.

**Ответ 200**

```json
{
  "status": "ok",
  "service": "import-backend",
  "version": "0.1.0"
}
```

---

### `POST /api/import/preview`

Предварительная проверка исходных файлов. Принимает **либо**
`multipart/form-data`, **либо** `application/json`. Другие типы содержимого —
`415 unsupported_content_type`. Максимальный размер тела — 128 МиБ.

#### Вариант A. `multipart/form-data`

Каждый файл — отдельное файловое поле формы.

* Имя поля `main` явно задаёт роль «основной файл» (`raspisanie_gpt`);
* имя поля `additional` явно задаёт роль «дополнительный файл»
  (`grafik_nagruzka_2026`);
* любые другие имена полей допустимы — роль файла определяется автоматически
  по его содержимому (по набору листов и заголовков). Автоопределение также
  работает для файлов с именами полей `main`/`additional`.
* Имя файла берётся из `filename` поля формы.

Пример:

```bash
curl -X POST http://127.0.0.1:3000/api/import/preview \
  -F "main=@data/raspisanie_gpt.xlsx" \
  -F "additional=@data/grafik_nagruzka_2026.xlsx"
```

#### Вариант B. `application/json`

Два взаимозаменяемых вида тела.

1. Список файлов:

```json
{
  "files": [
    { "name": "raspisanie_gpt.xlsx", "content_base64": "<base64>" },
    { "name": "grafik_nagruzka_2026.xlsx", "role": "additional", "content_base64": "<base64>" }
  ]
}
```

Для элемента `files` поддерживаются поля:

* `name` (или `filename`) — имя файла; по умолчанию `file-1`, `file-2`, …;
* `role` — необязательно: `main` / `основной` либо `additional` /
  `дополнительный`; пустая строка или отсутствие — автоопределение. Любое
  другое значение — `400 invalid_request`;
* `content_base64` (псевдонимы `base64`, `content`) — содержимое файла в
  base64 (стандартный алфавит, с паддингом или без; пробелы игнорируются).

2. Короткая форма с двумя base64-строками (роли заданы явно):

```json
{
  "main": "<base64 основного файла>",
  "additional": "<base64 дополнительного файла>"
}
```

Поля `main`/`additional` используются, только если список `files` пуст или
отсутствует.

#### Успешный ответ `200 OK`

Предварительная проверка **всегда** возвращает 200, если запрос корректен, даже
при наличии критических ошибок в данных: клиент должен показать отчёт.

```json
{
  "import_id": "6b1c3f9e-6f0b-4a8e-a5a5-0e4f2e7c1a11",
  "status": "pending_confirmation",
  "files": [
    { "name": "raspisanie_gpt.xlsx", "declared_role": "main", "size_bytes": 335472 },
    { "name": "grafik_nagruzka_2026.xlsx", "declared_role": "additional", "size_bytes": 42743 }
  ],
  "report": {
    "summary": { "total": 341, "errors": 0, "warnings": 341, "can_confirm": true },
    "statistics": { "...": "см. docs/sample-responses.md" },
    "issues": [
      {
        "severity": "warning",
        "code": "teacher_mismatch_between_files",
        "type": "Расхождение преподавателей между файлами",
        "file": "grafik_nagruzka_2026.xlsx",
        "sheet": "Преподы актуально",
        "row": 12,
        "column": "Преподаватель",
        "message": "…"
      }
    ]
  }
}
```

* `declared_role` — явно указанная роль файла (`"main"`, `"additional"`) или
  `null`, если роль определялась автоматически.
* `report.summary`: `total` — всего проблем, `errors` — критические,
  `warnings` — предупреждения, `can_confirm` — `errors == 0`.

#### Ошибки запроса

| HTTP | `error` | Когда |
| --- | --- | --- |
| 400 | `empty_request` | Не передан ни один непустой файл (пустой multipart, пустой JSON, только текстовые поля). |
| 400 | `invalid_json` | Тело с `Content-Type: application/json` не разбирается как JSON / не соответствует схеме. |
| 400 | `invalid_request` | Некорректное содержимое JSON-запроса: отсутствует `content_base64`, неверный base64, неизвестная роль. |
| 400 | `invalid_multipart` | Не удалось разобрать multipart-запрос или прочитать поле файла. |
| 415 | `unsupported_content_type` | `Content-Type` не `multipart/form-data` и не `application/json`. |

---

### `GET /api/import/{id}`

Статус импорта и отчёт предварительной проверки.

**Ответ 200**

```json
{
  "import_id": "6b1c3f9e-6f0b-4a8e-a5a5-0e4f2e7c1a11",
  "status": "pending_confirmation",
  "created_at": "2026-12-21T10:00:00Z",
  "updated_at": "2026-12-21T10:00:00Z",
  "confirmed_at": null,
  "files": [
    { "name": "raspisanie_gpt.xlsx", "declared_role": "main", "size_bytes": 335472 }
  ],
  "report": { "...": "тот же отчёт, что вернул preview" }
}
```

После подтверждения `status` = `"confirmed"`, `confirmed_at` заполнен.

**Ошибки:** `400 invalid_id` (не UUID), `404 not_found` (импорт не найден или
был отменён).

---

### `GET /api/import/{id}/data`

Подготовленный нормализованный набор данных (до подтверждения — временный;
после подтверждения — сохранённый) и его сводка.

**Ответ 200**

```json
{
  "import_id": "6b1c3f9e-6f0b-4a8e-a5a5-0e4f2e7c1a11",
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
    "groups": [ "...Group..." ],
    "teachers": [ "...Teacher..." ],
    "disciplines": [ "...Discipline..." ],
    "offerings": [ "...Offering..." ],
    "rooms": [ "...Room..." ],
    "assignments": [ "...Assignment..." ],
    "workload": [ "...WorkloadItem..." ]
  }
}
```

Описание структур — в `src/model.rs` и разделе «Структуры данных» README.
Неизвестные значения представлены `null`, исходные написания сохранены в
полях `*_raw`, `name_variants`, `sources`.

**Ошибки:** `400 invalid_id`, `404 not_found`.

---

### `POST /api/import/{id}/confirm`

Подтверждение импорта. Тело запроса не требуется.

Сервис:

1. проверяет, что импорт существует и ещё не подтверждён;
2. повторно валидирует подготовленный набор (`validate_dataset`) и объединяет
   найденные критические ошибки с ошибками отчёта preview;
3. при отсутствии критических ошибок вызывает `ImportRepository::save` —
   атомарное сохранение всего набора целиком;
4. только после успешного сохранения переводит импорт в статус `confirmed`.

**Ответ 200**

```json
{
  "import_id": "6b1c3f9e-6f0b-4a8e-a5a5-0e4f2e7c1a11",
  "status": "confirmed",
  "saved": true,
  "confirmed_at": "2026-12-21T10:05:00Z",
  "dataset": {
    "groups": 48,
    "teachers": 94,
    "disciplines": 172,
    "offerings": 196,
    "rooms": 62,
    "assignments": 231,
    "workload": 402
  },
  "report": { "total": 341, "errors": 0, "warnings": 341, "can_confirm": true }
}
```

**Ошибки**

| HTTP | `error` | Дополнительные поля | Когда |
| --- | --- | --- | --- |
| 400 | `invalid_id` | — | `id` не UUID. |
| 404 | `not_found` | — | Импорт не найден / отменён. |
| 409 | `already_confirmed` | `import_id`, `status: "confirmed"`, `confirmed_at`, `message` | Импорт уже подтверждён. Данные в хранилище не меняются. |
| 409 | `confirmation_blocked` | `import_id`, `status: "pending_confirmation"`, `summary`, `errors: [Issue]`, `message` | Есть критические ошибки (в отчёте preview или выявленные повторной проверкой). В хранилище ничего не записано; набор остаётся в ожидании, его можно отменить. |
| 500 | `save_failed` | `import_id`, `status: "pending_confirmation"`, `message` | Хранилище вернуло ошибку сохранения. Никаких частичных данных не сохранено; ранее сохранённые данные не изменены; подтверждение можно повторить. |

Пример `409 confirmation_blocked`:

```json
{
  "error": "confirmation_blocked",
  "message": "Подтверждение невозможно: в отчёте предварительной проверки есть критические ошибки (2). Исправьте исходные файлы и повторите предварительную проверку.",
  "import_id": "…",
  "status": "pending_confirmation",
  "summary": { "total": 2, "errors": 2, "warnings": 0, "can_confirm": false },
  "errors": [
    {
      "severity": "error",
      "code": "missing_sheet",
      "type": "Отсутствует обязательный лист",
      "file": "grafik_nagruzka_2026.xlsx",
      "sheet": "Группы",
      "row": null,
      "column": null,
      "message": "…"
    }
  ]
}
```

---

### `DELETE /api/import/{id}`

Отмена импорта: удаляет временный подготовленный набор из памяти. Основное
хранилище не затрагивается.

**Ответ 200**

```json
{
  "import_id": "6b1c3f9e-6f0b-4a8e-a5a5-0e4f2e7c1a11",
  "status": "cancelled",
  "cancelled": true
}
```

После отмены все запросы к этому `id` возвращают `404 not_found`.

**Ошибки**

| HTTP | `error` | Дополнительные поля | Когда |
| --- | --- | --- | --- |
| 400 | `invalid_id` | — | `id` не UUID. |
| 404 | `not_found` | — | Импорт не найден / уже отменён. |
| 409 | `cannot_cancel_confirmed` | `import_id`, `status: "confirmed"`, `confirmed_at`, `message` | Импорт уже подтверждён и сохранён; отмена невозможна. |

---

## Общие ошибки

Формат ошибки:

```json
{ "error": "<код>", "message": "<человекочитаемое описание>" }
```

У некоторых ошибок есть дополнительные поля (`import_id`, `status`,
`confirmed_at`, `summary`, `errors`) — см. таблицы выше.
