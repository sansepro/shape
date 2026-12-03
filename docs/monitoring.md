# Мониторинг

[shape](../README.md)

## TUI

```bash
docker exec -it shape shape top
```

Интерфейс Ratatui: обзор, Inbounds, Accounts, Diagnostics, Profiles. Клавиши `1–5` и Tab переключают вкладки, стрелки и PgUp/PgDn прокручивают, `/` включает поиск, `S` сортирует, `D` меняет направление сортировки, `M` фильтрует состояния, Space приостанавливает обновления, `R` и `Y` запрашивают перечитывание профилей, `?` открывает помощь, `Q` завершает просмотр. Минимальный размер 80 × 24. CPU/RSS относятся к процессу контроллера, а не всей сетевой обработке ядра.

## CLI

```bash
docker exec shape shape status
docker exec shape shape users
docker exec shape shape flows
docker exec shape shape history
docker exec shape shape profiles
docker exec shape shape metrics
docker exec shape shape reload
docker exec shape shape health
docker exec shape shape check
docker exec shape shape help
```

`shape check` проверяет `config.json` и `profiles.json` без запуска сетевого контроллера. Без аргументов `shape` запускает контроллер. Healthcheck проверяет актуальность и статус отчёта, а не классификацию каждого пакета.

`event_backend` и `unix_socket` в `shape status` показывают режим приёма и имя сокета. `mapped` — накопленный счётчик зарегистрированных соединений; `flows` — текущие соединения; `users` — классы по парам Inbound/аккаунт. Следите за `skipped`, `queue_dropped`, `tc_errors`, `stats_errors` и `repair_errors`.

`unique_accounts` — число уникальных аккаунтов. API ограничивает выдачу классов 4096 записями, TUI отмечает усечение. Рекомендуемый размер терминала 100 × 30. Запросы к API выполняются в фоновом потоке. Дополнительные клавиши: Shift+Tab — предыдущая вкладка, Home/End — начало/конец списка, Enter — сохранить поисковый фильтр, Esc — очистить, Ctrl+C — выход.

## Dashboard

Для Web Dashboard на компьютере администратора с SSH-доступом:

```bash
python3 tools/dashboard_tunnel.py root@YOUR_NODE
```

Откройте `http://127.0.0.1:9876/`, введите токен. Не публикуйте API наружу. При необходимости импортируйте `monitoring/grafana-shape.json` и настройте Prometheus по `monitoring/prometheus.yml`. Метрики имеют префикс `shape_`. Запись профилей через API по умолчанию выключена.

Для SSH-помощника необходим доступ к `docker exec shape`; предпочтительна аутентификация SSH-ключом. `--port` меняет только локальный порт браузера. Токен хранится в памяти вкладки. Для записи профилей установите `"profile_write": true` в `config.json`, перезапустите контейнер. Каталог `/config` уже монтируется с правом записи для инициализации. Запись `config.json` через API не поддерживается. Все владельцы токена имеют административные полномочия; JSON валидируется до замены. TUI запрашивает перечитывание, но не редактирует файлы.

## HTTP API

В режиме `unix` запросы к `/api/connection` принимаются только через abstract Unix Socket; TCP API управления остаётся на loopback. Unix endpoint не предоставляет Dashboard, метрики или команды изменения профилей. В режиме `http` события и управление используют один локальный TCP-порт.

`GET /health` и `GET /` доступны без токена только внутри локального namespace. Остальные запросы требуют `X-API-Key: <token>` или `Authorization: Bearer <token>`.

| Метод | Путь | Назначение |
| --- | --- | --- |
| GET | `/health` | Состояние, 200 или 503. |
| GET | `/` | Dashboard. |
| POST | `/api/connection` | Webhook через выбранный транспорт, 202 при приёме. |
| GET | `/api/status` | Отчёт контроллера. |
| GET | `/api/users` | Классы аккаунтов и замеры направлений. |
| GET | `/api/flows` | Счётчики Inbound. |
| GET | `/api/history` | История замеров. |
| GET | `/api/profiles` | JSON профилей на диске. |
| POST | `/api/reload` | Запрос перечитывания. |
| POST | `/api/profiles/validate` | Проверка JSON без записи. |
| POST | `/api/profiles` | Проверка и замена JSON, если разрешено. |
| GET | `/metrics` | Метрики Prometheus, если включены. |

Неверная авторизация возвращает 403; переполнение очереди или лимита HTTP может вернуть 503. Доставка и повторная отправка событий не гарантируются.

## Prometheus и Grafana

Используйте [prometheus.yml](../monitoring/prometheus.yml) и [grafana-shape.json](../monitoring/grafana-shape.json). Prometheus должен находиться в том же сетевом пространстве либо использовать отдельно защищённый ретранслятор. Передайте значение `webhook_token` через файл `/etc/prometheus/shape-token`, доступный процессу Prometheus. Если изменили `webhook_port`, обновите порт в конфигурации Prometheus. При импорте Dashboard выберите источник данных Prometheus. Дополнительные сервисы автоматически не устанавливаются.

| Метрики | Назначение |
| --- | --- |
| `shape_users`, `shape_flows`, `shape_healthy` | Классы, потоки и работоспособность. |
| `shape_channel_load_ratio` | Загрузка классифицированного канала по направлениям. |
| `shape_shaping_users` | Классы по состояниям и направлениям. |
| `shape_inbound_users`, `shape_inbound_flows` | Счётчики по Inbound. |
| `shape_mapped_total`, `shape_skipped_total` | Накопленные регистрации и пропуски. |
| `shape_queue_depth`, `shape_queue_dropped_total` | Очередь и потерянные события. |
| `shape_http_busy_total`, `shape_tc_errors_total` | Перегрузка HTTP и сетевые ошибки. |
| `shape_reconciles_total`, `shape_repair_errors_total` | Восстановление правил. |
| `shape_classification_seconds` | Гистограмма задержки классификации. |
| `shape_process_cpu_percent`, `shape_process_rss_bytes` | Ресурсы контроллера. |

Идентификаторы аккаунтов и IP не используются как метки Prometheus. Локальная история хранит до 360 замеров примерно каждые 10 секунд в памяти. Для длительного хранения используйте Prometheus. Файлы состояния содержат идентификаторы аккаунтов; ограничьте доступ к `/data`.

