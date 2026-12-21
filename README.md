# SwarmPanel

Панель для управления пулом VK-аккаунтов. Сервер сам берёт свободную ссылку и контент из пулов и публикует их от имени аккаунта через VK API с IP сервера. Отдельный агент не обязателен; он остаётся опциональным для запуска на других IP.

Документ написан так, чтобы им мог пользоваться и человек, и AI-агент: сначала инварианты и команды, затем детали.

---

## 0. Для агента: что нельзя ломать

- **Ссылки эксклюзивны внутри пула.** Одна `links`-запись выдаётся одному assignment. После успеха — `used`, после ошибки — `available`/`dead`, при VK 214 — удаляется. `kind=post` и `kind=comment` — независимые пулы; один URL может быть в обоих.
- **Режим работы общий.** `settings.work_mode` (`posts`/`comments`/`both`) определяет, ссылки какого пула выдаёт claim.
- **Контент общий.** Контент никогда не резервируется и не «расходуется». Его могут брать все аккаунты одновременно.
- **Ротация контента — на аккаунте.** Список `machines.recent_content_ids` (до 50, уникальный, старые→новые) обновляется во время `claim`, а не в assignment. Не переносите ротацию обратно в историю заданий: очистка истории не должна её сбрасывать.
- **Дневной лимит — на аккаунте.** Счётчик `machines.daily_day` / `daily_completed` (день GMT+3). Не считайте лимит по assignments: историю можно очищать.
- **Токены VK хранятся в Mongo в открытом виде.** Это нужно серверному воркеру для постинга. API не должен возвращать `access_token`/`token_hash`. Хеш используется только для `revoked_tokens` (админские JWT).
- **`from_group=1` только для админов сообщества.** Для участников — `from_group=0`; иначе VK отправит пост в «Предложенные».
- **Подписка на группу:** API `groups.getById`/`groups.isMember`/`groups.join`, при неудаче — browser fallback через `join_requests`. После поста — `groups.leave`, только если аккаунт реально подписался в этом задании (`joined=true`), а не был участником заранее.
- **VK 214 (`access to the wall is closed`)** — ссылка удаляется из пула, ретраев с других аккаунтов нет.
- **Воркер стартует остановленным.** Автозапуск — только `WORKER_AUTOSTART=true`.
- **Браузерные профили Playwright нельзя открывать двумя процессами одновременно.** Внутри refresher есть `withBrowserLock`; при ручном `joins` отключайте join-воркер демона (`JOIN_WORKER_ENABLED=false`).
- **`.env` читается при создании контейнера.** После изменения нужен `docker compose up -d` (recreate), а не `restart`. Пересборка (`--build`) — только для кода/Dockerfile/nginx.

---

## 1. Архитектура

```
┌──────────────┐        HTTPS         ┌──────────────────────────┐
│  Admin UI    │ ───────────────────► │  Rust API (Axum)         │
│  SvelteKit   │ ◄─────────────────── │   ├ claim engine         │
└──────────────┘                      │   ├ server-side worker   │
                                      │   ├ VK client            │
                                      │   └ logs ring buffer     │
                                      │            │             │
                                      └────────────┼─────────────┘
                                                   ▼
                                               MongoDB
                                                   ▲
┌──────────────────────┐  HTTP   ┌────────────────┴──────────────┐
│ refresher (optional) │ ──────► │ join_requests / rotate token  │
│ Playwright + profiles│         └───────────────────────────────┘
└──────────────────────┘
        │
        └──► VK OAuth (login / refresh) и подписка на группы в браузере
```

Компоненты:

- `crates/server` — API, claim-движок, reaper, серверный воркер, VK-клиент, join-requests, in-memory логи.
- `crates/agent` — опциональный внешний воркер для запуска на другом IP.
- `crates/shared` — DTO между сервером и агентом.
- `web` — SvelteKit-панель (статика + nginx в Docker).
- `refresher` — Node/Playwright sidecar: обновляет токены, хранит сессии, подписывается на группы.
- `data/uploads` — изображения/видео (в Docker — volume `uploads`).

---

## 2. Что установить

### Вариант A. Только Docker (рекомендуется)

Нужны:

- Docker Engine / Docker Desktop;
- плагин `docker compose`;
- `git` (чтобы получить репозиторий).

Rust, Node и MongoDB на хосте **не нужны** — всё собирается и работает в контейнерах.

```bash
git clone <repo> swarmpanel
cd swarmpanel
cp .env.example .env
# отредактировать .env: ADMIN_PASSWORD, JWT_SECRET, PANEL_PORT и т.д.
docker compose up -d --build
```

Панель: `http://localhost:${PANEL_PORT:-8080}`. Логин по умолчанию: `admin` / `secureadmin` (сменить в `.env`).

`./setup.sh` **не** нужен, если ставите только Docker: он дополнительно проверяет `cargo` и `npm`.

### Вариант B. Refresher на хосте

Для видимого браузера (капча/вход) нужны:

