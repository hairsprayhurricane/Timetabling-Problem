# Loader

Запускайте `timetabling.exe`. Рядом с ним должен находиться `timetabling-backend.exe`. Готовый запускатель в репозитории использует среду выполнения .NET 10 для Windows x64.

В checkout используется `data/timetabling.sqlite3` в корне. В отдельно распакованной сборке рабочая база находится в `%LOCALAPPDATA%\Timetabling\data\timetabling.sqlite3`. Путь можно указать через `--db <file>`. Журналы создаются в `logs` рядом с папкой `data`.

- `--port <0..65535>` задаёт предпочтительный порт. При значении 0 или занятом порте сервер получает свободный порт от Windows. Старые параметры `--frontend-port` и `--backend-port` указывают тот же общий порт.
- `--frontend <dir>` задаёт путь к сборке интерфейса.
- `--no-browser` запускает сервер без открытия браузера.

## Сборка для Windows x64

Установите .NET 10 SDK, Rust MSVC и Visual Studio Build Tools. Из корня репозитория выполните:

```powershell
dotnet publish src/Timetabling.Loader.csproj -c Release -r win-x64 --self-contained true -p:PublishSingleFile=true -o src/bin/distribution
```

Проект собирает Rust-бэкенд через Cargo и включает его в выходную папку, а также копирует собранный интерфейс из `frontend/dist`. Для установки перенесите папку целиком и запускайте `timetabling.exe`.
