# Rust-сервер

Реализация RTMP-сервера на Rust с раздачей живого FLV-потока по HTTP.

## Возможности

- Приём RTMP-потоков
- Рассылка аудио и видео зрителям
- HTTP-доставка FLV-потока
- Эндпоинт состояния стрима
- Health-check
- Grace-период при потере соединения
- Кэширование AAC и AVC sequence headers
- Ограничение очереди для медленных зрителей
- JSON-логирование
- Запуск через Docker Compose
- Нагрузочное тестирование на одинаковых сценариях с Go-версией

## Структура

```text
rust/
├── src/
│   ├── main.rs
│   ├── config.rs
│   ├── domain/
│   ├── hub/
│   ├── rtmp/
│   ├── repository.rs
│   └── http.rs
├── Cargo.toml
├── Cargo.lock
└── Dockerfile
```

Основные компоненты:

- `main.rs` — запуск RTMP- и HTTP-серверов
- `config.rs` — конфигурация приложения
- `domain/` — модель и lifecycle стрима
- `hub/` — комнаты и распространение кадров
- `rtmp/` — обработка RTMP-соединений
- `repository.rs` — хранилище в памяти
- `http.rs` — HTTP-маршруты и FLV-поток

## Порты

По умолчанию сервер слушает те же адреса, что и Go-версия:

| Переменная | Значение по умолчанию |
|---|---|
| `RTMP_ADDR` | `:1935` |
| `HTTP_ADDR` | `:8080` |

Одновременно с Go-сервером на этих портах его запускать нельзя.

Docker Compose публикует Rust наружу на других портах:

| Сервис | RTMP | HTTP |
|---|---:|---:|
| `rust-server` | `1936` | `8081` |

## Нативный запуск

Перейти в каталог:

```bash
cd rust
```

Собрать и запустить с адресами по умолчанию:

```bash
cargo run --release
```

Задать параметры через переменные окружения:

```bash
RTMP_ADDR=:1936 \
HTTP_ADDR=:8081 \
RTMP_READ_TIMEOUT=5s \
GRACE_TIMEOUT=30s \
RUST_LOG=info \
cargo run --release
```

Запуск в PowerShell:

```powershell
$env:RTMP_ADDR=":1936"
$env:HTTP_ADDR=":8081"
$env:RTMP_READ_TIMEOUT="5s"
$env:GRACE_TIMEOUT="30s"
$env:RUST_LOG="info"
cargo run --release
```

Адреса `:1936` и `:8081` нужны, чтобы Rust работал рядом с Go. Если Go не запущен, можно не задавать переменные и остаться на `:1935` и `:8080`.

## Запуск через Docker Compose

Команды выполняются из корня репозитория, не из `rust/`.

Создайте файл окружения:

```bash
cp .env.example .env
```

Соберите и запустите сервисы:

```bash
docker compose build
docker compose up -d
```

Проверить Rust-сервис:

```bash
curl http://127.0.0.1:8081/healthz
```

Ожидаемый ответ:

```text
ok
```

Остановить сервисы:

```bash
docker compose down
```

## Публикация тестового потока

Если Rust запущен через Docker Compose на порту `1936`:

```bash
ffmpeg -hide_banner -re \
  -f lavfi -i testsrc=size=640x360:rate=30 \
  -f lavfi -i sine=frequency=1000 \
  -c:v libx264 \
  -preset ultrafast \
  -tune zerolatency \
  -pix_fmt yuv420p \
  -g 30 \
  -c:a aac \
  -f flv \
  rtmp://127.0.0.1:1936/live/test
```

Если сервер запущен нативно на порту по умолчанию `1935`:

```bash
ffmpeg -hide_banner -re \
  -f lavfi -i testsrc=size=640x360:rate=30 \
  -f lavfi -i sine=frequency=1000 \
  -c:v libx264 \
  -preset ultrafast \
  -tune zerolatency \
  -pix_fmt yuv420p \
  -g 30 \
  -c:a aac \
  -f flv \
  rtmp://127.0.0.1:1935/live/test
```

Для остановки FFmpeg нажмите `q` в терминале.

## Просмотр состояния

Через Docker Compose:

```bash
curl http://127.0.0.1:8081/status/test
```

При нативном запуске на порту по умолчанию:

```bash
curl http://127.0.0.1:8080/status/test
```

Пример ответа:

```json
{
  "key": "test",
  "status": "live",
  "message": "В эфире",
  "updated_at": "2026-12-07T12:00:00Z"
}
```

Возможные состояния:

- `live` — стрим публикуется
- `interrupted` — соединение потеряно, идёт grace-период
- `offline` — стрим завершён