- Node.js 20+ и npm;
- Playwright Chromium:
  ```bash
  cd refresher
  npm ci
  npx playwright install chromium
  # Linux при нехватке системных библиотек:
  # npx playwright install --with-deps chromium
  ```
- GUI/X11/VNC, если хотите видеть окно. На headless-сервере работает только headless-режим (без ручной капчи).

### Вариант C. Внешний агент

Нужен Rust (cargo), либо используйте Docker. Для штатной работы панели не требуется: серверный воркер включён по умолчанию.

### Вариант D. Локальная разработка

Rust, Node.js 20+, MongoDB (можно контейнером `docker compose up -d mongo`).

---

## 3. Быстрый старт

1. `.env`:
   ```bash
   cp .env.example .env
   ```
   Обязательно поменяйте `ADMIN_PASSWORD` и `JWT_SECRET`, при необходимости `PANEL_PORT`.
2. Запуск:
   ```bash
   docker compose up -d --build
   docker compose logs -f server
   ```
3. Открыть панель и добавить:
   - **Links** — страницы VK (`https://vk.ru/goboblin`, `https://vk.com/club123`) в пул `Посты` или `Комментарии`;
   - **Content** — текст и/или фото/видео;
   - **VK аккаунты** — access token (и при желании имя), срок жизни в часах.
4. На **Обзоре** выбрать режим (`Только посты` / `Только комментарии` / `Посты и комментарии`) и нажать **Запустить**.
5. Наблюдать за работой: **Запуски** — живой лог; **Обзор** — задания и ссылки на посты/комментарии.

### MongoDB

MongoDB поднимается контейнером `mongo`; отдельно ставить не нужно. Коллекции создаются автоматически. Если нужно создать пользователя вручную:

```bash
docker compose exec mongo mongosh
```
```js
use admin
db.createUser({
  user: "admin",
  pwd: "secureadmin",
  roles: [{ role: "root", db: "admin" }]
})
```
Логин/пароль должны совпадать с `MONGO_USER` / `MONGO_PASSWORD`.

---

## 4. Переменные окружения

### Сервер (`docker-compose.yml` → `server`)

| Переменная | По умолчанию | Назначение |
|---|---|---|
| `MONGO_URI` | `localhost:27017` | В Compose переопределяется на `mongo:27017` |
| `MONGO_USER` / `MONGO_PASSWORD` | `admin` / `secureadmin` | Пользователь Mongo |
| `MONGO_DB` | `swarmpanel` | База |
| `ADMIN_USERNAME` / `ADMIN_PASSWORD` | `admin` / `secureadmin` | Вход в панель |
| `JWT_SECRET` | `dev-secret-change-me` | Подпись админских JWT |
| `BIND_ADDR` | `0.0.0.0:8080` | Адрес API |
| `PANEL_PORT` | `8080` | Внешний порт web-контейнера |
| `UPLOAD_DIR` / `WEB_DIR` | `data/uploads` / `web/build` | Локальный режим; в Docker `/data/uploads` и `/nonexistent` |
| `CLAIM_LEASE_SECS` | `120` | Лиза assignment |
| `MAX_IN_FLIGHT_PER_MACHINE` | `4` | Мягкий лимит параллельных заданий (в основном для агентов) |
| `RESET_AFTER_SECS` | `3600` | Возврат `used` ссылок в пул; `0` — выключено |
| `DEFAULT_TOKEN_TTL_SECS` | `86400` | TTL, если клиент не прислал `expires_in`; `0` — без TTL |
| `DAILY_POST_LIMIT` | `20` | Успешных постов на аккаунт в день GMT+3; `0` — без лимита |
| `MAX_UPLOAD_MB` | `512` | Лимит загрузки (синхронизировать с nginx `client_max_body_size`) |
| `VK_API_BASE` | `https://api.vk.com/method` | VK API |
| `VK_API_VERSION` | `5.199` | Версия VK API |
| `REQUEST_TIMEOUT_SECS` | `30` | Таймаут обычных VK-запросов |
| `UPLOAD_TIMEOUT_SECS` | `900` | Таймаут загрузки медиа |
| `UPLOAD_RETRIES` | `3` | Повторы загрузки на connect/timeout/5xx/HTML |
| `VK_FORCE_IPV4` | `false` | Форсировать IPv4 до VK/CDN |
| `WORKER_AUTOSTART` | `false` | Запускать воркер при старте контейнера |
| `WORKER_TICK_SECS` | `10` | Период планировщика |
| `WORKER_MIN_DELAY_SECS` / `WORKER_MAX_DELAY_SECS` | `30` / `180` | Случайная пауза аккаунта между циклами |
| `WORKER_MAX_CONCURRENT` | `1` | Сколько аккаунтов постит одновременно |
| `JOIN_POST_MIN_DELAY_SECS` / `JOIN_POST_MAX_DELAY_SECS` | `20` / `30` | Пауза после подписки перед постом |
| `JOIN_BROWSER_TIMEOUT_SECS` | `300` | Ожидание браузерной подписки; `0` — выключить fallback |
| `GROUP_POST_REQUIRE_PERMISSION` | `false` | Не постить, если `can_post=0` |
| `LEAVE_GROUP_AFTER_POST` | `true` | Отписываться после поста, если подписались в этом задании |
| `COMMENT_VERIFY_DELAY_SECS` | `20` | После комментария подождать N секунд и проверить, что он не удалён; `0` — не проверять |
| `RUST_LOG` | `info` | Уровень логов в stdout |

