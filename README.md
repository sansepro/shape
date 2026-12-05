<div align="center">

# shape

**Управление скоростью TCP-аккаунтов Xray и Remnanode**

Controller · Agent · HTB/IFB · Rust · gRPC

[![Release](https://img.shields.io/github/v/release/sansepro/shape?style=flat-square)](https://github.com/sansepro/shape/releases) [![Build](https://img.shields.io/github/actions/workflow/status/sansepro/shape/release.yml?style=flat-square)](https://github.com/sansepro/shape/actions)

[Установка](#установка-controller) · [Агент](#подключение-agent) · [Обновление](#обновление) · [Конфигурация](docs/configuration.md) · [Мониторинг](docs/monitoring.md) · [Диагностика](docs/diagnostics.md)

</div>

## Возможности

- Центральная панель управления: агенты, наборы настроек, переиспользуемые профили, исключения email и статистика.
- Ограничение TCP-трафика отдельно для каждой пары `Inbound Tag + email` на агенте; общая скорость для соединений одного аккаунта в пределах входа.
- Fixed, Adaptive, Congestion, Hybrid, Quota; плавное снижение и восстановление скорости.
- Нативные RTNETLINK/SOCK_DIAG, Flower или опциональный eBPF; резервные `tc` и `ss` в режимах `auto`.
- Горячее применение ревизий, автономная работа агента при потере Controller, удаление только принадлежащих shape сетевых правил.
- Один HTTPS-домен для Web UI, регистрации и gRPC. Нет публичного порта 9443 и входящих управляющих портов Agent.
- Protobuf-телеметрия, дельты полей аккаунтов по подписке, SSE в панели, история за 24 часа в SQLite.
- Учётная запись администратора, TOTP 2FA с QR-кодом и резервными кодами.

## Архитектура

```text
                      https://shape.example.com:443
                               │
Браузер ── HTTPS / SSE ────────┤ Nginx / Caddy
Agent A ── gRPC / HTTP/2 ──────┤       │
Agent B ── gRPC / HTTP/2 ──────┘       ├── HTTP :8080 ── Controller / Web UI
                                      └── h2c :9443 ─── Controller / gRPC
                                                               │
                                                             SQLite

На каждом узле:  Xray ── Unix Socket @shape ── Agent ── HTB/IFB
```

Контроллер не находится на пути пользовательского трафика. Agent самостоятельно классифицирует сокеты и применяет последнюю подтверждённую конфигурацию. Прокси завершает публичный TLS. Agent проверяет сертификат HTTPS-домена и доказывает владение своим приватным ключом подписанием одноразового запроса Controller; прокси не передаёт доверенные клиентские идентификаторы. Участок прокси → Controller использует приватную сеть (HTTP/h2c), а не сквозной mTLS.

## Установка Controller

Требования: Linux, Docker Compose, DNS-запись, HTTPS-сертификат и reverse proxy с HTTP/2 и поддержкой gRPC. Оба внутренних порта Controller доступны только на loopback хоста (или в закрытой Docker-сети прокси).

Скопируйте [examples/compose.controller.yml](examples/compose.controller.yml) в `compose.yml`:

```yaml
services:
  shape-controller:
    image: ghcr.io/sansepro/shape-controller:latest
    container_name: shape-controller
    restart: unless-stopped
    ports:
      - "127.0.0.1:8080:8080"
      - "127.0.0.1:9443:9443"
    volumes:
      - controller-data:/data
    read_only: true
    tmpfs:
      - /tmp:mode=1777,size=32m
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    logging:
      driver: json-file
      options:
        max-size: "10m"
        max-file: "3"
volumes:
  controller-data:
```

```bash
docker compose up -d
docker logs shape-controller
```

### Caddy

Готовый [Caddyfile](examples/proxy/Caddyfile) для обычного Caddy, без дополнительных L4-модулей:

```caddyfile
shape.example.com {
    @agent path /shape.v1.Control/Connect
    handle @agent {
        reverse_proxy h2c://127.0.0.1:9443
    }
    handle {
        reverse_proxy 127.0.0.1:8080
    }
}
```

### Nginx

В существующем HTTPS `server {}` включите HTTP/2 (`http2 on;` для Nginx >= 1.25.1, либо `listen 443 ssl http2;` для старых версий). Добавьте содержимое [examples/proxy/nginx.conf](examples/proxy/nginx.conf). Основные маршруты:

```nginx
location = /shape.v1.Control/Connect {
    grpc_pass grpc://127.0.0.1:9443;
    grpc_connect_timeout 10s;
    grpc_read_timeout 240s;
    grpc_send_timeout 240s;
    client_body_timeout 240s;
    client_max_body_size 0;
}
location = /api/events {
    proxy_pass http://127.0.0.1:8080;
    proxy_http_version 1.1;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header Connection "";
    proxy_buffering off;
    proxy_cache off;
    proxy_read_timeout 60s;
}
location / {
    proxy_pass http://127.0.0.1:8080;
    proxy_http_version 1.1;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
}
```

Проверить `nginx -t` перед перезагрузкой. Если прокси работает в Docker, используйте общую **приватную** сеть и адреса `shape-controller:8080` / `shape-controller:9443` вместо `127.0.0.1`; не публикуйте порты Controller наружу. Не используйте этот h2c-участок через недоверенную сеть. CDN должен поддерживать длительный двунаправленный gRPC и SSE; иначе используйте DNS без проксирования.

Документация прокси: [Nginx gRPC](https://nginx.org/en/docs/http/ngx_http_grpc_module.html), [Caddy reverse_proxy](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy).

### Первичная настройка

1. Откройте HTTPS-домен панели. Создайте администратора: логин, пароль не короче 16 байт, подтверждение и код `First setup code` из логов.
2. В «Настройки» задайте общий канал, технические параметры и политику по умолчанию. Оставьте `dry_run: true` до проверки классификации.
3. Создайте агент, выберите набор настроек; в профилях агента укажите точный Inbound Tag и профиль Controller либо наследование.
4. При необходимости добавьте глобальные или групповые исключения email. Общий webhook token наследуется агентами, индивидуальный меняется внутри агента.

Код установки действует до завершения первичной регистрации или перезапуска Controller. Адрес gRPC отдельно вводить не нужно.

## Подключение Agent

В панели откройте «Агенты → Подключение». Скачайте сгенерированный Compose. Пример сервиса для действующего Compose Remnanode:

```yaml
services:
  shape-agent:
    image: ghcr.io/sansepro/shape-agent:latest
    container_name: shape-agent
    restart: unless-stopped
    network_mode: "service:remnanode"
    environment:
      SHAPE_CONTROLLER_URL: "https://shape.example.com"
      SHAPE_REGISTRATION_TOKEN: "REGISTRATION_TOKEN"
    cap_drop: [ALL]
    cap_add: [NET_ADMIN]
    security_opt: ["no-new-privileges:true"]
    read_only: true
    volumes:
      - ./shape-data:/data
    stop_grace_period: 60s
    logging:
      driver: json-file
      options:
        max-size: "10m"
        max-file: "3"
    healthcheck:
      test: ["CMD", "shape", "health"]
      interval: 30s
      timeout: 5s
      retries: 3
      start_period: 30s
```

```bash
docker compose up -d shape-agent
```

Agent и Xray должны быть в одном сетевом пространстве. Если Remnanode использует `network_mode: host`, можно использовать `network_mode: host` и для Agent. У Agent с `NET_ADMIN` при host networking есть доступ к интерфейсам хоста. Вариант `service:remnanode` требует тот же Compose-проект. Не запускайте два shape-агента в одном network namespace.

После успешной регистрации удалите `SHAPE_REGISTRATION_TOKEN` из Compose. Идентичность и приватный ключ остаются в индивидуальном каталоге `shape-data`. Не удаляйте его при обновлении. Для HTTPS на частном CA укажите `SHAPE_CONTROLLER_CA` и смонтируйте PEM-файл доверенного CA. Проверка TLS обязательна.

### Правило Xray

Скопируйте готовое правило из панели; для стандартного Unix Socket оно выглядит так:

```json
{
  "network": "tcp,udp",
  "webhook": {
    "url": "@shape:/api/connection",
    "headers": {"X-API-Key": "WEBHOOK_TOKEN"},
    "deduplication": 0
  },
  "outboundTag": "DIRECT"
}
```

Добавьте в конец `routing.rules`, если `DIRECT` — существующий нужный outbound по умолчанию. Xray использует первое совпавшее правило; для более ранних правил добавьте webhook, не меняя маршрутизацию. При `IPIfNonMatch` проверьте влияние завершающего правила. Нативный UDP не классифицируется, но события разных аккаунтов на общем сокете помогают сохранять fail-open.

Переподключите клиентов. Проверьте совпадение применённой и требуемой ревизий, появление аккаунтов, корректность сопоставления TCP. Только затем отключите `dry_run`.

## Производительность и диагностика

| Данные | Интервал / хранение |
|---|---|
| Сводка Agent | 2 с |
| Inbound | 6 с |
| Аккаунты | 2 с при подписке; сбор также по локальному CLI |
| Heartbeat | 10 с |
| SSE панели | Объединённые обновления каждые 2 с; polling при недоступности SSE |
| Графики | 24 ч минутных агрегатов, последние 15 мин исходных замеров |
| SQLite | Пакетная запись истории раз в минуту и при штатной остановке |

Подписка на аккаунты истекает через 12 с. Снимок ограничен 4096 аккаунтами, далее применяются дельты изменившихся полей. Поиск и страницы аккаунтов обрабатываются Controller. История не содержит email и IP. При аварийном выключении возможно потерять последние несохранённые замеры (обычно до минуты). Данные о скорости относятся к управляемому трафику, CPU хоста и процесса отображаются раздельно.

Agent дедуплицирует одинаковые события в пределах одного пакета, использует один SOCK_DIAG-сокет для точных запросов пакета, проверяет актуальный kernel cookie, переиспользует результаты внутри пакета и сохраняет периодические полные снимки. Небезопасного кэша TCP tuple между пакетами нет. Сверка классов и qdisc индексирована. Состояние адаптивного алгоритма и правила владения TC сохраняются; eBPF остаётся опциональным, изменения производительности требуют испытаний на реальном ядре.

```bash
docker exec shape-agent shape status
docker exec shape-agent shape users
docker exec shape-agent shape check
docker stats shape-agent remnanode
```

[Мониторинг, Prometheus и CLI](docs/monitoring.md) · [Проверка скорости и сетевые тесты](docs/diagnostics.md) · [Параметры алгоритмов](docs/configuration.md).

## Безопасность

- TLS на публичном HTTPS-прокси, одноразовые подписываемые запросы gRPC (ECDSA P-256 для штатного ключа Agent), проверка зарегистрированного сертификата и его срока действия, отзыв доступа на Controller.
- Одноразовый токен регистрации (24 ч), привязка к CSR, приватный ключ не покидает Agent. Перевыпуск сертификата отзывает старую регистрацию. Автопродление клиентского сертификата (365 дней) пока не реализовано.
- Администратор: scrypt, защищённая cookie, Origin/CSRF, ограничение попыток, 2FA TOTP. Страница `/user` позволяет изменить логин, пароль и фактор; при включении TOTP сохраняйте резервные коды. QR генерируется локально.
- Ограничивайте доступ к `/data`: там ключи, сертификаты, настройки, секрет TOTP и регистрационные данные. Резервируйте volume Controller целиком после остановки.
- При отзыве Agent продолжает автономное управление локальным трафиком; отзыв прекращает доступ к Controller, но не является удалённой командой остановки шейпинга.

## Обновление

> [!IMPORTANT]
> Протокол gRPC изменён. Обновляйте оба образа из одного архива. Старые агенты не подключатся к новому Controller, но продолжат локальную работу по кэшированной конфигурации. Существующие действующие ключи и сертификаты сохраняются; повторная регистрация не нужна при сохранении того же HTTPS-домена и обоих volume. Сохраните резервную копию до обновления.

1. Настройте gRPC-маршрут и SSE в HTTPS reverse proxy. Измените Controller Compose: публикация `9443` только на loopback или приватной сети.
2. Соберите оба образа. Для локальной сборки в Compose замените `image` и добавьте `pull_policy: never`.

```bash
docker build --no-cache --pull -f Dockerfile.controller -t shape-controller:local .
docker build --no-cache --pull -f Dockerfile.agent -t shape-agent:local .
```

3. Обновите Controller, затем каждый Agent. Оставьте `SHAPE_CONTROLLER_URL` равным существующему HTTPS-домену панели. Старое поле `grpc_url` в идентичности больше не используется для подключения.

```bash
# На сервере Controller
docker compose up -d --force-recreate --no-deps shape-controller
# На каждом узле Agent
docker compose up -d --force-recreate --no-deps shape-agent
```

4. Убедитесь, что все агенты в сети, ревизии совпадают, графики заполняются и новые лимиты реально применяются. Закройте публичный 9443 в firewall, если он был открыт.

Не удаляйте `shape-data`, `controller-data` и журнал владения TC. Для миграции с ранней PostgreSQL-версии автоматического импорта нет; сохраните её отдельно и следуйте [диагностике](docs/diagnostics.md).

## Ограничения

TCP с однозначным соответствием аккаунту и физическому сокету. Нативный UDP/QUIC, loopback и общий сокет нескольких аккаунтов не шейпируются. Лимиты независимы между агентами и Inbound Tag. При отказе Controller действует последняя конфигурация; при невозможности восстановить собственные TC-правила Agent выполняет fail-open очистку и завершается. Исключение shape не отменяет ограничения Xray, сети и других приложений.

## Разработка и релизы

```bash
node --test controller/*.test.js web/tests/*.test.js
# Rust-тесты, Svelte build и сборка BPF выполняются в Dockerfile
```

Сетевые тесты в `tests/` требуют Docker и поддержки IFB/HTB. Образы `ghcr.io/sansepro/shape-controller` и `ghcr.io/sansepro/shape-agent` публикуются через GitHub Release; `latest` — актуальный стабильный релиз. Не считайте изменения подтверждённым приростом производительности до нагрузочных испытаний.
