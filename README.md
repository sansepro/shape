<div align="center">

<img src="docs/images/logo.png" alt="shape" width="128" height="128">

# shape

**Централизованный шейпинг TCP-трафика Xray / Remnanode**

[![Release](https://img.shields.io/github/v/release/sansepro/shape?style=flat-square)](https://github.com/sansepro/shape/releases)
[![Build](https://img.shields.io/github/actions/workflow/status/sansepro/shape/release.yml?style=flat-square)](https://github.com/sansepro/shape/actions)
[![Stars](https://img.shields.io/github/stars/sansepro/shape?style=flat-square&logo=github)](https://github.com/sansepro/shape/stargazers)
[![Docker](https://img.shields.io/badge/Docker-GHCR-2496ED?style=flat-square&logo=docker&logoColor=white)](https://github.com/sansepro?tab=packages)
[![Svelte](https://img.shields.io/badge/UI-Svelte-FF3E00?style=flat-square&logo=svelte&logoColor=white)](web/)

[Controller](#controller) · [Agent](#agent) · [Правило Xray](#правило-xray)

[Конфигурация](docs/configuration.md) · [Мониторинг](docs/monitoring.md) · [Режимы](docs/modes.md) · [Диагностика](docs/diagnostics.md)

</div>

## Описание

**shape** — Controller + Agent для управления скоростью TCP-трафика Xray.

- управление лимитами по `email` внутри конкретного Inbound
- централизованные настройки и профили
- локальный шейпинг на узле
- работа через один HTTPS-домен
- сохранение ограничений при потере связи с Controller

## Controller

### Docker Compose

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

### Обновление Controller

```bash
docker compose pull shape-controller && docker compose up -d shape-controller
```

### Обновление Agent

```bash
docker compose pull shape-agent && docker compose up -d shape-agent
```

### Домен

Направьте DNS-запись `shape.example.com` на Controller. Используйте HTTPS с HTTP/2; порты `8080` и `9443` оставьте приватными.

#### Caddy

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

#### Nginx

Добавьте в HTTPS-блок `server` с включённым HTTP/2:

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

Если прокси работает в Docker, подключите его к общей приватной сети и используйте адреса `shape-controller:8080` и `shape-controller:9443`.

### Первичная настройка

1. Откройте `https://shape.example.com`.
2. Зарегистрируйте администратора по `First setup code` из логов Controller (пароль — минимум 16 байт).
3. Настройте лимиты, оставив `dry_run` включённым.
4. Создайте Agent и профили с точными Inbound Tag.

## Agent

В панели откройте **Агенты → Подключение** и скопируйте готовый Docker Compose.

```bash
docker compose up -d shape-agent
```

Требования:

- Agent и Xray должны работать в одном сетевом пространстве: `network_mode: "service:remnanode"` в одном Compose-проекте или `network_mode: host`, если Remnanode использует host-режим
- сохраняйте каталог `shape-data`
- после регистрации `SHAPE_REGISTRATION_TOKEN` можно удалить из Compose

## Правило Xray

В панели откройте **Агенты → Подключение** и скопируйте правило для Xray.

Пример для Unix Socket:

```json
{
  "network": "tcp,udp",
  "webhook": {
    "url": "@shape:/api/connection",
    "headers": {
      "X-API-Key": "WEBHOOK_TOKEN"
    },
    "deduplication": 0
  },
  "outboundTag": "DIRECT"
}
```

Добавьте правило в конец `routing.rules`, если `DIRECT` — существующий нужный outbound по умолчанию. В более ранних совпадающих правилах добавьте `webhook`, сохранив маршрутизацию. Нативный UDP не шейпится.

После подключения:

1. переподключите клиентов
2. проверьте аккаунты и соединения в панели
3. отключите `dry_run` после проверки классификации
