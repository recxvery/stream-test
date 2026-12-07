# stream_test

Сравнение Go и Rust реализаций RTMP-сервера с поддержкой HTTP-FLV потоков.

## О проекте

Проект содержит две реализации одного серверного мини-сервиса:

- [go-realized/](go-realized/) — версия на Go
- [rust/](rust/) — версия на Rust
- [bench/](bench/) — нагрузочный тест и результаты сравнения

Обе версии принимают аудио и видео через RTMP, раздают живые FLV-потоки по HTTP и предоставляют одинаковые эндпоинты.

Проект предназначен для изучения и сравнения Go и Rust, а не для использования как готовая production-платформа.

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
- Нагрузочное тестирование на одинаковых сценариях

## Структура проекта

```text
test_anjlab/
├── go-realized/       Реализация сервера на Go
├── rust/              Реализация сервера на Rust
├── bench/             Клиент и сценарии нагрузочного теста
├── docker-compose.yml Общий запуск двух реализаций
├── .env.example       Пример переменных окружения
└── README.md          Общая документация проекта
```

## Реализации

| Реализация | RTMP порт | HTTP порт | Документация |
|---|---:|---:|---|
| Go | `1935` | `8080` | [go-realized/README.md](go-realized/README.md) |
| Rust | `1936` через Compose | `8081` через Compose | [rust/README.md](rust/README.md) |

При локальном запуске обе реализации могут использовать одинаковые порты `1935` и `8080`. Запускать их одновременно в таком случае нельзя.

Docker Compose запускает Go на внешних портах `1935` и `8080`, а Rust — на внешних портах `1936` и `8081`.

| Сервис | RTMP | HTTP |
|---|---:|---:|
| `go-server` | `1935` | `8080` |
| `rust-server` | `1936` | `8081` |

## Быстрый запуск через Docker

Создайте файл окружения:

```bash
cp .env.example .env
```

Соберите и запустите оба сервиса:

```bash
docker compose build
docker compose up -d
```

Проверить Go-сервис:

```bash
curl http://127.0.0.1:8080/healthz
```

Проверить Rust-сервис:

```bash
curl http://127.0.0.1:8081/healthz
```

Оба запроса должны вернуть:

```text
ok
```

Остановить сервисы:

```bash
docker compose down
```

## Публикация тестового потока

### Go-сервер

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

### Rust-сервер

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

Для остановки FFmpeg нажмите `q` в терминале.

## Просмотр состояния

Проверить статус потока на Go-сервере:

```bash
curl http://127.0.0.1:8080/status/test
```

Проверить статус потока на Rust-сервере:

```bash
curl http://127.0.0.1:8081/status/test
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

Скачать Go-поток:

```bash
curl -m 5 \
  -o go.flv \
  http://127.0.0.1:8080/live/test.flv
```

Скачать Rust-поток:

```bash
curl -m 5 \
  -o rust.flv \
  http://127.0.0.1:8081/live/test.flv
```

Проверить содержимое FLV-файла:

```bash
ffprobe -v error \
  -show_entries stream=codec_name,codec_type,width,height \
  -of default=noprint_wrappers=1 \
  go.flv
```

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

## Нативный запуск Go

Перейти в каталог:

```bash
cd go-realized
```

Установить зависимости:

```bash
go mod download
```

Запустить сервер:

```bash
RTMP_ADDR=:1935 \
HTTP_ADDR=:8080 \
RTMP_READ_TIMEOUT=5s \
GRACE_TIMEOUT=30s \
LOG_LEVEL=info \
go run ./cmd
```

Запуск в PowerShell:

```powershell
$env:RTMP_ADDR=":1935"
$env:HTTP_ADDR=":8080"
$env:RTMP_READ_TIMEOUT="5s"
$env:GRACE_TIMEOUT="30s"
$env:LOG_LEVEL="info"
go run ./cmd
```

Подробная документация: [go-realized/README.md](go-realized/README.md)

## Нативный запуск Rust

Перейти в каталог:

```bash
cd rust
```

Собрать и запустить:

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

Подробная документация: [rust/README.md](rust/README.md)

## Конфигурация

Основные переменные окружения перечислены в [.env.example](.env.example).

| Переменная | Значение по умолчанию | Назначение |
|---|---|---|
| `RTMP_ADDR` | `:1935` | Адрес RTMP-сервера |
| `HTTP_ADDR` | `:8080` | Адрес HTTP-сервера |
| `RTMP_READ_TIMEOUT` | `5s` | Таймаут чтения RTMP-соединения |
| `GRACE_TIMEOUT` | `30s` | Время до состояния `offline` |
| `LOG_LEVEL` | `info` | Уровень логирования Go |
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

## Ограничение медленных зрителей

Каждый зритель получает отдельную очередь.

Параметры реализации:

- ёмкость очереди: 256 фреймов;
- медленный зритель не блокирует остальных;
- при переполнении очереди кадры для этого зрителя отбрасываются;
- закрытые соединения удаляются из комнаты;
- видео начинается с ключевого кадра.

## Структура Go-реализации

```text
go-realized/
├── cmd/
│   └── main.go
├── internal/
│   ├── config/
│   ├── domain/
│   ├── hub/
│   ├── repository/
│   ├── rtmp/
│   └── transport/
│       └── http_api/
├── Dockerfile
├── go.mod
└── go.sum
```

Основные компоненты:

- `cmd/main.go` — запуск RTMP- и HTTP-серверов
- `internal/config` — конфигурация приложения
- `internal/domain` — состояния и lifecycle стрима
- `internal/hub` — комнаты и FLV-фреймы
- `internal/repository` — хранилище в памяти
- `internal/rtmp` — обработка RTMP-соединений
- `internal/transport/http_api` — HTTP-маршруты

## Структура Rust-реализации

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

## Проверка Go

```bash
cd go-realized
go test -count=1 ./...
go vet ./...
go build ./cmd
```

## Проверка Rust

```bash
cd rust
cargo test
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
```

## Нагрузочное тестирование

Нагрузочный стенд находится в [bench/](bench/).

Запуск на Windows:

```powershell
cd bench
powershell -NoProfile -ExecutionPolicy Bypass -File .\run.ps1
```

Описание методики: [bench/README.md](bench/README.md)

Итоговые результаты: [bench/RESULTS.md](bench/RESULTS.md)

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

## Результаты тестовой среды

В репозитории представлены результаты тестирования на Windows:

| Компонент | Версия / характеристика |
|---|---|
| Go | 1.27.4 |
| Rust | 1.100.1 |
| FFmpeg | 9.1 |
| CPU | Intel Core i5-4590 |
| RAM | 16 ГБ |
| Docker | отсутствовал во время тестирования |

Из-за этого Docker Compose не был запущен на исходной тестовой машине.

Все абсолютные результаты нагрузочного теста следует использовать только для сравнения реализаций в одинаковых условиях этой машины.

## Используемые технологии

### Go

- Go 1.27
- Echo v5
- go-rtmp
- slog
- errgroup
- горутинная и синхронная обработка состояния

### Rust

- Rust 2021
- Tokio
- Axum
- rml_rtmp
- tracing
- serde
- chrono
- async-stream