### Refresher

| Переменная | По умолчанию | Назначение |
|---|---|---|
| `REFRESH_INTERVAL_SECS` | `3600` | Период проверки токенов в daemon |
| `REFRESH_BEFORE_SECS` | `21600` | Обновлять, когда до истечения меньше 6 ч |
| `REFRESHER_INITIAL_DELAY_SECS` | `30` | Задержка перед первым циклом daemon |
| `ACCOUNT_MIN_DELAY_SECS` / `ACCOUNT_MAX_DELAY_SECS` | `30` / `90` | Пауза между аккаунтами в login/refresh |
| `JOIN_POLL_SECS` | `5` | Период опроса join-requests |
| `JOIN_TIMEOUT_SECS` | `180` | Ожидание подписки/капчи на странице |
| `JOIN_HEADLESS` | не задано | `true` — без окна; пусто/false — видимый браузер |
| `JOIN_WORKER_ENABLED` | `true` | Обрабатывать join-requests в `daemon` |
| `VK_CLIENT_ID` | — | `client_id` приложения (один на все аккаунты) |
| `VK_AUTHORIZE_URL` | — | Готовая authorize-ссылка из vkhost (приоритетнее `VK_CLIENT_ID`) |
| `VK_SCOPE` | `wall,photos,video,groups,offline` | Права при сборке authorize-ссылки |
| `VK_AUTH_DOMAIN` | `auto` | `auto`/`vk.ru`/`vk.com` |
| `VK_AUTH_REWRITE_REDIRECT` | `false` | Переписывать `redirect_uri` на `oauth.vk.ru` |
| `USER_AGENT` | — | Кастомный UA браузера |
| `IGNORE_HTTPS_ERRORS` | `false` | Игнорировать TLS-ошибки (только для доверенного прокси) |
| `PROXY_SERVER` / `PROXY_USERNAME` / `PROXY_PASSWORD` | — | Прокси для браузера refresher (глобальный) |
| `BROWSER_CHANNEL` | — | `chrome`, `msedge` и т.п. |
| `CHROMIUM_ARGS` | — | Доп. аргументы Chromium |
| `NO_SANDBOX` | `false` | `--no-sandbox` |
| `REFRESHER_ENABLE_VNC` | `false` | Поднять Xvfb + noVNC в контейнере refresher |
| `REFRESHER_NOVNC_BIND` / `REFRESHER_NOVNC_PORT` | `127.0.0.1` / `6080` | Адрес/порт noVNC |
| `REFRESHER_VNC_PASSWORD` | — | Пароль VNC; пусто — без пароля (только localhost/SSH) |
| `REFRESHER_VNC_GEOMETRY` | `1280x900x24` | Разрешение Xvfb |
| `PANEL_URL` | `http://localhost:8080` | Адрес панели |
| `PANEL_USERNAME` / `PANEL_PASSWORD` | `ADMIN_*` | Логин refresher в панель |
| `PANEL_TOKEN` | — | Готовый админ-JWT (альтернатива логину) |
| `LOGIN_START_URL` | `https://vk.com/` | Стартовая страница для первого входа |
| `SKIP_VK_HOME` | — | `1` — сразу открыть authorize без vk.com |
| `LOGIN_TIMEOUT_SECS` | `900` | Сколько ждать ручного входа |

### Агент (опционально)

| Переменная | По умолчанию |
|---|---|
| `PANEL_URL` | `http://localhost:8080` |
| `VK_ACCESS_TOKEN` | — |
| `POLL_SECS` | `3` |
| `HEARTBEAT_SECS` | `30` |
| `AGENT_CONCURRENCY` | `4` |
| `REQUEST_TIMEOUT_SECS` | `30` |
| `JOIN_POST_MIN_DELAY_SECS` / `JOIN_POST_MAX_DELAY_SECS` | `10` / `15` (агент; сервер — 20/30) |
| `COMMENT_VERIFY_DELAY_SECS` | `20` — проверить, что комментарий не удалён |

---

## 5. Модель данных (MongoDB)

### `links`
`{ _id, url, group, kind, status, reserved_by, reserved_at, assignment_id, used_at, created_at }`
Статусы: `available | reserved | used | dead`; уникальность — пара `(url, kind)`.
- `kind=post` — пул для публикации постов (`wall.post`);
- `kind=comment` — пул для комментариев под последним постом стены (`wall.createComment`);
- legacy-записи мигрируют в `group=Основная`, `kind=post`.

### `link_groups`
`{ _id: <название>, active, created_at }`
- `active=true` — группу использует claim/воркер; `false` — ссылки группы не выдаются.
- Группа создаётся автоматически при добавлении/импорте ссылок; пустые группы можно создавать через API.
- Группы общие для обоих пулов; API отдаёт счётчики `post_*` и `comment_*`.
- Если ссылка не попала ни в одну активную группу — она не будет обработана.

