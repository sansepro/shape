# shape

Управление скоростью аккаунтов Xray и Remnanode на Linux. Контроллер на Rust управляет сетевыми классами ядра Linux, не пропуская пользовательский трафик через себя.

[GitHub](https://github.com/sansepro/shape) · [Образы](https://github.com/sansepro/shape/pkgs/container/shape) · [Релизы](https://github.com/sansepro/shape/releases)

[Установка](#установка) · [Настройки](#настройки) · [Профили](#профили-inbound) · [Мониторинг](#мониторинг) · [Сборка](#сборка-и-релизы) · [Диагностика](#диагностика)

## Архитектура

```mermaid
flowchart TD
    C[Клиент] --> X[Xray / Remnanode]
    X --> I[Интернет]
    X -->|Routing webhook| S[shape]
    S --> D[SOCK_DIAG]
    S --> R[RTNETLINK]
    R --> F[Flower / eBPF]
    F --> H[HTB / IFB]
    S --> M[TUI / Dashboard / Prometheus]
```

- Лимиты по паре `inboundTag + email`, общие для всех устройств аккаунта в одном Inbound.
- Общий канал, независимый учёт Upload и Download, пять режимов шейпинга.
- Профили Inbound с горячей загрузкой и сохранением адаптивного состояния.
- Нативные RTNETLINK и SOCK_DIAG, опциональный eBPF, резервные сетевые инструменты.
- Асинхронный webhook, ограниченная очередь, сверка и восстановление правил ядра.
- TUI, локальный Dashboard, HTTP API, Prometheus и Grafana.
- Образы Linux AMD64 и ARM64 в GitHub Container Registry.

## Требования

Linux, Docker Engine и Docker Compose с поддержкой `network_mode: service:...`; Xray с routing webhook и полями `email`, `source`, `inboundLocal`, `inboundTag`. Необходимы однозначно сопоставимые TCP-сокеты (IPv4 или IPv6), поддержка сетевых дисциплин ядром и `NET_ADMIN` в namespace ноды. Для eBPF нужны дополнительные разрешения. Рекомендуется изолированная Docker bridge-сеть. Webhook и API слушают `127.0.0.1` внутри общего namespace, публикация порта не требуется. Нативный backend и eBPF необходимо проверить на целевом ядре перед эксплуатацией.

## Установка

Контроллер работает рядом с Remnanode в общем сетевом пространстве Docker. Оригинальный образ ноды не меняется. Неопознанный трафик проходит без ограничений; отдельные входящие соединения могут кратковременно превышать лимит до классификации.

На хосте проверьте поддержку IFB, HTB, Flower, `fq_codel`, `clsact` и `mirred`. При необходимости загрузите модули:

```bash
sudo modprobe ifb
sudo modprobe sch_htb
sudo modprobe sch_fq_codel
sudo modprobe sch_ingress
sudo modprobe cls_flower
sudo modprobe act_mirred
```

Скопируйте [`examples/compose.yml`](examples/compose.yml) в каталог действующего Compose как `compose.shape.yml`. Сервис `remnanode` должен находиться в том же Compose-проекте. Не заменяйте существующие настройки транспортов, прокси, сертификаты и ключи. Для нового проекта имеется минимальный пример [`compose.remnanode.yml`](examples/compose.remnanode.yml).

В существующий `.env` добавьте значения из [`examples/.env.example`](examples/.env.example). Минимальная конфигурация:

```dotenv
SHAPE_TOKEN=REPLACE_WITH_RANDOM_TOKEN
SHAPE_MAX_LIMIT=100
SHAPE_SPEED_CLIENT=10
SHAPE_SPEED_CLIENT_MIN=2
SHAPE_INBOUND_TAGS=DEFAULT
SHAPE_DRY_RUN=true
```

`DEFAULT` — пример тега. Укажите точные теги Inbound из профиля Xray. Название тега не определяет транспорт. Образ `ghcr.io/sansepro/shape:latest` задан непосредственно в Compose, а не в `.env`. Он станет доступен после успешной публикации стабильного релиза. Секрет сгенерируйте командой `openssl rand -hex 32`, не публикуйте его.

```bash
mkdir -p shape-data shape-config
test -f shape-config/profiles.json || printf '{}\n' > shape-config/profiles.json
chmod 700 shape-data
docker compose -f docker-compose.yml -f compose.shape.yml config -q
docker compose -f docker-compose.yml -f compose.shape.yml pull shape
docker compose -f docker-compose.yml -f compose.shape.yml up -d --no-deps shape
```

Если имя сервиса ноды отличается от `remnanode`, измените `network_mode` и `depends_on`. Пример нового проекта публикует только порт управления нодой: настройте публичные порты Inbound отдельно и ограничьте доступ к порту управления со стороны панели. shape не публикует порты Inbound.

## Xray

В Config Profile Remnawave добавьте блок webhook внутрь существующих разрешающих `routing.rules`, сохраняя решения маршрутизации и действующие Outbound:

```json
"webhook": {
  "url": "http://127.0.0.1:9876/api/connection",
  "deduplication": 0,
  "headers": {
    "X-API-Key": "REPLACE_WITH_RANDOM_TOKEN"
  }
}
```

Токен должен совпадать с `SHAPE_TOKEN`. Xray должен поддерживать routing webhook и передавать ID аккаунта (`email`), `inboundTag`, `source`, `inboundLocal`.

Xray выбирает первое подходящее правило маршрутизации. Добавьте webhook во все соответствующие разрешающие правила; трафик без события может обойти ограничение. Не заменяйте существующий webhook другого плагина. При смене `SHAPE_PORT` обновите URL webhook.

Вспомогательный скрипт `patch_profile.py` позволяет добавить webhook в экспортированный JSON. Он отказывается заменять другой webhook и блокирует потенциально небезопасное изменение fallback при `IPIfNonMatch`. Проверьте результат перед импортом; выходной файл содержит секрет.

```bash
export SHAPE_TOKEN
python3 patch_profile.py input.json output.json --port 9876
```

### Совместимость транспортов

shape не привязан к конкретному транспорту Xray. Контроллер сопоставляет аккаунт и Inbound с установленным TCP-сокетом в общем сетевом пространстве. Адреса и ненулевые порты из `source` и `inboundLocal` должны совпадать с реальными параметрами сокета. Переписанный IP, Unix Socket, неопределённый адрес или маршрут через loopback не подходят для текущего классификатора.

| Транспорт | Совместимость |
| --- | --- |
| Прямой RAW/TCP, в том числе VLESS + REALITY / Vision или TLS | Ожидается при корректных данных webhook. |
| TCP через обратный прокси | При однозначном сопоставлении сокета с аккаунтом и Inbound. |
| HTTP/2, gRPC, XHTTP поверх TCP | Условная, зависит от сопоставления и мультиплексирования. |
| Нативный UDP / QUIC (HTTP/3), mKCP, WireGuard | Не поддерживаются TCP-классификатором. |

Если один физический сокет обнаружен у разных пар аккаунт/Inbound, shape снимает индивидуальную классификацию (fail-open). Несколько потоков одного аккаунта в одном сокете допустимы при корректном сопоставлении. UDP внутри TCP-туннеля ограничивается как часть этого туннеля. eBPF не устраняет эти ограничения идентификации.

Для прямых TCP/REALITY-подключений обратный прокси не требуется. Совместимость оценена по исходному коду, а не по полной матрице испытаний. Каждый используемый транспорт проверьте на ноде. Отдельная конфигурация WebSocket через обратный прокси: [пример Nginx](examples/nginx/README.md).

Переподключите тестовый клиент, проверьте `docker exec shape shape status` и `docker exec shape shape users`. В тестовом режиме скорость не ограничивается. Если классификация корректна, установите `SHAPE_DRY_RUN=false` и пересоздайте контейнер:

```bash
docker compose -f docker-compose.yml -f compose.shape.yml up -d --no-deps --force-recreate shape
```

После включения ограничения переподключите тестовый клиент и запустите длительную передачу данных. Проверьте оба направления и несколько аккаунтов:

```bash
docker exec shape tc -s class show dev shape-down
docker exec shape tc -s class show dev shape-up
```

## Настройки

Скорости в Мбит/с. Общий лимит применяется к классифицированному трафику отдельно для Upload и Download. Один аккаунт в одном Inbound делит лимит между всеми устройствами; разные Inbound имеют самостоятельные классы. Гарантированный минимум уменьшается при нехватке общей пропускной способности.

```dotenv
SHAPE_MAX_LIMIT=100
SHAPE_SPEED_CLIENT=10
SHAPE_SPEED_CLIENT_MIN=2
SHAPE_MODE=adaptive
SHAPE_TRIGGER=60
SHAPE_RAMP=60
SHAPE_RECOVERY=30
SHAPE_THRESHOLD=70
SHAPE_IDLE_PCT=20
SHAPE_AVERAGE_WINDOW=10
SHAPE_DECAY=0.5
SHAPE_RECOVERY_RAMP=15
SHAPE_CONGESTION_THRESHOLD=80
SHAPE_QUOTA_MB=1000
```

При `adaptive` достаточная средняя нагрузка накапливает время до `SHAPE_TRIGGER`, краткие провалы уменьшают накопление с коэффициентом `SHAPE_DECAY`. Затем потолок плавно снижается за `SHAPE_RAMP` секунд до `SHAPE_SPEED_CLIENT_MIN`. После низкой нагрузки в течение `SHAPE_RECOVERY` потолок восстанавливается за `SHAPE_RECOVERY_RAMP`. Значения зависят от фактической нагрузки и частоты измерений. `fixed` отключает адаптацию, `congestion` учитывает перегрузку канала, `hybrid` — перегрузку и интенсивность аккаунта, `quota` — объём переданных МБ за период активности, а не месячную квоту.

### Переменные окружения

Compose преобразует переменные `SHAPE_*` из `.env` в параметры демона с именами в нижнем регистре. При запуске через `docker run` используйте имена из блока `environment` в Compose: `--env-file` не выполняет такое преобразование. Скорости в десятичных Мбит/с.

| Переменная | По умолчанию | Назначение |
| --- | --- | --- |
| `SHAPE_MAX_LIMIT` | `100` | Общий предел классифицированного канала на направление, до 100000 Мбит/с. |
| `SHAPE_SPEED_CLIENT` | `10` | Максимум аккаунта. |
| `SHAPE_SPEED_CLIENT_MIN` | `2` | Потолок после шейпинга и запрашиваемая гарантия HTB. |
| `SHAPE_MODE` | `adaptive` | `fixed`, `adaptive`, `congestion`, `hybrid`, `quota`. |
| `SHAPE_TRIGGER` | `60` | Накопленное время высокой нагрузки, сек.; `0` отключает срабатывание по времени. |
| `SHAPE_RAMP` | `60` | Время снижения, сек., минимум 2. |
| `SHAPE_RECOVERY` | `30` | Время низкой нагрузки до восстановления, сек., минимум 2. |
| `SHAPE_THRESHOLD` | `70` | Порог высокой нагрузки, 1–100%. |
| `SHAPE_IDLE_PCT` | `20` | Порог простоя в процентах от минимальной скорости, ниже `SHAPE_THRESHOLD`. |
| `SHAPE_AVERAGE_WINDOW` | `10` | Окно взвешенного среднего, 0–120 сек. |
| `SHAPE_DECAY` | `0.5` | Уменьшение накопленного времени за секунду низкой нагрузки, 0–10. |
| `SHAPE_RECOVERY_RAMP` | `15` | Время плавного восстановления, сек.; 0 — сразу. |
| `SHAPE_CONGESTION_THRESHOLD` | `80` | Порог загрузки канала, %. |
| `SHAPE_QUOTA_MB` | `1000` | Объём трафика за период активности на направление, положительное целое число МБ. |
| `SHAPE_INBOUND_TAGS` | `WEBSOCKET` (резервный тег) | До 256 точных тегов через запятую, с учётом регистра; название не определяет транспорт. |
| `SHAPE_INTERFACE` | `auto` | Определение интерфейса по маршруту либо заданное имя. |
| `SHAPE_TOKEN` | Обязательно | Общий секрет API и webhook, не менее 24 символов. |
| `SHAPE_PORT` | `9876` | Локальный HTTP-порт, 1–65535. |
| `SHAPE_DRY_RUN` | `true` | Классификация без установки активных ограничений. |
| `SHAPE_SOCKET_BACKEND` | `auto` | `auto`, `netlink`, `ss`. |
| `SHAPE_STATS_BACKEND` | `auto` | `auto`, `netlink`, `tc`. |
| `SHAPE_NETWORK_BACKEND` | `auto` | `auto`, `netlink`, `tc`. |
| `SHAPE_CLASSIFIER_BACKEND` | `flower` | `flower`, `ebpf`, `auto`. |
| `SHAPE_MAX_FLOWS` | `65536` | Максимум потоков, 1–262144; действуют также ограничения памяти и идентификаторов классов. |
| `SHAPE_SAMPLE_INTERVAL` | `2000` | Интервал статистики, 500–5000 мс. |
| `SHAPE_BATCH_MS` | `100` | Интервал накопления событий, 10–500 мс. |
| `SHAPE_SOCKET_LOOKUP_THRESHOLD` | `16` | Максимум уникальных ключей для точечных запросов сокетов, 0–256. |
| `SHAPE_WORKERS` | `2` | Потоки Tokio, 1–16. |
| `SHAPE_QUEUE_SIZE` | `8192` | Очередь webhook, 128–262144 событий. |
| `SHAPE_MAX_HTTP` | `256` | Параллельные HTTP-обработчики, 16–4096. |
| `SHAPE_RECONCILE_INTERVAL` | `30` | Интервал сверки правил, сек.; 0 отключает периодическую сверку. |
| `SHAPE_PERSIST_STATE` | `true` | Сохранение активного состояния шейпинга. |
| `SHAPE_STATE_TTL` | `86400` | Срок хранения состояния, 60–604800 сек. |
| `SHAPE_PROFILE_WRITE` | `false` | Разрешение записи профилей через API; требуется доступ на запись в `/config`. |
| `SHAPE_METRICS` | `true` | Включение метрик Prometheus. |

Условие валидации: `1 ≤ speed_client_min ≤ speed_client ≤ max_limit`. При нехватке общей полосы запрошенные гарантии HTB пропорционально уменьшаются. Некорректный профиль при запуске препятствует запуску, при горячей загрузке сохраняется последний корректный профиль.

### Профили Inbound

```dotenv
SHAPE_INBOUND_TAGS=DEFAULT,FAST
```

`shape-config/profiles.json`:

```json
{
  "inbounds": {
    "DEFAULT": {
      "mode": "adaptive",
      "speed_client": 10,
      "speed_client_min": 2,
      "shape": 60,
      "ramp": 60,
      "recovery": 30,
      "threshold": 70
    },
    "FAST": {
      "mode": "fixed",
      "speed_client": 30,
      "speed_client_min": 5
    }
  }
}
```

Отсутствующие поля наследуются из `.env`. Теги должны существовать в Xray и входить в allowlist. Профили автоматически перечитываются, а изменения `.env` требуют пересоздания контейнера. При применении изменённого профиля его адаптивное состояние сбрасывается.

| Поле JSON | Глобальное значение |
| --- | --- |
| `mode` | `SHAPE_MODE` |
| `speed_client`, `speed_client_min` | `SHAPE_SPEED_CLIENT`, `SHAPE_SPEED_CLIENT_MIN` |
| `shape`, `ramp`, `recovery` | `SHAPE_TRIGGER`, `SHAPE_RAMP`, `SHAPE_RECOVERY` |
| `threshold`, `idle_pct` | `SHAPE_THRESHOLD`, `SHAPE_IDLE_PCT` |
| `average_window`, `decay`, `recovery_ramp` | `SHAPE_AVERAGE_WINDOW`, `SHAPE_DECAY`, `SHAPE_RECOVERY_RAMP` |
| `congestion_threshold`, `quota_mb` | `SHAPE_CONGESTION_THRESHOLD`, `SHAPE_QUOTA_MB` |

Профили для тегов вне списка отклоняются. Проверка выполняется примерно каждые 5 секунд и по команде `shape reload`. При ручном изменении используйте атомарную замену файла внутри смонтированного каталога. Ответ на reload подтверждает приём запроса, результат проверяйте по `profiles_valid` и логам.

### Режимы

| Режим | Условие |
| --- | --- |
| `fixed` | Постоянный потолок, адаптация отключена. |
| `adaptive` | Средняя скорость ≥ максимум × порог. |
| `congestion` | Загрузка канала ≥ порог перегрузки и средняя скорость ≥ минимум × порог нагрузки. |
| `hybrid` | Одновременно высокая нагрузка аккаунта относительно максимума и перегрузка канала. |
| `quota` | Превышение объёма трафика за период активности. |

В режиме `quota` простой сбрасывает накопленный объём; это не месячная квота и не биллинг.

```mermaid
stateDiagram-v2
    [*] --> Normal
    Normal --> Ramp: Достигнут порог
    Ramp --> Limited: Снижение завершено
    Ramp --> Recovery: Длительный простой
    Limited --> Recovery: Длительный простой
    Recovery --> Normal: Восстановление завершено
```

В `adaptive` при недостаточной нагрузке накопленное время уменьшается на `decay × интервал`. При длительном простое (скорость ≤ минимум × доля простоя) начинается восстановление. В режимах `congestion` и `hybrid` восстановление возможно также после снижения загрузки канала ниже 90% порога перегрузки на время `recovery`. Фактическое время зависит от замеров и нагрузки.

## Мониторинг

### TUI

```bash
docker exec -it shape shape top
```

Интерфейс Ratatui: обзор, Inbounds, Accounts, Diagnostics, Profiles. Клавиши `1–5` и Tab переключают вкладки, стрелки и PgUp/PgDn прокручивают, `/` включает поиск, `S` сортирует, `D` меняет направление сортировки, `M` фильтрует состояния, Space приостанавливает обновления, `R` и `Y` запрашивают перечитывание профилей, `?` открывает помощь, `Q` завершает просмотр. Минимальный размер 80 × 24. CPU/RSS относятся к процессу контроллера, а не всей сетевой обработке ядра.

### CLI

```bash
docker exec shape shape status
docker exec shape shape users
docker exec shape shape flows
docker exec shape shape history
docker exec shape shape profiles
docker exec shape shape metrics
docker exec shape shape reload
docker exec shape shape health
docker exec shape shape help
```

Без аргументов `shape` запускает контроллер. Healthcheck проверяет актуальность и статус отчёта, а не классификацию каждого пакета.

`mapped` — накопленный счётчик зарегистрированных соединений; `flows` — текущие соединения; `users` — классы по парам Inbound/аккаунт. Следите за `skipped`, `queue_dropped`, `tc_errors`, `stats_errors` и `repair_errors`.

`unique_accounts` — число уникальных аккаунтов. API ограничивает выдачу классов 4096 записями, TUI отмечает усечение. Рекомендуемый размер терминала 100 × 30. Запросы к API выполняются в фоновом потоке. Дополнительные клавиши: Shift+Tab — предыдущая вкладка, Home/End — начало/конец списка, Enter — сохранить поисковый фильтр, Esc — очистить, Ctrl+C — выход.

### Dashboard

Для Web Dashboard на компьютере администратора с SSH-доступом:

```bash
python3 tools/dashboard_tunnel.py root@YOUR_NODE
```

Откройте `http://127.0.0.1:9876/`, введите токен. Не публикуйте API наружу. При необходимости импортируйте `monitoring/grafana-shape.json` и настройте Prometheus по `monitoring/prometheus.yml`. Метрики имеют префикс `shape_`. Запись профилей через API по умолчанию выключена.

Для SSH-помощника необходим доступ к `docker exec shape`; предпочтительна аутентификация SSH-ключом. `--port` меняет только локальный порт браузера. Токен хранится в памяти вкладки. Для записи профилей подключите [compose.profile-write.yml](examples/compose.profile-write.yml) и пересоздайте контейнер: параметр включает запись и меняет режим монтирования `/config`. Все владельцы токена имеют административные полномочия; JSON валидируется до замены. TUI запрашивает перечитывание, но не редактирует файлы.

### HTTP API

`GET /health` и `GET /` доступны без токена только внутри локального namespace. Остальные запросы требуют `X-API-Key: <token>` или `Authorization: Bearer <token>`.

| Метод | Путь | Назначение |
| --- | --- | --- |
| GET | `/health` | Состояние, 200 или 503. |
| GET | `/` | Dashboard. |
| POST | `/api/connection` | Webhook, 202 при приёме. |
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

### Prometheus и Grafana

Используйте [prometheus.yml](monitoring/prometheus.yml) и [grafana-shape.json](monitoring/grafana-shape.json). Prometheus должен находиться в том же сетевом пространстве либо использовать отдельно защищённый ретранслятор. Передайте токен через файл `/etc/prometheus/shape-token`, доступный процессу Prometheus. При импорте Dashboard выберите источник данных Prometheus. Дополнительные сервисы автоматически не устанавливаются.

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

## Сетевые backend

Начните с `SHAPE_NETWORK_BACKEND=auto`, `SHAPE_CLASSIFIER_BACKEND=flower`. Если нативные операции не работают, выберите `SHAPE_NETWORK_BACKEND=tc`, для диагностики сокетов — `SHAPE_SOCKET_BACKEND=ss`, для статистики — `SHAPE_STATS_BACKEND=tc`.

| Слой | По умолчанию | Альтернативы |
| --- | --- | --- |
| Сокеты | `auto` | SOCK_DIAG, пакетный `ss` |
| Правила | `auto` | RTNETLINK, `tc -batch` |
| Статистика | `auto` | RTNETLINK, `tc` |
| Классификация | `flower` | eBPF, автоматический fallback |

Нативный backend управляет интерфейсами, очередями, классами и фильтрами. `iproute2` сохранён для диагностики и совместимости. Сверка правил пытается восстанавливать отсутствующие объекты; восстановление не атомарно, возможны краткие интервалы без ограничений. События закрытия сокетов ускоряют очистку, периодические снимки проверяют идентичность сокетов. Кэш маршрутов и повторное использование идентификаторов уменьшают нагрузку.

### eBPF

Контроллер написан на Rust, классификатор ядра — на C с загрузкой через libbpf. Вместо отдельных Flower-фильтров используются общие классификаторы и карта потоков. Экспериментальный eBPF включайте только после успешного теста:

```bash
SHAPE_TEST_CLASSIFIER=ebpf bash tests/smoke.sh
```

Понадобятся подходящее ядро, `CAP_BPF` и `examples/compose.ebpf.yml`. Перейдите на `SHAPE_NETWORK_BACKEND=netlink` и `SHAPE_CLASSIFIER_BACKEND=ebpf`. Если тест не проходит, используйте Flower. Не запускайте два контроллера в одном namespace.

## Сборка и релизы

Загрузите содержимое проекта в репозиторий [`sansepro/shape`](https://github.com/sansepro/shape) вместе со скрытым каталогом `.github`. Единственный workflow запускается при публикации GitHub Release, включая prerelease. Push в ветки, pull request, синхронизация, отдельная отправка Git-тега и черновики релизов не запускают сборку. Перед публикацией желательно сгенерировать и закоммитить `Cargo.lock` и выполнить сетевые тесты. Проверка файлов и модульные тесты Rust выполняются при релизной сборке до публикации образа.

В **Releases → Draft a new release** создайте SemVer-тег (`vX.Y.Z` или `X.Y.Z`), выберите нужный коммит и нажмите **Publish release**. Actions соберёт образы AMD64/ARM64 и опубликует в `ghcr.io/sansepro/shape` с точным тегом. Актуальный стабильный релиз получит также `latest`; prerelease не перезаписывает этот тег. Для публичной установки сделайте пакет Public в настройках GitHub Packages. Дополнительный токен для штатной сборки GitHub не нужен.

На сервере образ задаётся непосредственно в Compose:

```yaml
services:
  shape:
    image: ghcr.io/sansepro/shape:latest
```

Для фиксации релиза замените `latest` на опубликованный тег или используйте digest. Для приватного пакета потребуется авторизация в GHCR с разрешением чтения. Обновление:

```bash
docker compose -f docker-compose.yml -f compose.shape.yml pull shape
docker compose -f docker-compose.yml -f compose.shape.yml up -d --no-deps --force-recreate shape
```

Для отката укажите предыдущий рабочий образ и повторите команды. Используйте тот же набор `-f`, что и при установке. Перед заменой штатно остановите старый контроллер; не запускайте два контроллера в одном namespace. При пересоздании Remnanode пересоздайте и shape.

## Проверки

```bash
docker build -t shape:local .
docker run --rm shape:local help
bash tests/smoke.sh
SHAPE_TEST_NETWORK_BACKEND=tc bash tests/smoke.sh
SHAPE_TEST_CLASSIFIER=ebpf bash tests/smoke.sh
bash tests/reconcile.sh
```

Для использования локальной сборки укажите `image: shape:local` непосредственно в Compose. Многостадийный Dockerfile компилирует BPF-объект, выполняет модульные тесты Rust (кроме живого теста SOCK_DIAG) и собирает бинарник. В конечном образе нет компилятора Rust; остаются iproute2 и libbpf. Сетевые тесты создают отдельные временные контейнеры, но требуют Docker и поддержки ядра. Сборка, фактическое отображение TUI и шейпинг должны быть подтверждены на Linux перед эксплуатацией. В исходном архиве пока нет сгенерированного `Cargo.lock`; релизный workflow формирует его один раз при отсутствии.

## Диагностика

| Симптом | Проверка |
| --- | --- |
| Нет потоков | Поддержка webhook, совпадение правила, токен, тег, `source` и `inboundLocal`. |
| Некорректный endpoint | Подмена адреса физического TCP-сокета, ненулевой порт, отсутствие Unix Socket. |
| Скорость не ограничивается | Отключите dry-run после проверки классификации, переподключите клиента, проверьте HTB и фильтры. |
| Два устройства делят скорость | Нормально для одного аккаунта в одном Inbound; разные `email` должны иметь разные классы. |
| Начальный всплеск скорости | До установки правил неопознанный трафик проходит без ограничений. |
| Нет адаптивного снижения | Проверьте среднюю скорость, `hot`, порог, режим, время накопления и счётчики HTB. |
| Ошибка сетевого backend | Попробуйте `SHAPE_NETWORK_BACKEND=tc`, `SHAPE_CLASSIFIER_BACKEND=flower`; проверьте модули и разрешения. |
| Нет SOCK_DIAG | `SHAPE_SOCKET_BACKEND=ss`. |
| Ошибка статистики | `SHAPE_STATS_BACKEND=tc`, проверьте IFB. |
| Растут пропуски или потери | Проверьте очередь, потоки, сопоставление сокетов, CPU и задержку классификации. |
| Ошибка eBPF | Вернитесь на Flower, проверьте ядро, CAP_BPF и политику безопасности. |
| Dashboard недоступен | Проверьте SSH-туннель, локальный порт и доступ к контейнеру; не публикуйте API наружу. |

```bash
docker logs --tail=100 shape
docker stats shape remnanode
docker exec shape ip -br link
docker exec shape tc -s class show dev shape-up
docker exec shape tc -s class show dev shape-down
```

Для отключения шейпинга штатно остановите контроллер (`docker stop shape`), он попытается удалить принадлежащие ему правила и IFB. После аварийного завершения проверьте журнал и namespace. Не удаляйте чужие `tc`-правила; безопаснее штатно заменить контроллер или пересоздать изолированный namespace.

## Безопасность

- По умолчанию нет опубликованных портов shape, Docker socket и privileged-режима.
- Корневая файловая система только для чтения, ограничены очереди и размер запросов, используются токен, явные capabilities и ротация логов.
- Не коммитьте `.env`, секреты, экспортированные профили Xray, файлы состояния, сертификаты и ключи.
- `NET_ADMIN` позволяет управлять общим сетевым пространством. При host networking это может затронуть весь хост; предпочтительна изолированная bridge-сеть.
- Один контроллер на namespace. Файловая блокировка защищает только процессы с общим каталогом данных.
- Fail-open означает, что неопознанные потоки, потерянные события, начальная задержка и восстановление правил могут позволить превысить лимит. shape не является механизмом безопасности или биллинга.

## Структура

```text
shape/
├── .github/workflows/release.yml
├── src/
├── bpf/
├── examples/
├── monitoring/
├── tests/
├── tools/
├── Cargo.toml
├── Dockerfile
└── README.md
```

Лицензия не указана; её выбирает владелец репозитория.
