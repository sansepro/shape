<div align="center">

# shape

**Шейпинг трафика Xray / Remnanode по аккаунтам**

[![Release](https://img.shields.io/badge/GitHub-Releases-24292f?style=flat-square)](https://github.com/sansepro/shape/releases)
[![Build](https://github.com/sansepro/shape/actions/workflows/release.yml/badge.svg)](https://github.com/sansepro/shape/actions/workflows/release.yml)
[![GHCR](https://img.shields.io/badge/GHCR-shape-24292f?style=flat-square)](https://github.com/sansepro/shape/pkgs/container/shape)

Rust · HTB / IFB · Netlink · Unix Socket

[Установка](#установка) · [Настройки](#настройки) · [Управление](#управление) · [Документация](#документация)

</div>

- Общий лимит канала и лимиты аккаунтов по входам Xray, отдельно для загрузки и отдачи.
- Пять режимов шейпинга, горячая загрузка профилей.
- Русскоязычный TUI, локальный API, Prometheus и Grafana.

## Установка

Linux, Docker Compose, Xray с поддержкой Unix webhook. Ядро: HTB, IFB, Flower, mirred, fq_codel.

### 1. Docker Compose

Добавьте сервис в существующий Compose с `remnanode`.

```yaml
services:
  shape:
    image: ghcr.io/sansepro/shape:latest
    container_name: shape
    restart: unless-stopped
    network_mode: "service:remnanode"
    depends_on:
      remnanode:
        condition: service_started
        restart: true
    cap_drop:
      - ALL
    cap_add:
      - NET_ADMIN
    security_opt:
      - no-new-privileges:true
    read_only: true
    volumes:
      - ./shape-data:/data
      - ./shape-config:/config:rw
    logging:
      driver: json-file
      options:
        max-size: "10m"
        max-file: "3"
    stop_grace_period: 60s
    healthcheck:
      test: ["CMD", "/usr/local/bin/shape", "--health"]
      interval: 30s
      timeout: 5s
      retries: 3
      start_period: 15s
```

```bash
docker compose up -d shape
```

### 2. Конфигурация

При первом запуске создаётся `shape-config/config.json` с правами `0600` и случайным токеном. `.env` не нужен. Если токен отсутствует, пуст или равен `null`, он генерируется автоматически; действующий токен сохраняется.

```bash
sudo cat shape-config/config.json
```

Укажите реальные теги Xray в `inbound_tags`. Пока оставьте `"dry_run": true`.

### 3. Xray

Добавьте в конец массива `routing.rules`:

```json
{
  "network": "tcp,udp",
  "webhook": {
    "url": "@shape:/api/connection",
    "headers": {
      "X-API-Key": "webhook_token"
    },
    "deduplication": 0
  },
  "outboundTag": "DIRECT"
}
```

Замените `webhook_token` значением из `config.json`. `DIRECT` должен существовать в `outbounds` и быть нужным маршрутом по умолчанию.

> [!IMPORTANT]
> Xray выбирает первое подходящее правило. Добавьте webhook и в более ранние правила, если они обслуживают управляемый трафик, сохраняя их маршруты. Catch-all может изменить поведение `IPIfNonMatch`.

### 4. Проверка и включение

Примените профиль Xray, перезапустите shape и переподключите клиента.

```bash
docker restart shape
docker exec shape shape status
docker exec -it shape shape top
```

Если соединения регистрируются (`mapped` растёт, видны аккаунты), установите `"dry_run": false`, снова перезапустите shape и переподключите клиента.

## Настройки

Основные параметры `shape-config/config.json`:

| Поле | По умолчанию | Назначение |
| --- | ---: | --- |
| `max_limit` | 100 | Лимит канала, Мбит/с на направление |
| `speed_client` | 10 | Максимум аккаунта, Мбит/с |
| `speed_client_min` | 2 | Потолок после снижения, Мбит/с |
| `mode` | `adaptive` | Режим шейпинга |
| `shape` / `ramp` / `recovery` | 60 / 60 / 30 | Нагрузка / снижение / простой, с |
| `threshold` | 70 | Порог нагрузки, % |
| `inbound_tags` | `["DEFAULT"]` | Управляемые входы |
| `dry_run` | `true` | Проверка без ограничения |

Необязательный `shape-config/profiles.json` переопределяет параметры по входам:

```json
{
  "inbounds": {
    "FAST": {
      "mode": "fixed",
      "speed_client": 30,
      "speed_client_min": 5
    }
  }
}
```

`FAST` должен быть в `inbound_tags`. Профили перечитываются автоматически; для изменения `config.json` нужен рестарт.

[Все параметры и режимы](docs/configuration.md) · [Пример config.json](examples/shape-config/config.json)

## Управление

```bash
docker exec -it shape shape top
```

Русский TUI: обзор, входы, аккаунты с email, диагностика и таблицы профилей. `1–5` — вкладки, `/` — поиск, `Enter` — подробности, `?` — помощь, `Q` — выход.

```bash
docker exec shape shape status
docker exec shape shape check
docker exec shape shape reload
```

## Обновление

> [!WARNING]
> При переходе со старой версии без меток владения TC сначала проверьте [сетевые правила](docs/diagnostics.md#владение-сетевыми-правилами): старая очистка могла затронуть чужие фильтры.

```bash
docker compose pull shape
docker compose up -d --force-recreate --no-deps shape
```

При переходе с HTTP обновите URL webhook на `@shape:/api/connection` или явно выберите `"event_backend": "http"`. [Подробнее о транспорте](docs/configuration.md#приём-событий).

## Документация

| Раздел | Содержание |
| --- | --- |
| [Конфигурация](docs/configuration.md) | Все 37 параметров, профили, режимы, транспорты |
| [Мониторинг](docs/monitoring.md) | TUI, CLI, API, Prometheus, Grafana |
| [Диагностика](docs/diagnostics.md) | Ошибки, сетевые backend, локальная сборка, безопасность |
| [Nginx](examples/nginx/README.md) | Необязательный пример WebSocket |

> [!NOTE]
> shape ограничивает распознанные TCP-соединения. Нативный UDP/QUIC не поддерживается. Неопознанный трафик проходит без ограничения (fail-open). Изолированная bridge-сеть предпочтительна; `NET_ADMIN` в host network затрагивает сеть хоста. [Ограничения](docs/diagnostics.md#границы-применения).