### `contents`
`{ _id, kind, text?, filename?, mime?, storage_path?, hash, status, reserved_by, reserved_at, assignment_id, used_at, created_at }`
- `text` необязателен, если есть файл.
- Уникальность: `hash = sha256(text)` для текста; для медиа без текста — `sha256(файла)`.
- `status=used/dead` — **ручное** исключение из пула. Движок контент не резервирует и не помечает `used`.
- Файлы лежат в `UPLOAD_DIR`; в Mongo только метаданные.

### `machines` (один документ на VK-аккаунт)
`{ _id, name, access_token, token_expires_at, vk_user_id, screen_name, status, last_seen_at, daily_day, daily_completed, recent_content_ids, current_assignment_id, completed, failed, created_at }`
- `access_token` — plaintext, API наружу не отдаёт.
- `token_expires_at` — из `expires_in`; `null` — без срока.
- `daily_day`/`daily_completed` — счётчик успешных постов за день GMT+3.
- `recent_content_ids` — до 50 ID, старая→новая, для ротации контента.
- Статусы: `online | offline | disabled`. `disabled` — единственный, кто исключается из работы. `offline` не мешает claim.

### `assignments`
`{ _id, machine_id, machine_name, link_id, link_url, content_id, content_kind, content_preview, status, lease_expires_at, result, post_url, error, created_at, finished_at }`
Статусы: `in_progress | completed | failed | expired | cancelled`.
`post_url` — ссылка на опубликованный пост (`https://vk.com/wall...`).

### `join_requests`
`{ _id, machine_id, machine_name, group_id, group_url, status, error?, joined?, created_at, updated_at }`
Статусы: `pending | processing | done | failed`.
`joined=true` — браузерный воркер реально нажал «Подписаться»; `false` — страница уже показывала «Вы подписаны».

### `settings`
Один документ `{ _id: "global", reset_after_secs, worker_running, work_mode, content_shared_migrated, updated_at }`.
`work_mode`: `posts | comments | both` — какие пулы ссылок обрабатывать.

### `revoked_tokens`
`{ _id, token_hash, expires_at, revoked_at }` — отзыв админских JWT, TTL-индекс.

---

## 6. Claim и постинг

### Claim (выдача задания)

```
POST /api/agent/claim (или напрямую из серверного воркера)
  ├─ истекшие линки этого аккаунта -> expire
  ├─ in_flight >= MAX_IN_FLIGHT_PER_MACHINE -> 204
  ├─ daily_completed + in_flight >= DAILY_POST_LIMIT -> 204
  ├─ атомарно резервируется одна available-ссылка из активной группы
  │    и нужного пула (work_mode: posts/comments/both)
  ├─ выбирается общий контент (не резервируется)
  ├─ если контента нет -> ссылка освобождается, 204
  ├─ insert assignment (lease_expires_at, link_kind)
  └─ machine: online, last_seen, current_assignment_id, push recent_content_ids
```

`ClaimResponse` содержит `kind` (`post`/`comment`), поэтому и серверный воркер, и внешний агент знают, что делать со ссылкой.

Выбор контента (`pick_content`):

1. Только `status=available`.
2. Сначала — доступный контент, которого **нет** в `recent_content_ids` аккаунта; первый по `_id`.
3. Если все доступные уже в списке — самый давний из списка, который ещё доступен.
4. Список пуст — первый доступный по `_id`.
5. После выбора ID добавляется в `recent_content_ids` (dedupe, `$slice: -50`) **при выдаче задания**, даже если пост потом упадёт.

Следствие: у каждого аккаунта свой цикл в порядке создания контента; очистка истории заданий не сбрасывает ротацию. Контент общий, разные аккаунты могут брать один и тот же.

### Завершение/ошибка

- `complete`: assignment `completed`; ссылка `used`; контент не меняется; `completed += 1`; daily counter += 1; сохраняется `post_url` из `result.url`.
- `fail`: assignment `failed`; ссылка `available` (до 3 фейлов) или `dead`; контент не меняется.
- **Комментарий невозможен** (у последнего поста `comments.can_post=0`, постов нет, VK 18/212, VK не вернул `comment_id`, либо после `COMMENT_VERIFY_DELAY_SECS` комментарий уже удалён/скрыт): ссылка сразу `dead`, assignment **удаляется** из истории, чтобы не висел как успешный/мусорный.
- **VK 214** (`access to the wall is closed`): ссылка сразу `dead` и **удаляется** из `links`; другие аккаунты её не возьмут.
- `expire`/`release`: ссылка `available`, assignment `expired`/`cancelled`.
- Reaper: истекает лизинги, возвращает `used` ссылки в пул через `RESET_AFTER_SECS`, очищает истёкшие VK-токены.

### Постинг

