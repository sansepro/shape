# Диагностика

[Главная](../README.md) · [Конфигурация](configuration.md) · [Мониторинг](monitoring.md) · [Режимы](modes.md)

## Типовые проблемы

| Симптом | Проверка |
|---|---|
| Agent не регистрируется | DNS, HTTPS, сертификат reverse proxy, регистрационный токен (24 ч) |
| Agent офлайн | HTTP/2, маршрут `/shape.v1.Control/Connect`, h2c на порту 9443, срок сертификата Agent |
| Ревизия не применена | Ошибка в панели, логи, доступность backend |
| Нет соединений | Inbound Tag, `X-API-Key`, `routing.rules`, network namespace, TCP-сокет |
| Нет ограничения | `dry_run`, исключения, выбранный профиль, интерфейс, HTB-класс |
| Не работает eBPF | `network_backend=netlink`, поддержка ядра, `NET_ADMIN`, `BPF`, логи BPF Verifier |
| Низкая скорость Fair Use | `max_limit`, резервы остальных режимов, внешнее узкое место |
| Не срабатывает Quota | Объём за окно, максимальная скорость, `sample_interval_effective_ms` |

Agent и Xray должны работать в одном network namespace. Loopback не классифицируется. Нативный UDP не шейпится.

## Команды

```bash
docker logs --tail=100 shape-controller
docker logs --tail=100 shape-agent
docker exec shape-agent shape status
docker exec shape-agent shape users
docker exec shape-agent shape check
docker exec shape-agent ss -xln
docker exec shape-agent tc -s class show dev shape-up
docker exec shape-agent tc -s class show dev shape-down
docker exec shape-agent tc -s qdisc show dev shape-up
docker exec shape-agent tc -s qdisc show dev shape-down
```

## Статус Agent

| Поле | Проверка |
|---|---|
| `healthy`, `profiles_valid` | Состояние Agent и конфигурации |
| `revision` | Применённая ревизия |
| `network_backend`, `classifier_backend` | Фактические backend |
| `mapped`, `flows`, `users` | Классифицированные соединения и аккаунты |
| `queue_depth`, `queue_high_water`, `queue_dropped` | Занятость и потери очереди событий |
| `tc_errors`, `stats_errors`, `counter_missing` | Ошибки сетевых операций и статистики |
| `reconciles`, `repair_errors` | Восстановление правил и его ошибки |
| `destroy_overruns`, `destroy_recovery_scans` | Переполнения SOCK_DIAG и дополнительные сверки |
| `network_audit_last_ms` | Фактическая длительность последнего аудита |
| `network_verified_flows`, `bpf_verified_entries` | Результат последней проверки правил и BPF-карты |
| `sample_interval_effective_ms` | Фактический настроенный интервал замеров |

`destroy_overruns` — число сигналов переполнения, не количество потерянных сообщений. После восстановления необходимо проверить очистку классов и фильтров. Счётчики накопительные; сравнивайте изменения за интервал.

## Проверка применения лимита

1. На тестовом Agent установить `dry_run=false` и открыть TCP-соединение.
2. Проверить его в разделе «Аккаунты».
3. Изменить `speed_client` и `speed_client_min` в назначенном профиле.
4. Проверить совпадение требуемой и применённой ревизий, `rate` и `ceil` HTB.
5. Измерить скорость того же TCP-соединения в течение нескольких интервалов.

## Связь с Controller

- Без первой конфигурации Agent ожидает Controller.
- При потере связи продолжает работу с последней применённой конфигурацией.
- При восстановлении связи выполняется повторная синхронизация.
- При ошибке применения — откат. Если откат невозможен, Agent очищает принадлежащие ему правила и завершает процесс.

## Безопасность и данные

- Публичный доступ — только через HTTPS reverse proxy. Порты Controller `8080`, `9443` и TCP API Agent не публиковать.
- Для частного HTTPS CA используйте `SHAPE_CONTROLLER_CA` с доверенным PEM-файлом.
- Регистрация Agent: одноразовый токен, индивидуальный сертификат, подписанный challenge.
- Администратор: одноразовый код первичной настройки, scrypt, защищённые cookie-сессии, TOTP (при включении). Перезапуск Controller завершает сессии.
- Перед обновлением остановите Controller и сохраните весь volume `controller-data` (SQLite, CA и ключи).
- Для каждого Agent используйте отдельный каталог данных. Не публикуйте токены, ключи, базу и резервные копии.
- Не удаляйте `interfaces.json` и журнал владения TC-правилами для повторной регистрации. Не удаляйте чужие правила по одному приоритету.

### Перевыпуск сертификата Agent

Срок действия — 365 дней; автоматического продления нет.

1. Выпустить новый регистрационный токен на странице Agent.
2. Остановить Agent.
3. Удалить из его каталога данных только `identity.json`, `agent.key`, `agent.csr` (если есть).
4. Указать новый `SHAPE_REGISTRATION_TOKEN` и запустить Agent.

Рабочую конфигурацию и журнал TC сохранить. Отзыв регистрации не останавливает автономный шейпинг.

### Миграция старых установок

- Старый протокол gRPC и тестовая база PostgreSQL несовместимы; автоматического импорта нет.
- Перед повторной регистрацией на другом Controller штатно очистите собственные TC-правила; сохраните журнал владения, удалите старую конфигурацию и файлы регистрации только после проверки очистки.
- Не запускайте две версии shape в одном network namespace. Правила без меток владения не удаляются автоматически.

## Тесты

Запускайте сетевые тесты на отдельном Linux-хосте с Docker, Python 3, IFB, HTB и поддерживаемыми capabilities, вне рабочего network namespace Xray.

| Команда | Проверка |
|---|---|
| `bash tests/final.sh` | Сборки, шесть режимов, нагрузка, ownership и восстановление |
| `FINAL_STRESS=1 bash tests/final.sh` | Дополнительная нагрузка 1500 аккаунтов × 20 соединений |
| `bash tests/maintenance.sh` | CPU, аудит, завершение, BPF IPv4/IPv6 |
| `bash tests/modes.sh netlink flower` | Индивидуальные и смешанные режимы |
| `bash tests/load.sh netlink flower 1000 20` | 20 000 одновременных соединений |
| `node --test controller/*.test.js web/tests/*.test.js` | Controller и логика Web UI |
| `node tests/history-benchmark.mjs` | SQLite: 30 дней, восемь агентов (синтетические данные) |

Отчёты: `final-results-*`, `maintenance-results-*`, `load-results-*`. Сетевые тесты не заменяют длительную проверку под реальным трафиком.
