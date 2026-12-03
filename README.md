# shape

Управление скоростью аккаунтов Xray / Remnanode. Rust · Unix Socket · HTB / IFB · Netlink · Flower / eBPF.

[![Release](https://img.shields.io/badge/GitHub-Releases-24292f?style=flat-square)](https://github.com/sansepro/shape/releases) [![Build](https://github.com/sansepro/shape/actions/workflows/release.yml/badge.svg)](https://github.com/sansepro/shape/actions/workflows/release.yml) [![GHCR](https://img.shields.io/badge/GHCR-shape-24292f?style=flat-square)](https://github.com/sansepro/shape/pkgs/container/shape)

[Установка](#установка) · [Xray](#xray) · [Настройки](#настройки) · [Управление](#управление)

## Возможности

- Общий лимит канала и лимиты аккаунтов по Inbound, отдельно для Upload и Download.
- Адаптивный шейпинг, пять режимов, горячая загрузка профилей.
- RTNETLINK, SOCK_DIAG, Flower, экспериментальный eBPF, восстановление правил.
- TUI, локальный Dashboard, HTTP API, Prometheus, Grafana.

## Установка

Linux, Docker Compose, Xray с поддержкой routing webhook через Unix Socket. Поддержка HTB, IFB, Flower, mirred и fq_codel в ядре. Предпочтительна изолированная Docker bridge-сеть.

Добавьте сервис `shape` в существующий `docker-compose.yml` (сервис ноды — `remnanode`):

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

При первом запуске создаётся `shape-config/config.json` со стандартными настройками и случайным `webhook_token` (64 hex-символа). Если токен отсутствует, пуст или равен `null`, он генерируется автоматически. Существующий корректный токен сохраняется. `.env` не требуется.

```bash
sudo cat shape-config/config.json
```

Укажите реальные `inbound_tags` из профиля Xray. По умолчанию используется `DEFAULT`, а `dry_run` включён. Каталог `/config` должен быть доступен для записи; созданный файл имеет права `0600`. Не публикуйте токен.

## Xray

В конец массива `routing.rules` добавьте правило:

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

Замените `webhook_token` значением из `shape-config/config.json`. По умолчанию события передаются через abstract Unix Socket `@shape` в общем network namespace. Дополнительный volume не требуется. HTTP-порт используется только для локального управления. Если изменён `unix_socket`, замените имя сокета в URL. `DIRECT` должен существовать в `outbounds` и соответствовать нужному маршруту по умолчанию. Xray выбирает первое подходящее правило: если трафик обрабатывается более ранними правилами, добавьте блок `webhook` и в них, сохраняя исходные маршруты. При `IPIfNonMatch` новый catch-all может изменить маршрутизацию; проверьте профиль перед применением.

Примените профиль Xray, перезапустите shape, переподключите клиента и проверьте регистрацию соединений:

```bash
docker restart shape
docker exec shape shape status
docker exec -it shape shape top
```

После проверки установите `"dry_run": false` в `config.json`, снова перезапустите shape и переподключите клиента.

Контроллер поддерживает TCP-сокеты, в том числе RAW/TCP + REALITY при корректных полях webhook (`email`, `inboundTag`, `source`, `inboundLocal`). HTTP/2 и XHTTP требуют проверки сопоставления сокетов. Нативный UDP/QUIC не поддерживается; `tcp,udp` в правиле маршрутизации не добавляет поддержку UDP-сокетов. Неопознанный трафик не ограничивается (fail-open).

[Пример Nginx](examples/nginx/README.md) · [Скрипт добавления webhook](patch_profile.py)

## Настройки

`shape-config/config.json` — основные параметры (скорости в Мбит/с, время в секундах):

| Поле | По умолчанию | Назначение |
| --- | ---: | --- |
| `max_limit` | 100 | Общий лимит на направление |
| `speed_client` | 10 | Потолок аккаунта |
| `speed_client_min` | 2 | Потолок после шейпинга |
| `mode` | `adaptive` | Режим |
| `shape` | 60 | Накопленное время высокой нагрузки |
| `ramp` | 60 | Время снижения |
| `recovery` | 30 | Время низкой нагрузки до восстановления |
| `threshold` | 70 | Порог нагрузки, % |
| `inbound_tags` | `["DEFAULT"]` | Управляемые Inbound |
| `event_backend` | `unix` | Приём событий (`unix` / `http`) |
| `unix_socket` | `@shape` | Имя abstract-сокета |
| `webhook_port` | 9876 | Локальный порт управления |
| `dry_run` | `true` | Классификация без ограничения |

Устройства одного аккаунта в одном Inbound используют общий лимит. При нехватке общей полосы гарантии HTB уменьшаются. Режимы: `fixed`, `adaptive`, `congestion`, `hybrid`, `quota`.

### Профили Inbound

`shape-config/profiles.json` (необязательный файл):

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

Тег `FAST` должен присутствовать в `inbound_tags`. Остальные параметры наследуются из `config.json`. Профили перечитываются автоматически; изменение основного файла требует рестарта.

[Все параметры и режимы](docs/configuration.md) · [Полный пример config.json](examples/shape-config/config.json)

## Управление

```bash
docker exec -it shape shape top
docker exec shape shape status
docker exec shape shape users
docker exec shape shape flows
docker exec shape shape check
docker exec shape shape reload
docker exec shape shape metrics
```

`top` — вкладки Overview, Inbounds, Accounts, Diagnostics, Profiles. `1–5` — вкладки, `/` — поиск, `S` — сортировка, `?` — помощь, `Q` — выход.

[Мониторинг и API](docs/monitoring.md) · [Grafana](monitoring/grafana-shape.json) · [Prometheus](monitoring/prometheus.yml) · [Диагностика и eBPF](docs/diagnostics.md)

## Обновление

При переходе с HTTP замените URL webhook на `@shape:/api/connection` во всех соответствующих правилах Xray. Старый `config.json` без `event_backend` автоматически использует Unix; токен и профили сохраняются. Для сохранения HTTP явно установите `"event_backend": "http"`.

```bash
docker compose pull shape
docker compose up -d --force-recreate --no-deps shape
```

Образы AMD64 / ARM64 публикуются в `ghcr.io/sansepro/shape` только при публикации GitHub Release. Push, pull request и отдельная отправка тега сборку не запускают.

Для старых сборок Xray установите `"event_backend": "http"` и используйте `http://127.0.0.1:9876/api/connection` (порт из `webhook_port`). В режиме `unix` этот HTTP endpoint закрыт. API управления слушает `127.0.0.1` в namespace ноды. Публикация порта не требуется. Запись профилей через API отключена по умолчанию. Не запускайте два контроллера в одном namespace. Проверяйте поддержку выбранного backend на целевом ядре.