1. `utils.resolveScreenName` (или числовой id / `club`/`public`).
2. Если `kind=comment` (пул комментариев):
   - для сообщества `groups.getById` используется только чтобы понять `is_admin` (`from_group`);
   - медиа загружается один раз: фото `photos.getWallUploadServer` → upload → `photos.saveWallPhoto`, видео `video.save` → upload;
   - `wall.get(owner_id, count=10)`; закреплённые (`is_pinned=1`) пропускаются, выбирается пост с максимальным `date`;
   - если постов нет или `comments.can_post=0` — ссылка `dead`, assignment удаляется из истории;
   - `wall.createComment(owner_id, post_id, message, attachments, from_group?)`;
   - требуется положительный `comment_id` в ответе, иначе ошибка;
   - если `COMMENT_VERIFY_DELAY_SECS>0`, подождать N секунд и проверить через `wall.getComments`, что комментарий ещё виден; если он удалён/скрыт — ссылка `dead`, assignment удаляется;
   - `wall.post` **не** вызывается.
3. Если `kind=post` (пул постов):
   - для сообщества: `groups.isMember` / `groups.join`, при необходимости браузерная подписка (`refresher joins`), пауза `JOIN_POST_*`;
   - `from_group=1` только при `is_admin=true`;
   - при `GROUP_POST_REQUIRE_PERMISSION=true` и `can_post=0` пост не создаётся;
   - медиа загружается один раз;
   - `wall.post(owner_id, message, attachments, from_group?)`;
   - после успешного поста `groups.leave`, если подписались в этом задании и `LEAVE_GROUP_AFTER_POST=true`.
4. Ошибки VK (HTTP 200 с `error`) возвращаются строкой `VK error N: ...`; assignment фейлится.
5. Результат: для поста — `owner_id`, `post_id`, `url`; для комментария — `owner_id`, `post_id`, `comment_id`, `url`.

---

## 7. Серверный воркер и внешний агент

### Серверный воркер (по умолчанию)

- Работает внутри `swarm-server`.
- Стартует **остановленным**; запуск/остановка — в UI (`/api/worker/start|stop`), состояние в `settings.worker_running`.
- Режим работы — `posts`, `comments` или `both` (`settings.work_mode`, UI-селектор рядом с «Запустить», API `POST /api/worker/mode`). Режим общий для серверного воркера и агентов.
- После нажатия «Запустить» **первый запущенный аккаунт** идёт без задержки; остальные — со случайной паузой `WORKER_MIN_DELAY_SECS…WORKER_MAX_DELAY_SECS`.
- `WORKER_MAX_CONCURRENT=1` — посты строго по одному; аккаунты выбираются в случайном порядке.
- Постит с IP сервера.
- `WORKER_AUTOSTART=true` — включать при старте контейнера.

### Внешний агент (опционально)

- `crates/agent`, один процесс = один аккаунт (`VK_ACCESS_TOKEN`).
- Аутентификация в панели — точное совпадение `access_token` (plaintext).
- Полезен, если аккаунтам нужны разные IP.
- Уважает общий `work_mode`; комментарии поддерживает, видео — нет.
- Запуск: `cargo run -p swarm-agent` или `./run-agent.sh`.

---

## 8. Refresher (токены и подписки)

Refresher — sidecar на Node/Playwright, хранит браузерные профили и сессии в `refresher/profiles/<name>/` (+ `storage-state.json`).

### Настройка

1. Создать конфиг аккаунтов:
   - простой список — `refresher/accounts.txt` (по имени в строке);
   - или `refresher/accounts.json` для overrides (`machine_id`, `authorize_url`, `client_id`, `scope`, `profile`).
   - `accounts.txt` + `accounts.json` объединяются по имени.
2. Задать один раз в `.env`:
   ```env
   VK_CLIENT_ID=...          # из vkhost
   # или VK_AUTHORIZE_URL=...
   VK_SCOPE=wall,photos,video,groups,offline
   ```
3. Добавить имена:
   ```bash
   cd refresher
   node src/main.js add acc1 acc2
   node src/main.js list
   ```
4. Первый вход (видимый браузер):
   ```bash
   HEADLESS=false node src/main.js login
   # или: login acc1 acc2
   ```
   Сначала откроется `vk.com`; войдите (SMS/капча/QR). Затем скрипт откроет authorize, нажмёт «Разрешить», получит токен и сохранит `storage-state.json`.
5. Проверка:
   ```bash
   node src/main.js status
   ```

### Вход без GUI (Xvfb + noVNC)

Docker-образ refresher содержит `Xvfb`, `x11vnc` и `noVNC`. Для входа без физического монитора:

```bash
docker compose --profile refresher up -d --build
./refresher/vnc-login.sh goboblin
```

Откройте `http://127.0.0.1:6080/vnc.html?autoconnect=1&resize=scale`. Если refresher на удалённом хосте:

```bash
ssh -L 6080:127.0.0.1:6080 <user>@<host>
# затем открыть http://127.0.0.1:6080/vnc.html?autoconnect=1&resize=scale
```