## Просмотр FLV-потока

Скачать поток с Compose-порта:

```bash
curl -m 5 \
  -o rust.flv \
  http://127.0.0.1:8081/live/test.flv
```

Проверить содержимое файла:

```bash
ffprobe -v error \
  -show_entries stream=codec_name,codec_type,width,height \
  -of default=noprint_wrappers=1 \
  rust.flv
```

Ожидаемые кодеки:

- видео: `h264`
- аудио: `aac`

## HTTP API

| Метод | Путь | Описание |
|---|---|---|
| `GET` | `/live/{key}` | FLV-поток |
| `GET` | `/live/{key}.flv` | FLV-поток с суффиксом `.flv` |
| `GET` | `/status/{key}` | Состояние стрима |
| `GET` | `/healthz` | Проверка доступности |

Неизвестный поток для `/live/{key}` и `/status/{key}` возвращает `404`.

Пример ошибки:

```json
{
  "error": "stream not found"
}
```

## Конфигурация

Основные переменные окружения перечислены в [../.env.example](../.env.example).

| Переменная | Значение по умолчанию | Назначение |
|---|---|---|
| `RTMP_ADDR` | `:1935` | Адрес RTMP-сервера |
| `HTTP_ADDR` | `:8080` | Адрес HTTP-сервера |
| `RTMP_READ_TIMEOUT` | `5s` | Таймаут чтения RTMP-соединения |
| `GRACE_TIMEOUT` | `30s` | Время до состояния `offline` |
| `RUST_LOG` | `info` | Уровень логирования Rust |

Процесс не загружает `.env` автоматически. Переменные можно задать вручную или передать через Docker Compose.

## Архитектура

```text
FFmpeg / RTMP-публикатор
           |
           | RTMP
           v
      RTMP-сервер
           |
           | Аудио и видео-фреймы
           v
      Комната потока
           |
           | FLV-фреймы
           v
      HTTP-зрители
```

Публикация потока:

1. FFmpeg устанавливает RTMP-соединение.
2. Сервер выполняет handshake и обрабатывает `publish`.
3. Для ключа потока создаётся комната.
4. Аудио- и видеофреймы передаются в комнату.
5. Комната отправляет фреймы подписчикам.
6. HTTP-клиент получает их в виде живого FLV-потока.

Каждый RTMP-поток представляется комнатой с соответствующим ключом. Комната:

- кэширует AAC и AVC sequence headers;
- раздаёт кадры зрителям;
- ограничивает очередь каждого зрителя;
- не блокирует сервер при медленном подключении;
- удаляет зрителей после отключения.

Соответствие модулей:

| Шаг | Модуль |
|---|---|
| Конфигурация и запуск | `config.rs`, `main.rs` |
| RTMP-соединение | `rtmp/` |
| Состояние стрима | `domain/` |
| Хранение состояния | `repository.rs` |
| Комната и кадры | `hub/` |
| FLV и JSON API | `http.rs` |

## Ограничение медленных зрителей

Каждый зритель получает отдельную очередь.

Параметры реализации:

- ёмкость очереди: 256 фреймов;
- медленный зритель не блокирует остальных;
- при переполнении очереди кадры для этого зрителя отбрасываются;
- закрытые соединения удаляются из комнаты;
- видео начинается с ключевого кадра.

## Проверка

Команды выполняются из каталога `rust/`:

```bash
cargo test
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
```

## Нагрузочное тестирование

Общий стенд находится в [bench/](../bench/).

Описание методики: [bench/README.md](../bench/README.md)

Итоговые результаты: [bench/RESULTS.md](../bench/RESULTS.md)

Запуск на Windows из каталога `bench`:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\run.ps1
```

Стандартный запуск включает:

- 4 сценария;
- 3 повторения каждого сценария;
- длительность одного прогона — 60 секунд;
- отдельное выполнение Go и Rust;
- сбор CPU, RSS, throughput и количества ошибок.

## Ограничения

- Состояние хранится только в памяти
- Нет постоянного хранилища
- Нет аутентификации RTMP-публикаторов
- Нет транскодирования
- Нет записи потока на диск
- Нет поддержки HLS или DASH
- Реализация рассчитана в основном на один экземпляр сервера
- Нагрузочные результаты зависят от конкретного оборудования
- Время доставки ingest-to-egress не измеряется бенчмарком
- Docker и Docker Compose могут не запускаться на тестовой машине

## Используемые технологии

- Rust 2021
- Tokio
- Axum
- rml_rtmp
- tracing
- serde
- chrono
- async-stream
