# Nginx / WebSocket

[Главная](../README.md) · [Конфигурация](configuration.md)

Пример VLESS + WebSocket с TLS на Nginx. Для прямого TCP/REALITY не требуется.

| Файл | Назначение |
|---|---|
| [websocket.conf](../examples/nginx/websocket.conf) | Location существующего HTTPS server |
| [inbound.json](../examples/nginx/inbound.json) | Фрагмент Inbound Xray |
| [compose.agent.yml](../examples/compose.agent.yml) | Agent |

1. Подключить Nginx и Remnanode к общей Docker-сети. Имя `remnanode` должно разрешаться из Nginx.
2. Адаптировать порт и путь, сохранить существующих пользователей, TLS и маршрутизацию. Проверить `nginx -t`.
3. Создать в Controller профиль агента с тегом `WEBSOCKET` и назначить правила.
4. Добавить правило webhook со страницы агента в Xray. Переподключить клиента и проверить классификацию перед отключением dry-run.

Для сопоставления физического TCP-сокета не подменять адрес в webhook через `trustedXForwardedFor` или аналогичные механизмы.

> [!WARNING]
> Отключение подмены IP может изменить адрес клиента в Xray и Remnawave и повлиять на IP Limit. Общий физический сокет нескольких аккаунтов не классифицируется. Loopback исключён.