Скрипт останавливает refresher-daemon (чтобы не было двух браузеров на один профиль), запускает одноразовый контейнер с `ENABLE_VNC=true` и `HEADLESS=false`, а после входа напоминает поднять daemon обратно. Внутри схема: `Xvfb :99` → `x11vnc :5900` → `websockify/noVNC :6080`.

- Порт по умолчанию слушает только `127.0.0.1` (`REFRESHER_NOVNC_BIND`).
- Для доступа снаружи поставьте `REFRESHER_NOVNC_BIND=0.0.0.0` и обязательно `REFRESHER_VNC_PASSWORD`.
- Переменные: `REFRESHER_ENABLE_VNC`, `REFRESHER_NOVNC_PORT`, `REFRESHER_VNC_PASSWORD`, `REFRESHER_VNC_GEOMETRY`.

На Linux-хосте без Docker:

```bash
sudo apt install xvfb x11-utils x11vnc novnc websockify
Xvfb :99 -screen 0 1280x900x24 -ac &
DISPLAY=:99 x11vnc -localhost -forever -shared -rfbport 5900 &
websockify --web=/usr/share/novnc 6080 127.0.0.1:5900 &
cd refresher
DISPLAY=:99 HEADLESS=false node src/main.js login goboblin
```

### Команды

| Команда | Что делает |
|---|---|
| `node src/main.js login [name...]` | Вход и первичное получение токена; без имён — все |
| `node src/main.js refresh [name] [--force] [--headed] [--relogin]` | Один проход обновления; по умолчанию headless, пропускает токены с запасом >6 ч; `--force` — принудительно; `--relogin` — при отсутствии сохранённой сессии открыть vk.com для входа |
| `node src/main.js joins` | Обрабатывать браузерные подписки на группы (видимый браузер по умолчанию на хосте) |
| `node src/main.js daemon` | Фоново: refresh раз в час + обработка joins (если `JOIN_WORKER_ENABLED=true`) |
| `node src/main.js add <name...>` | Добавить имена в `accounts.txt` |
| `node src/main.js list` | Показать имена/профили |
| `node src/main.js set-token <name> '<url-or-token>'` | Сохранить токен вручную (из URL берётся `expires_in`) |

### Важно

- Токенам нужен scope `groups` (автоподписка и `groups.leave`). `groups` добавляется к authorize автоматически.
- `groups.isMember` может отставать/врать для публичных страниц; сервер доверяет странице «Вы подписаны» и продолжает.
- `refresh` не проходит логин: при мёртвой сессии пишет `VK session expired` и просит `login`. `--relogin` открывает vk.com, если сохранённой сессии нет.
- Между аккаунтами выдерживается `ACCOUNT_MIN_DELAY_SECS…ACCOUNT_MAX_DELAY_SECS` (30–90 с), чтобы VK не отвечал `api_error`.
- Для капчи в браузерной подписке нужен видимый браузер: `HEADLESS=false node src/main.js joins` на машине с GUI.
- В контейнере `JOIN_HEADLESS=true` (без окна). Если запускаете `joins` вручную — отключите join-воркер демона (`JOIN_WORKER_ENABLED=false`), чтобы не было двух браузеров на один профиль.
- Профили и `storage-state.json` = полный доступ к аккаунту: не коммитить (уже в `.gitignore`), права `700`, аккуратные бэкапы.
- Docker sidecar:
  ```bash
  docker compose --profile refresher up -d --build
  docker compose logs -f refresher
  ```

---

## 9. UI

- **Обзор** — статистика пулов, аккаунты online/offline, выбор режима (только посты / только комментарии / оба), старт/стоп воркера, последние задания (без `failed`), колонка «Пост» (ссылка на VK-пост или комментарий), экспорт CSV (только `completed`, без колонок времени), «Очистить историю» (удаляет завершённые задания; посты в VK остаются), переход в «Запуски».
- **VK аккаунты** — добавление/замена токена (срок жизни в часах; 0 = бессрочно), статус, `сегодня X/20`, дата истечения.
- **Запуски** — живой in-memory лог (INFO/WARN/ERROR, последние 1000 записей, обновление 2 с), старт/стоп, фильтр «только ошибки».
- **Ссылки / Контент** — два пула ссылок: `Посты` (`wall.post`) и `Комментарии` (`wall.createComment` под последним незакреплённым постом); пул и группа указываются при добавлении/импорте, можно загрузить текстовые файлы (`.txt`/`.csv`) — группа берётся из имени файла, ссылки из содержимого; чекбоксы групп включают/выключают их для воркера, кнопка `×` удаляет группу вместе со всеми её ссылками; контент: текст необязателен, фото/видео, `Исключить`/`Вернуть в пул`.
- **Настройки** — `RESET_AFTER_SECS` (только для ссылок).

Логи на странице «Запуски» **не persist**: при пересоздании контейнера буфер очищается. Полный stdout — в `docker compose logs`.

---

## 10. API

Публичное:

| Метод | Путь |
|---|---|
| GET | `/healthz` |
| POST | `/api/auth/login` |
| POST | `/api/auth/logout` |

Админ (Bearer JWT):

