# Мониторинг

[Главная](../README.md) · [Конфигурация](configuration.md) · [Режимы](modes.md) · [Диагностика](diagnostics.md)

## Controller

| Раздел | Данные |
|---|---|
| Обзор | Состояние агентов, суммарная нагрузка, аккаунты |
| Агенты | Статус, ревизии, профили, графики, диагностика |
| Аккаунты | Email, Inbound Tag, скорость, потолок, состояние |
| Журнал | Последние 200 административных операций |

| Телеметрия | Интервал |
|---|---:|
| Сводка | 2 с |
| Inbound | 6 с |
| Аккаунты | 2 с при активной подписке |
| Heartbeat Controller | 10 с |

### Аккаунты

- До 4096 записей на Agent; идентификатор — `Inbound Tag` + `email`.
- Серверный поиск, фильтр состояния, страницы по 25, 50 или 100 записей.
- Подписка продлевается каждые 15 с при видимой странице, истекает через 120 с.
- При отсутствии SSE — резервный опрос каждые 3 с.
- При потере связи отображается последний корректный снимок с отметкой устаревания.
- Неактивный кэш в RAM: до 15 минут, 32 снимков и 65 536 записей.

## Графики

| Период | Шаг | Обновление |
|---|---:|---:|
| 5 минут | 2 с | 2 с |
| 15 минут | 2 с | 2 с |
| 1 час | 1 мин | 15 с |
| 6 часов | 1 мин | 30 с |
| 24 часа | 5 мин | 1 мин |
| 3 дня | 15 мин | 1 мин |
| 7 дней | 30 мин | 2 мин |
| 14 дней | 1 ч | 5 мин |
| 30 дней | 1 ч | 5 мин |

- Скорость и загрузка относятся к управляемому трафику.
- CPU и RAM хоста; CPU и RSS процесса Agent доступны отдельно. 100% CPU процесса соответствует одному полностью занятому ядру.
- Линия — среднее значение; на периодах больше суток — измеренные минимумы и максимумы.
- Пропуски телеметрии не заменяются нулями. При скрытой вкладке обновление приостанавливается.

### Хранение

SQLite: `/data/controller.sqlite3`.

| Таблица | Детализация | Срок хранения |
|---|---:|---:|
| `shape_history_raw` | Исходные замеры (~2 с) | 15–16 мин |
| `shape_history` | 1 мин | 1 день |
| `shape_history_5m` | 5 мин | 1–7 дней |
| `shape_history_15m` | 15 мин | 7–30 дней |

- Границы хранения выровнены по интервалам UTC; возможен запас до одного интервала.
- Запись раз в минуту и при штатном завершении Controller. Агрегация и удаление исходных строк — в одной транзакции.
- Средние взвешены по количеству замеров; минимумы и максимумы сохраняются для новых данных.
- В RAM на Agent: до 450 исходных замеров и 1440 минутных агрегатов. Длительная история читается из SQLite по запросу.
- При удалении Agent удаляются все уровни его истории. Освобождённые страницы SQLite используются повторно; размер файла не обязан уменьшаться сразу.
- При обновлении существующая история сохраняется. Ранее удалённые данные не восстанавливаются; у старых агрегатов min/max отсутствуют.
- При аварийной остановке возможна потеря несохранённых замеров.

## CLI Agent

```bash
docker exec shape-agent shape status
docker exec shape-agent shape users
docker exec shape-agent shape flows
docker exec shape-agent shape history
docker exec shape-agent shape profiles
docker exec shape-agent shape metrics
docker exec shape-agent shape check
docker exec shape-agent shape health
```

## Локальный API Agent

TCP: `127.0.0.1:9876` по умолчанию (`webhook_port`). Авторизация: `X-API-Key` или `Authorization: Bearer <token>` с действующим webhook token; `/health` без токена.

| Метод | Путь | Назначение |
|---|---|---|
| GET | `/health` | Состояние (200/503) |
| GET | `/api/status` | Статус и ревизия |
| GET | `/api/users` | Аккаунты |
| GET | `/api/flows` | Статистика входов |
| GET | `/api/history` | Локальная история |
| GET | `/api/profiles` | Полученные профили |
| GET | `/metrics` | Prometheus (`metrics=true`) |
| POST | `/api/connection` | События Xray (`http` или Unix-сокет в режиме `unix`) |

Локальное изменение конфигурации и профилей запрещено.

## Prometheus и Grafana

[Prometheus](../monitoring/prometheus.yml) · [Grafana](../monitoring/grafana-shape.json)

Метрики доступны в том же network namespace или через защищённый локальный relay. TCP API Agent не публикуется. Email не входят в метрики Prometheus.

| Метрика Prometheus | Назначение |
|---|---|
| `shape_users`, `shape_flows` | Аккаунты и соединения |
| `shape_channel_load_ratio` | Загрузка управляемого канала по направлениям |
| `shape_shaping_users` | Аккаунты по состояниям и направлениям |
| `shape_process_cpu_percent`, `shape_process_rss_bytes` | CPU и RSS Agent |
| `shape_queue_depth`, `shape_queue_high_water` | Занятость и максимум очереди |
| `shape_queue_dropped_total` | Потерянные события |
| `shape_tc_errors_total`, `shape_stats_errors_total` | Ошибки сети и счётчиков |
| `shape_destroy_overruns_total` | Сигналы переполнения SOCK_DIAG |
| `shape_destroy_recovery_scans_total` | Дополнительные сверки сокетов |
| `shape_network_audit_last_ms`, `shape_network_audit_runs_total` | Длительность и количество попыток аудита |
| `shape_netlink_batches_total`, `shape_bpf_batches_total` | Пакетные сетевые операции |
| `shape_bpf_audit_batches_total`, `shape_bpf_audit_fallbacks_total` | Пакетный аудит BPF и резервный режим |