| Метод | Путь |
|---|---|
| GET | `/api/me` |
| GET/POST | `/api/links` (POST принимает `group`, `kind`; GET фильтрует `?group=&kind=`) |
| POST | `/api/links/import` (принимает `group`, `kind`) |
| POST | `/api/links/bulk-status` |
| GET/POST/PATCH/DELETE | `/api/link-groups` (список, создание, `{ name, active }`, удаление группы со ссылками) |
| PATCH/DELETE | `/api/links/{id}` |
| POST | `/api/links/{id}/status` |
| GET/POST | `/api/contents` |
| DELETE | `/api/contents/{id}` |
| POST | `/api/contents/{id}/status` |
| POST | `/api/contents/{id}/edit` |
| GET | `/api/contents/{id}/media` |
| GET/POST | `/api/machines` |
| DELETE | `/api/machines/{id}` |
| POST | `/api/machines/{id}/rotate` |
| POST | `/api/machines/{id}/toggle` |
| GET/DELETE | `/api/assignments` (`?limit=500` по умолчанию, `limit=0` — все; `?exclude_status=failed`) |
| DELETE | `/api/assignments/{id}` |
| POST | `/api/assignments/{id}/release` |
| GET | `/api/join-requests?status=pending` |
| POST | `/api/join-requests/{id}/complete` |
| GET | `/api/stats` |
| GET | `/api/worker` (`{ running, mode }`) |
| POST | `/api/worker/start` |
| POST | `/api/worker/stop` |
| POST | `/api/worker/mode` (`{ mode: posts\|comments\|both }`) |
| GET | `/api/logs?after=ID&limit=N` |
| GET/PUT | `/api/settings` |

Агент (Bearer = VK access token):

| Метод | Путь |
|---|---|
| POST | `/api/agent/claim` |
| POST | `/api/agent/heartbeat` |
| POST | `/api/agent/assignments/{id}/heartbeat` |
| POST | `/api/agent/assignments/{id}/complete` |
| POST | `/api/agent/assignments/{id}/fail` |
| POST | `/api/agent/assignments/{id}/release` |
| GET | `/api/agent/contents/{id}/media` |

Формат токена для UI/`set-token`: только `access_token` без `Bearer`; в `set-token` можно передать полный URL с `#access_token=...&expires_in=...` (в кавычках из-за `&`).

---

## 11. Частые операции

### Добавить аккаунт
UI → VK аккаунты → вставить `access_token` → срок жизни (часы). Или:
```bash
curl -X POST http://localhost:8080/api/machines \
  -H "Authorization: Bearer $ADMIN_JWT" \
  -H 'content-type: application/json' \
  -d '{"name":"acc1","access_token":"vk1.a...","expires_in":86400}'
```

### Обновить токен
UI «Заменить токен» или `POST /api/machines/{id}/rotate` с `{access_token, expires_in, vk_user_id?, screen_name?}`. После ротации статус `offline`, воркер подхватит на следующем цикле.

### Добавить ссылки в пул и группу
UI → Ссылки: выберите пул (`Посты` / `Комментарии`), укажите группу, затем отметьте нужные группы чекбоксами — только они будут использоваться воркером. Через API:
```bash
curl -X POST http://localhost:8080/api/links/import \
  -H "Authorization: Bearer $ADMIN_JWT" \
  -H 'content-type: application/json' \
  -d '{"group":"Москва","kind":"post","urls":["https://vk.com/club1","https://vk.com/club2"]}'

curl -X POST http://localhost:8080/api/links/import \
  -H "Authorization: Bearer $ADMIN_JWT" \
  -H 'content-type: application/json' \
  -d '{"group":"Москва","kind":"comment","urls":["https://vk.com/club1"]}'
```
Выбрать режим работы воркера:
```bash
curl -X POST http://localhost:8080/api/worker/mode \
  -H "Authorization: Bearer $ADMIN_JWT" \
  -H 'content-type: application/json' \
  -d '{"mode":"both"}'
```
Включить/выключить группу:
```bash
curl -X PATCH http://localhost:8080/api/link-groups \
  -H "Authorization: Bearer $ADMIN_JWT" \
  -H 'content-type: application/json' \
  -d '{"name":"Москва","active":false}'
```
Удалить группу и все её ссылки:
```bash
curl -X DELETE http://localhost:8080/api/link-groups \
  -H "Authorization: Bearer $ADMIN_JWT" \
  -H 'content-type: application/json' \
  -d '{"name":"Москва"}'
```

### Экспорт CSV и очистка истории
Обзор → «Экспорт CSV» выгружает только успешно выполненные задания (`GET /api/assignments?status=completed&limit=0`) с колонками `machine,link,content,post_url` (без времени). В блоке «Последние задания» задания со статусом `failed` не показываются (`?exclude_status=failed`).

Обзор → «Очистить историю» (`DELETE /api/assignments`) удаляет `completed|failed|expired|cancelled`; in-progress не трогает. Ежедневный лимит и ротация контента при этом сохраняются. Одиночное удаление — `DELETE /api/assignments/{id}`.

### Изменить `.env`
```bash
# только env:
docker compose up -d
# если меняли код/Dockerfile/nginx:
docker compose up -d --build
```
`docker compose restart` не перечитывает env.

---

## 12. Troubleshooting

| Симптом | Причина / действие |
|---|---|
| `VK error 5: invalid access_token` | токен истёк/привязан к другому IP. Обновить токен; постить/обновлять с одного IP/VPN |
| `Unknown method passed [3]` на login | VK ID-логин сломан. Используйте `login` (сначала vk.com), QR, другое приложение/client_id |
| `VK session expired` | сессия профиля умерла → `HEADLESS=false node src/main.js login <name>` |
| `error sending request` / `Connect ... timeout` | сеть/VPN до VK CDN. Проверьте `*.mycdn.me`, `*.userapi.com`; `UPLOAD_TIMEOUT_SECS`, `VK_FORCE_IPV4=true` |
| `invalid VK photo upload response` | не-JSON от upload-CDN. Новые логи показывают status/content-type/body; retry с новым upload URL. Часто rate limit/капча CDN |
| `VK error 214 ... wall is closed` | ссылка удаляется из пула автоматически |
| `browser page reports membership, but groups.isMember says no` | VK API отстаёт/публичная страница; сервер доверяет странице и продолжает |
| `has no direct posting rights ... suggested posts` | аккаунт не админ/редактор; пост уйдёт в «Предложенные». Дайте права или `GROUP_POST_REQUIRE_PERMISSION=true` |
| `could not join ... token needs 'groups' scope` | перевыпустить токен с `groups` |
| «нет токена» у старых аккаунтов | аккаунты созданы до сохранения plaintext-токенов; нажмите «Заменить токен» |
| Воркер не постит | проверьте, что процесс запущен, у аккаунта есть валидный токен, пулы не пусты, не достигнут `DAILY_POST_LIMIT`; смотрите «Запуски» |
| Счётчик `сегодня X/20` не растёт | считаются только успешные посты; проверьте статус заданий и `completed_today` в `/api/machines` |
| Контент повторяется | ротация per-account; проверьте `machines.recent_content_ids`; новые дубликаты вычищаются при claim. Старые дубликаты исчезнут по мере работы |
| `Overlapping method route` при старте | дублирующийся маршрут в `main.rs`; исправить и пересобрать |
| Профиль Playwright занят | не запускайте `joins` и `refresh`/daemon одновременно на одних профилях; `JOIN_WORKER_ENABLED=false` для ручного joins |

---

## 13. Разработка и проверки

```bash
cargo fmt --all
cargo check --workspace --all-targets
cargo clippy -p swarm-server --all-targets
cargo test -p swarm-server

cd web && npm run build

cd refresher && node --check src/main.js

docker compose config
```

Локальный запуск:

```bash
./setup.sh                 # Mongo + frontend build + cargo check/test
cargo run -p swarm-server  # API + UI на :8080
cd web && npm run dev      # dev UI :5173
```

`setup.sh` требует `docker`, `cargo`, `npm`; `./setup.sh --stack` собирает и запускает весь compose.

---

## 14. Структура репозитория

```
swarmpanel/
├─ Cargo.toml                 # workspace
├─ docker-compose.yml         # mongo + server + web (+ refresher profile)
├─ setup.sh / run-agent.sh
├─ scripts/env.sh
├─ .env / .env.example
├─ crates/
│  ├─ shared/                 # DTO
│  ├─ server/                 # Axum API, claim, worker, VK, join-requests
│  └─ agent/                  # опциональный внешний воркер
├─ refresher/                 # Playwright: login/refresh/joins/daemon
├─ web/                       # SvelteKit UI
└─ data/uploads/              # медиа (runtime, gitignored)
```

---

## 15. Безопасность и ограничения

- VK-токены хранятся в MongoDB **в открытом виде** — иначе сервер не сможет постить. Защищайте БД, бэкапы и доступ к серверу.
- `refresher/profiles/` и `storage-state.json` — полный доступ к аккаунтам. Не публикуйте, не коммитьте, ограничьте права.
- Смените `JWT_SECRET`, `ADMIN_PASSWORD`, пароль Mongo перед публикацией.
- Для удалённой панели — TLS (Caddy/nginx) или SSH-туннель: токены ходят как Bearer.
- Один IP на много аккаунтов — риск антифрода VK. Прокси в серверном воркере не реализованы (глобальный прокси есть только у refresher-браузера).
- Использование чужих `client_id` (vkhost) и массовая автоматизация — риск блокировок и нарушение ToS VK.
- Подписка/отписка от групп — видимые действия в VK.

---

## 16. Roadmap

- Автоматический refresh-token flow VK (Authorization Code + PKCE) вместо браузерных сессий.
- Per-account прокси для серверного воркера.
- SSE/WebSocket для логов и дашборда.
- UI dead-letter и настройки ретраев/шаблонов по ссылке.
- Prometheus-метрики, структурные аудит-логи, retention для assignments.
- Шифрование токенов в Mongo и object storage (S3/MinIO) для медиа.
</content>
