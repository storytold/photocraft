# PhotoCraft adapter to RFC-0020 — plan and first increment

- Дата: 2026-11-25 (обновлено 2026-12-09: hook, свойства слоя, structural-конверт,
  кадр тайловых дельт, серверный снапшот, presence, конверт, WebSocket и панель
  участников реализованы)
- Ветка: `collab/adapter` (PR #16985 стоит на `fork/main` 13520900d0; дрейф
  `origin/main` меряется гейт-веткой `gate/rfc0020-adapter` и `git merge-tree`)
- Крейт: `crates/collab-adapter` (`photocraft-collab-adapter`), Class L2 в
  `xtask/src/layers.rs` (doc + raster + geom + color, без движка и UI)
- Соответствие ADR: `adr-conformance.md`

## Шесть поверхностей адаптера

1. **Session.** Документные мутации идут через `Session::edit_with`
   (`crates/engine-core/src/session/execute.rs:239`); `Session::execute`
   (`execute.rs:14`) — только вход команд. В `edit_with` приходят и команды
   (`execute` → `dispatch`), и результаты фоновых задач, которые применяются на
   завершении через `Session::edit` (`crates/engine-core/src/jobs.rs:921`), а
   `edit`/`edit_visibility` — публичные обёртки того же шва. Сам `edit_with` —
   `pub(crate)`, поэтому адаптер не может подписаться на него снаружи. Хук лежит в
   PR #16985 (ветка `collab/adapter`, коммит `44fe4a6bc9`): в этой docs-ветке
   исходников движка нет, поэтому символы ниже существуют там, а не в
   `origin/main`. `Session::add_edit_observer` (`engine-core/src/lib.rs`,
   `EditObserver`) получает метку правки и пару `&Arc<Document>` до и после неё;
   `edit_with` вызывает наблюдателей после публикации документа
   (`session/execute.rs:359-370` на ветке `collab/adapter`). Пара — те же
   COW-снимки, что уже держит история, поэтому наблюдение не копирует документ,
   а сессия наружу не открывается. По этой паре классификация операции
   (`command`/`primitive`/`structural`), дельта и undo-запись видят и прямые
   правки, и завершение задачи. Пара не несёт актора: его знает сервер из
   аутентификации и передаёт в адаптер вместе с операцией; тот же актор выбирает
   `UndoLog` при завершении фоновой задачи, иначе undo попадёт в чужой журнал.
   Undo, redo и rollback собственной истории тоже доставляют пару с меткой
   отменяемого шага (`session/history.rs` на той же ветке), так что зеркало не
   отстаёт от навигации по истории; живая сессия при этом ведёт откат журналом
   адаптера (ADR-0010), а не глобальной историей.
   Мимо шва идут:
   - перестройка текстовых кэшей (`session/layers.rs`) — производные кэши в
     дельту не входят;
   - `timeline.*`: `with_timeline` (`cmd/timeline_cmds.rs:31-45`) сохраняет и
     синхронизирует видео-кадры и заменяет документ напрямую. В v1 таймлайн и
     видео-слои **исключены** из совместного редактирования (адаптер несёт
     пиксели, маски и поля слоя; `with_timeline` не проходит через
     `edit_with`, поэтому наблюдатель его не видит); при их подключении
     понадобится отдельный шов, а не расширение `edit_with`.
   - конфигурационные записи: `image.variables.*` (`set_vars`,
     `cmd/variables_cmds.rs:120`), `analysis.*`, History Options и восстановление
     истории заменяют документ напрямую. В v1 они не сотрудничают (конфигурация,
     отчёт и локальная история); подключение — через собственный шов.
   Порядок, дедуп `opId`, lease и роль — у сервера.
2. **Deltas.** `diff(&Document, &Document) -> ChangeSet`: пиксели и маски —
   `TileDelta::Patch` (разреженные пиксели + их новые байты), целый тайл —
   `TileDelta::Replace` (новый тайл, смена формата). `each_changed_tile`
   (`crates/engine-core/src/damage.rs:11`) остаётся в движке внутренним; его
   правило (сравнение указателей COW-тайлов, без чтения пикселей) адаптер
   повторяет для `Surface`, потому что ему нужны не только координаты, но и
   сами изменённые пиксели. Смена только default поверхности (fade и подобные)
   даёт пустую карту тайлов, поэтому `diff` кладёт такую поверхность в
   `ChangeSet::resets`, а `apply` заменяет её целиком; иначе реплики сохранили бы
   старый default. Поля слоя (`visible`, `opacity`, `blend`, `name`, `locks`,
   порядок сиблингов) идут отдельным списком `ChangeSet::properties`, не
   тайлами. Появление, удаление и перенос слоя, маска (добавление/удаление или
   смена её настроек) и содержимое смарт-объекта — `ChangeSet::structure`
   (см. третий инкремент); пиксели нового слоя едут вместе с ним, а не
   тайлами. Производные кэши (`text/shape/smart/fill`) в дельту не входят.
   Два ограничения записаны явно до следующего инкремента: `ChangeSet::resets`
   пока только сигнализирует смену default/формата, и `apply` его не
   применяет — вместе с целой поверхностью это отдельная работа; порядок
   structural-дельт должен учитывать зависимости (создать группу-назначение
   раньше якоря, вынести выживших детей раньше удаления группы, планировать
   batch-ходы по промежуточному дереву), иначе одна правка с несколькими
   ходами не применяется одним проходом.
3. **Undo.** `UndoLog` на актора: шаг хранит before/after-образы затронутых
   тайлов и список реально изменённых пикселей. Undo сверяет только эти
   пиксели — правки других пикселей того же тайла не конфликтуют, — строит
   обратную дельту и применяет её как новую операцию; если текущее значение
   хотя бы одного пикселя шага не равно оставленному, отказ `undo-conflict`
   (retryable:false). Проверка сравнивает значения, не происхождение: чужой
   edit, вернувший то же значение (ABA), в v1 не виден; per-pixel version —
   следующий шаг, как и provenance в общем контракте. Формат и default каждой
   затронутой поверхности сверяются в том же проходе до записи любого тайла.
   Для свойств слоя (`visible`, `opacity`, `blend`, `name`, `locks`, порядок)
   инверсия сверяет текущее значение с тем, что оставил шаг, и при расхождении
   отказывает **всю** инверсию до записи пикселей. Undo применяет
   переставленную пару (after → before), redo — исходную (before → after):
   повторно переставленная пара на redo увидела бы уже стоящее after-значение и
   молча оставила бы отменённое состояние.
   **Сброс поверхности** (смена формата или default, `ChangeSet::resets`) v1 не
   отменяет: шаг без тайлов, структуры и полей не попадает в undo-стек, но
   очищает redo. Целая замена поверхности как инверсия запрещена — она стёрла бы
   краску, нанесённую другим актором после сброса. Если отмена сброса появится,
   она обязана нести состояние поверхности на момент шага и отказывать
   `undo-conflict` при любом тайле, изменившемся после него, а не заменять
   поверхность целиком.
   Structural-шаги (`Create`/`Delete`/`Move`,
   `Mask`, `Smart`, `Content`) проверяются в том же проходе до первой записи:
   удалённое поддерево и его якорь берутся из `before`-документа, а не из
   дельты (пиксели удаления не едут по сети). `crates/ops` не трогаем.
4. **Presence.** Курсор, выделение, активный слой, вьюпорт — отдельный кадр,
   не журналируется и не входит ни в версию, ни в снапшот. `presence::PresenceBoard`
   держит последнюю запись на пира (latest-wins по монотонным часам), роль ставит
   релей из сессии, а не отправитель; `PresenceEntry` несёт `peer`, `role`, `at:
   Option<Presence>` и `clock`. Релей фанаутит записи с ограниченной историей
   (128) и отдаёт текущий board как handoff при join/reconnect; `Session::presence_since`
   в шве и `DocSession::{presence, presence_updates, publish_presence}` —
   клиентская половина. Presence разрешён и viewer'у; публикация не двигает head
   и не пишет в журнал. Сокет с седьмого инкремента здесь же: `wire` + `ws`
   (native RFC 6455 и wasm-плоскость данных), `panel` — вид панели; host-bridge
   кабинета остаётся в слое клиента.
5. **Commit.** `Headless::save` на сервере; адаптер отдаёт авторитетный
   `Document`, не байты файла. Callback объявлен (`commit::CommitSink`, четвёртый
   инкремент): релей передаёт документ и версию, коммит не двигает head и журнал.
   С пятнадцатого инкремента owner просит commit **по проводу**
   (`ClientMsg::Commit` → `ServerMsg::Committed`): сервер сериализует свой
   документ, ответ — квитанция `{version, bytes:<размер>}`, поэтому отставшая
   реплика не становится источником файла. Кодировщик `.pcraft` — в слое сервера
   (`format` L3 выше адаптера L2); сквозной round-trip проверен тестом
   `photocraft-io`. Если у релея нет sink, owner кодирует свою реплику, и байты
   идут в кабинет transferred `ArrayBuffer` через `craft::web_host`, не base64.
   **Снапшот** — второй callback того же разреза (`snapshot::SnapshotSink`):
   сервер пишет образ авторитетного документа на текущей версии, и эта версия
   становится точкой компакции. `MockRelay::snapshot()` сначала зовёт sink, потом
   атомарно режет журнал: упавший sink не трогает журнал, а пир за точкой
   пересобирается из документа (`Resync`), а не из обрезанного хвоста. Снапшот не
   двигает head, роли и оставшиеся операции.
6. **Host.** `photocraft:session`/`presence`/`commit` в iframe кабинета —
   после клиентского транспорта и общей оболочки.

## Первый инкремент (отдельный PR #16985, не этот docs-PR)

`crates/collab-adapter`:

- `TileAddr { layer: LayerId, part: Part, coord: TileCoord }` — адрес тайла,
  маска отдельно от пикселей.
- `TileDelta::{Replace, Patch}`; `Patch` несёт только изменённые пиксели
  (`(index, bytes)`), поэтому две кисти в одном тайле не теряют пиксели друг
  друга при наложении на серверный тайл.
- `diff`, `apply`; `tile_image`/`image_fingerprint` — диагностический отпечаток
  тайла, не правило конфликта.
- `UndoLog` (per-actor, undo/redo, лимит шагов, `undo-conflict` по изменённым
  пикселям).
- Тесты: `tests/it/main.rs` — один бинарник, 13 сценариев: два актора в разных
  тайлах и в одном тайле, маска отдельно, redo, конфликт undo, атомарный `apply`
  при отказе позднего тайла, формат в отпечатке, redo после reset-only изменения,
  индекс до умножения, surface metadata в undo.

## Второй инкремент (2026-12-07, `collab/adapter` c9be007e9f)

- Engine-side hook: `EditObserver` + `Session::add_edit_observer` /
  `clear_edit_observers`; `edit_with` отдаёт метку и пару `&Arc<Document>` после
  публикации. `timeline.*` и видео-слои в v1 не наблюдаются — `with_timeline`
  обходит шов; это записано в коде (`timeline_cmds.rs`) и в lib-доке адаптера.
- `props::PropertyDelta`: `Visible`, `Opacity`, `Blend`, `Name`, `Locks`,
  `Order` (список сиблингов родителя, не индекс одного слоя). `diff` добавляет
  их в `ChangeSet::properties`; `apply` идемпотентен (уже после — no-op) и
  отказывает `PropertyConflict`/`Order` при чужой правке; `UndoLog` хранит
  инверсии по полям и отказывает `PropertyConflict`/`OrderConflict`, не трогая
  документ. Смена родителя и добавление/удаление слоя — structural, не `Order`.
- Тесты крейта: 17 сценариев (4 новых: поля, конфликт apply, конфликт undo,
  round-trip/конфликт порядка); отдельный тест движка на пару наблюдателя.
- Гейты не запускались: хост `agents` отклоняет вход. Пункт очереди
  `photocraft-gates-rebase` остаётся.

## Третий инкремент (2026-12-07, `collab/adapter` 371e7df260)

- `structure::StructuralDelta` в `ChangeSet::structure`: `Create` (слой с
  поддеревом, пикселями и маской), `Delete`, `Move` между группами, `Mask`
  (появление/удаление маски или смена `enabled`/`linked`/`density`/`feather`),
  `Smart` (источник, трансформация, фильтры, кэш) и `Content` (смена вида
  содержимого при том же `LayerId`).
- Позиционирование — якорь по id, не индекс: `above` (сиблинг снизу) или дно
  родителя. Индекс ломается, когда другой актор вставил/удалил сиблинга;
  якорь либо жив, либо отказ `Order`. `Create`/`Move` идемпотентны: повторная
  доставка при том же слое и месте — no-op; тот же `LayerId` с другим слоем —
  `Structure`; чужая маска/смарт-объект/содержимое — `PropertyConflict`.
- `LayerId` выдаёт сервер: `LayerIdIssuer::for_replica(replica)` даёт срез
  `[1<<40 + replica·2^32, +2^32)`; существующие слои сохраняют id из файла,
  новые берут id среза, поэтому два клиента не могут выдать один id.
  `note` двигает счётчик за id, пришедшим из журнала после reconnect.
- Пиксели нового слоя едут в `Create`, а не тайлами, и не попадают в
  `resets`; рисование по маске остаётся тайловым `Patch`, структурный `Mask`
  — только про наличие и настройки. `UndoLog` хранит structural-шаги
  (удалённое поддерево и якорь читаются из `before`), проверяет их до первой
  записи и возвращает `Apply(Structure)`/`PropertyConflict` при чужой правке.
- Тесты крейта: 27 сценариев (+10: server-id создание, два среза id, якорь
  удалён, коллизия id, delete/undo поддерева, маска, смарт-объект, move,
  смена вида содержимого, undo создания после чужой правки).

## Четвёртый инкремент (2026-12-07, `collab/adapter` 34482b4458)

- `seam::Session` — шов, на который пишет адаптер: `join(role, since)`,
  `submit(edit, base)`, `receive(since)`, `publish_presence`, `peers`.
  Полезная нагрузка (`seam::Edit`) — свой `ChangeSet`, не команда: механизм B
  (ADR-0001) означает, что реплика получает и применяет авторитетную дельту, а
  не исполняет чужое намерение. `Role` (viewer/editor/owner), `RefusalCode`
  (ReadOnly, NotJoined, Stale, Gone, Conflict, Unsupported, BadRequest,
  NoReplica, Resync, NotOwner), `Presence { layer, cursor }` — v1-подмножество
  до общего контракта presence.
- `relay::MockRelay` — авторитетный документ, счётчик, переживающий сокет,
  журнал, роль на пира, presence latest-wins, выдача replica-номеров при join и
  commit-callback. `Join` теперь несёт документ релея (`document: Some`) при
  входе с нуля и `None` при инкрементальном reconnect — восстановление после
  compaction получает снапшот, а не обрезанный хвост; `MockRelay::compact`
  задаёт точку, за которой журнал не обслуживает.
- `session::DocSession` — одна реплика: применяет только доставленное, пишет
  undo-шаг автора из доставки (`op` = версия), не применяет свою правку
  оптимистично. Пустая дельта не тратит версию. `undo`/`redo` строят инверсию
  методом `UndoLog::{prepare_undo,prepare_redo}` (без применения) и шлют её как
  новую операцию; отказ релея возвращает шаг (`restore_undo`/`restore_redo`).
  После reconnect и полного resync стеки сохраняются: проверка пикселей идёт
  против документа, поэтому чужая правка даёт `Conflict`, а не откат.
- Правило устаревания: тайловый `Patch` сливается попиксельно на релее и
  принимается при любой базе; structural/свойства при `base != head`
  отказываются `Stale` до применения, автор синкается и пересобирает дельту.
- `commit::CommitSink` — callback хоста: релей отдаёт авторитетный `Document` и
  версию, коммит не двигает head и журнал, коммитить может только owner.
  Кодировщик `.pcraft` не может жить в L2 (`format` — L3), поэтому тест
  `photocraft-io` (`crates/io/tests/it/collab_commit.rs`) сериализует документ
  релея через `photocraft_format::save_to_bytes` и читает его обратно:
  round-trip пустой по `diff`, оба пикселя акторов в файле.
- Тесты: крейт 52 (10 новых: доставка, viewer×2, reconnect, undo после
  reconnect, redo, stale-поле, stale-штрих, server-id слоя, commit), плюс
  io-тест `.pcraft`. Гейты не запускались (хост `agents` недоступен), поэтому
  крейт зелёным не считается.

## Пятый инкремент (2026-12-08, `collab/adapter` 9783873ce2)

- `frame` — кадр одного набора тайловых дельт: заголовок `PCDF` (версия,
  объявленная длина) + zstd-кадр (`ruzstd`, Fastest; та же зависимость, что у
  `.pcraft`-тайлов, собирается под wasm32 без C).
- Предел с двух сторон: `DEFAULT_FRAME_LIMIT` 512 КиБ на кадр,
  `encode_batch` режет широкий набор по границам тайлов, а тайл, не влезающий
  один, — `TileTooLarge` без частичной выдачи; `decode` сверяет объявленную
  длину с лимитом до распаковки, ограничивает окно zstd и читает не больше
  объявления.
- Декодер проверяет формат и дефолт, счётчик и строгий порядок индексов,
  длину пикселей и целого тайла до `apply`; +14 conformance-кейсов (round-trip,
  лимит, split, одиночный тайл, усечение, подделка объявленной длины,
  malformed payload).
- `.github` не тронут; `Cargo.lock` дополнен `ruzstd` и связью
  `photocraft-io → collab-adapter`, которая уже была в `crates/io/Cargo.toml`.

## Шестой инкремент (2026-12-08, `collab/adapter` `56ee135ac7`)

- `snapshot` — серверная половина commit-разреза: `SnapshotSink` (кодировщик
  `.pcraft` остаётся в L3), `Snapshot { version, bytes }`, `FailingSnapshot`.
  `MockRelay::{with_snapshot, with_sinks}`; `snapshot()` зовёт sink на
  авторитетном документе и только на успехе делает версию точкой компакции
  (`journal.retain(> version)`, `first_served`), сохраняет `last_snapshot`.
  `last_snapshot`/`snapshot_version` — для метрик и следующего сервера. Это не
  коммит: commit по-прежнему не режет журнал; и не операция: head не двигается.
- `presence` — data-половина транспорта: `PresenceBoard` (одна запись на пира,
  монотонные часы, latest-wins merge, handoff) и `PresenceEntry { peer, role,
  at, clock }`. Релей ставит роль из своих ролей, кэпит историю записей
  (128) и на `presence_since` отдаёт хвост или текущий handoff, если пир отстал
  за кэп. `seam::Session::presence_since`, `RefusalCode::Offline`;
  `DocSession::{presence, presence_updates, publish_presence}` — панель
  участников получает changed-count и не перерисовывается зря.
- `transport::Link` — состояние сокета, которое должен пережить клиент:
  `cut()` заставляет каждый запрос вернуть `Offline` (ничего не ушло и не
  встало в очередь), `reopen(backend)` возвращает ссылку; после `reopen`
  вызывающий делает `join(Some(version))` и пересылает удержанную дельту.
  Реконнект `DocSession` по-прежнему сам решает replay/Resync.
- Тесты: крейт +5 (presence ephemeral/latest-wins/роль релея; упавший снапшот
  не трогает журнал; снапшот компактит и отставший пир пересобирается без
  потери undo; два клиента через `Link` переживают разрыв и пересылку; handoff
  presence после reconnect), `photocraft-io` +1 (снапшот `.pcraft`
  открывается как документ релея, оба пикселя, затем Resync пира за точкой).
  Итого кейсов крейта: 52 + 14 frame + 5 = 71; io — 2 collab-теста.
- Новых зависимостей нет, `Cargo.lock` не менялся, `.github` не тронут.
- Гейты: `cargo fmt --all --check` локально зелёный; сборка/тесты — форк-CI на
  гейт-ветке (origin/main `bb1eebce` + merge голов, `.github` из `fork/main`).

## Седьмой инкремент (2026-12-08, `collab/adapter` `951f60a707`)

- `wire` — конверт одного кадра: запрос с клиентским `id`, ответ с тем же `id`,
  чтобы сокет можно было вести синхронно (native) или из кадрового цикла (wasm).
  Тайлы остаются кадром `frame` (zstd, лимит 512 КиБ на кадр); base64 — текстовая
  обёртка. Поля слоя — `PropertyDelta` рядом с кадрами; `Presence`/`Peer`/`Role`
  и `RefusalCode` получили serde. Декодер не читает больше `MAX_WIRE_TEXT`
  (16 МиБ) до разбора.
- Чего конверт **не несёт**: structural-дельта везёт целый `Layer` (`Create`), а
  join из компактного журнала — `Document`. Обоим нужен общий документный кодекс
  (`craft-crdt`/`craft-libs#160`, L3 в развёртывании), поэтому `WireChanges`
  отказывает structural с `WireError::Unsupported`, а join требует
  `since = Some(version)`. Это граница инкремента: половину изменения нельзя
  применить молча.
- `ws::WireSession` — `seam::Session` поверх блокирующего `Wire`: один запрос,
  один ответ, проверка `id`. `Loopback` — пара в процессе на condition variable
  (байты и корреляция те же, что у сокета). `RelayService` — серверная половина
  одного аутентифицированного соединения поверх `MockRelay`; `MockRelay`
  остаётся той же авторитетной комнатой.
- `ws::native::TcpWebSocket` — RFC 6455 клиент на `std::net::TcpStream`:
  handshake (SHA-1/base64), masked binary frames, ping/pong/close, лимит
  `MAX_WIRE_TEXT` до аллокации. Только `ws://`: TLS терминирует хост кабинета.
- `ws::browser::BrowserSocket` — плоскость данных wasm32: `web-sys`-колбэки
  (`onopen`/`onmessage`/`onclose`) наполняют очередь, кадровый цикл забирает
  исходящие; асинхронный автомат поверх него — клиентский слой (следующий шаг),
  потому что `seam` синхронный и на wasm нет потока для блокировки.
- `panel::ParticipantsPanel` — строки панели из `PresenceBoard`: одна на пира,
  latest-wins, `is_self`, `is_idle`, стабильный порядок; `merge` возвращает число
  изменений, чтобы панель не перерисовывалась зря.
- `DocSession::join_from(doc, …, since)` — путь браузера: обе стороны открыли
  один файл, версия `since` (0 у свежей комнаты) — состояние файла, join везёт
  только хвост. Ответ с документом или `Resync` отвергается.
- Тесты: крейт 82 (74 it + 8 unit; +6 transport: round-trip штриха, отказ
  structural, два клиента через конверт с undo и presence, отказ join без
  версии, панель, wasm-очередь; +8 unit: base64, SHA-1, URL, живой TCP-эхо).
  `Cargo.lock` + serde/serde_json (уже в графе), `.github` не тронут.
- Гейты: локально `cargo test -p photocraft-collab-adapter` 82/82,
  `clippy --all-targets -- -D warnings` чисто, `cargo xtask layers` 31/31 OK,
  `cargo fmt --all --check` чисто. Форк-CI — прогон на гейт-ветке от
  `origin/main`.

## Восьмой инкремент (2026-12-08, `collab/adapter` `89be90f240`)

- `DocSession` разделён на транспортный seam и `session::SessionCore`:
  документ, версия, срез `LayerId`, undo и presence. Блокирующий клиент и
  кадровый цикл применяют доставки одним и тем же `delta::apply`; публичный API
  `DocSession` не изменился.
- `ws::browser::BrowserClient` — автомат над `BrowserSocket`: один запрос в
  полёте, id назначает клиент, ответ с чужим id — `BadRequest`, второй запрос
  ждёт. `on_close` возвращает `RefusalCode::Offline` и различает кадр, который
  цикл ещё не отдал JS (безопасно переслать), и отданный браузеру (мог уйти:
  rejoin и sync, не resend). Очередь исходящих при закрытии сбрасывается.
- `ws::browser_session::BrowserSession` ведёт цепочки join → presence,
  submit → accepted → receive, undo/redo, presence и reconnect. Механизм B,
  роль, incremental join и per-user undo — те же, что у `DocSession`; шаг undo
  возвращается в стек только если запрос доказуемо не покинул цикл. Отказ
  join/хвоста ставит `needs_reload` (документного кодека на этом конверте нет).
- `RelayService::answer` отвечает на один кадр, `serve` — цикл по нему; битый
  кадр получает отказ id 0 и соединение закрывается. Это половина, которой
  кадровый цикл и был лишён.
- `examples/browser_conformance.rs` собирается под `wasm32-unknown-unknown`
  (экспорт `main`). В headless Chromium (Playwright headless shell) модуль был
  загружен, `main()` вернулся нормально за 167 мс: два пира через кадровый цикл,
  сходимость, merge двух штрихов в одном тайле, presence без версии, undo новой
  операцией, оба случая обрыва (до и после передачи кадра JS), rejoin с хвостом.
  Нативно тот же пример и 10 кейсов `tests/it/browser.rs` зелёные.
- Чего прогон не устанавливает: это два пира в одном wasm-инстансе, а не два
  профиля браузера; реальный WebSocket/TLS в нём не участвует (кадры RFC 6455
  закрывает native TCP-эхо), кабинетный хост и два разных профиля — следующий
  шаг. Сервер и релей остаются in-process.
- Тесты: крейт 96 (84 it + 12 unit; +10 браузерных it: сходимость, оба обрыва,
  возврат undo-шага, отказ structural, viewer, чужой id, битый кадр, join
  впереди релея, round-trip конверта; +4 unit у сокета/автомата). Новых
  зависимостей нет, `Cargo.lock` не менялся, `.github` не тронут.
- Локально: `cargo test -p photocraft-collab-adapter` 96/96, `clippy
  --all-targets -- -D warnings` и `fmt --all --check` чисто; wasm-сборка примера
  прошла. Полный гейт — форк-CI `48182306762` на гейт-ветке `fb65daed73`
  (`origin/main` `2cab7a8ca1` + merge `89be90f240`): **success**, Linux
  build/lint/test, gate, web/wasm, git-sources; Windows build/lint и тесты.

## Девятый инкремент (2026-12-09, `collab/adapter` `a60eccfcf4`)

- `ws::host::RelayHost` — кабинетный хост без in-process пары: `TcpListener`,
  один `RelayService` на соединение, пир из target, который кабинет уже
  аутентифицировал (`/session?peer=alice`, ASCII-имя ≤64, иначе close 1008).
  `TcpWebSocket::accept` — серверная половина RFC 6455 (101 +
  `Sec-WebSocket-Accept`, клиентские кадры обязаны быть маскированы, серверные
  нет), `try_clone`/`shutdown`/`close_with` — для reader/writer потоков.
- `ws::web::WebSocketLink` (wasm32): `web-sys::WebSocket`,
  `binaryType=arraybuffer`, колбэки в `WebSocketEvent` (Opened/Message/Closed/
  Failed); кадровый цикл кормит ими `BrowserSession`, `send_frame` проверяет
  `ready_state` и лимит кадра до отправки.
- `BrowserSocket` держит очереди за `Arc<Mutex<_>>`; `SocketHandle` — конец
  колбэков (JS пишет, сессия читает), очередь больше 64 непринятых кадров
  закрывает сокет вместо роста без предела.
- `ws::bridge::BridgedLink` — тот же кадровый цикл на нативном сокете (reader и
  writer потоки), поэтому браузерный профиль проверяется без браузера.
- `examples/relay_host` — хост для страниц; `examples/browser_ws_conformance`
  нативно гоняет два профиля через два сокета (head 2), под wasm32 экспортирует
  `run`. В Chromium два контекста (alice Owner, bob Editor) сошлись на head 2:
  `PASS alice version=2 both pixels crossed` и `PASS bob version=2 red survived
  and green landed`; `verify` хоста — `red=[255,0,0,255] green=[0,255,0,255]`.
- `RelayService::serve` закрывает соединение после отказа на неразбираемый кадр
  (раньше блокировался на следующем чтении); `BrowserClient::poll` превращает
  закрытие транспорта без колбэка в тот же `Offline`, не оставляя запрос в полёте.
- Тесты: 105 (90 it + 15 unit; +6 host: два desktop-клиента через TCP, reconnect
  с хвостом, пир без имени, битый кадр, корреляция id, два browser-профиля через
  `BridgedLink`; +3 unit сокета/хоста).
- Зависимости: `web-sys`/`js-sys`/`wasm-bindgen` под `cfg(target_arch="wasm32")`,
  `wasm-bindgen-futures` — только dev-dep примера; версии из lock, `Cargo.lock`
  +3 ребра. `.github` не тронут.
- Гейты: локально `fmt --check`, `clippy --all-targets -- -D warnings`, 105/105,
  `xtask layers` 31/31 и wasm-check крейта и примера. Форк-CI — **422 `Actions
  has been disabled for this repository`**; пункт `photocraft-fork-ci-actions-
  disabled` в очереди с 2026-12-09, обход — локальный прогон и гейт-ветка.
- Что не установлено: TLS (терминирует кабинет), идентичность подписью (в v1
  пир из target), 100+ МП, PSD после мержа.

## Девятый инкремент в truth (2026-12-11, `collab/integration` `9a2232bb33`)

- `a60eccfcf4` втянут в truth `0428448aa1` merge-коммитом `099596ceb6`
  (FF невозможен: truth ушёл на 8028 коммитов, конфликтов нет). `.github`
  закреплён на `fork/main` коммитом `bd94881774`: merge нёс
  `nightly-signing-policy.json` из `origin/main`, файл возвращён к копии форка;
  `git diff fork/main -- .github` пуст.
- Дрейф `origin/main` `d67f2883df` (+3 коммита: macOS nightly packaging,
  Freeform Pen) сведён в `9a2232bb33` без конфликтов.
- Гейт на `agents` (head `9a2232bb33`): `fmt --all --check` чисто;
  `xtask layers` 30 крейтов без нарушений; `clippy -p collab-adapter -p
  engine-core -p io --all-targets -- -D warnings` чисто (одно cargo-
  предупреждение `unused_dependencies` про `semver` не escalates); адаптер
  105/105 (15 unit + 90 it); engine-core 4696 + 4695; io 790 unit + 662 it.
  Параллельный `cargo test` даёт 2 падения `native_psd_text_dependency_*`
  (изоляция общего text-engine мьютекса); последовательно 662/662, nextest в
  CI — отдельные процессы.
- wasm: `xtask wasm` 22 крейта + `io --features heif`; `browser_conformance` и
  `browser_ws_conformance` собираются под wasm32 (`relay_host` нативный by
  design).
- Truth запушен в форк: `fork/collab/integration` `0428448aa1 → 9a2232bb33`,
  read-back `ls-remote` совпал. Форк-CI 422 — пункт
  `photocraft-fork-ci-actions-disabled`; прогон вспомогательный (house rule 33).

## Десятый инкремент (2026-12-12, `collab/web-wiring` `492b5c1d5d`, truth `97c51fee76`)

- `apps/photocraft-web`: feature `collab` включает optional
  `photocraft-collab-adapter` (path) и его wasm-половину; без флага страница —
  прежний single-user редактор, optional-зависимость не компилируется.
- `collab.rs`: `SessionQuery::parse` читает `?host=parent&room=&author=`
  (плюс `relay=`/`ws=`, `role=viewer`), `relay_url` даёт
  `wss://<host>/collab/<room>/session?peer=…` или явную базу; автор
  превращается в relay-safe peer (ASCII, ≤64, короткий хеш) и стабильный
  `Actor`. `?room=` без флага — лог и обычный single-user запуск.
- `Lane`: `WebSocketLink` + `BrowserSession` поверх открытого документа;
  `Session::add_edit_observer` → `diff` → ограниченная очередь (64), доставки
  показываются только при пустой очереди (несent локальная правка не теряется),
  применение — `Session::edit("collab.remote")` с подавлением observer'а;
  presence по активному слою, `ParticipantsPanel`; reconnect (3 попытки),
  `Offline`/`Stale`/`Resync` различаются; строка статуса и участники — в
  верхней полосе страницы, над панелью предупреждений о пресетах.
- Конформанс: `examples/browser_ws_conformance` (native — два профиля через
  `BridgedLink`) дополнительно проверяет presence-панель: alice видна в
  панели bob, self-row на месте; `PASS two browser profiles over one WebSocket
  room: head=2`. wasm32-половина (`run`, два контекста Chromium) не менялась.
- Границы: per-user undo адаптера не на клавише — обычный undo движка идёт
  edit-ом и уходит операцией; endpoint кабинета (`/collab/<room>/session`) —
  наш контракт до появления `wsUrl`/`token` в host-bridge §6; TLS и подпись
  идентичности остаются на стороне кабинета.
- Гейты (`agents`, 2026-12-12, head `492b5c1d5d`): `cargo xtask ci` — fmt,
  egui-fork, clippy, layers, panel-commands, test-binaries, script-hosts,
  scorecard зелёные; `test` падает только в файлах, побайтно равных
  `origin/main` (`/tmp` хоста 94%, каталоги `/home/markin/craft-i18n` новее
  пина, `mcp_wait`-память). Изолированно: web 31/31, адаптер 105/105,
  `xtask wasm` 22 крейта + heif, `check --features collab` wasm32 ok, пример
  `PASS … head=2`. Форк-CI — 422 (пункт в очереди).

## Тринадцатый инкремент (2026-12-12, `collab/increment13-codec` `0dd72546d0`)

- `codec::DocumentCodec` — тот же host-контракт, что `CommitSink`/`SnapshotSink`:
  адаптер объявляет `encode_document`/`decode_document` и
  `encode_structure`/`decode_structure`, сервер реализует их там, где есть
  `photocraft-format` (L3). `NoCodec` — по умолчанию: прежний
  `WireError::Unsupported` для structural и join-from-document сохраняется,
  половина изменения не применяется молча.
- `WireChanges.structure` — по одному base64-payload на structural шаг;
  `ServerMsg::Joined.document` — образ авторитетного документа. `WireSession`,
  `RelayService`, `RelayHost` (`bind_with`) и `BrowserSession` (`with_codec`)
  принимают кодек; без кодека join без версии отвергается до записи роли и
  выдачи replica, как раньше.
- Браузерный join, ответ которого несёт документ, принимает его как resync
  (`core.adopt`), а не ставит `needs_reload`. Инкрементальный join с хвостом
  не изменился.
- Reference-кодек на `photocraft-format` — `crates/io/tests/it/collab_codec.rs`:
  созданный слой с пикселями проходит `.pcraft` + wire и применяется тем же
  изменением; join из документа через конверт даёт тот же документ у пира.
  Кодек восстанавливает id слоёв после загрузки (`reserve_ids_through` ремапит
  id, далёкие от процессного счётчика), иначе structural-дельта адресовала бы
  другой слой; это требование к любой реализации, не только к тестовой.
- Тесты: крейт 111 (95 it + 16 unit; +5 codec-it, +1 unit), `photocraft-io`
  3 collab_codec-кейса. `Cargo.lock` не менялся, `.github` не тронут.
- Гейт — см. STATUS 5.33.

## Четырнадцатый инкремент (2026-12-12, `collab/increment14-commit` `5b8141aa7f`)

- `BrowserSession::commit` — owner-replica кодирует документ, который принял join,
  тем же `DocumentCodec`, одним проходом (`CommittedDocument { version,
  bytes }`); commit не двигает версию и журнал. Роль `owner` приходит из query
  (`role=owner`); редактор получает `NotOwner`. Отказ кодека — `Unsupported`, и,
  в отличие от join, `needs_reload` не ставится: файл остаётся открытым.
- Host-bridge §6: `photocraft:commit` `{id?}` от кабинета, `photocraft:committed`
  `{id?, version, bytes}` (base64 `.pcraft`) и `photocraft:failed` `{id?, error}`
  на отказ. `CommandQueue` принимает команды из `message` same-origin родителя;
  `Lane` ждёт, пока очередь локальных правок пуста и replica idle, чтобы коммит
  содержал отправленный штрих. `role=owner` добавлен в `SessionQuery`.
- Reference-кодек стал production: `photocraft_io::collab_codec::FormatCodec`
  (был `crates/io/tests/it/collab_codec.rs`); `photocraft-io` зависит от
  адаптера обычной зависимостью. `crates/io` collab_codec-кейсы используют его.
- Open/save — на `craft::web_host`: хост-страница `?host=parent` присылает
  `open`, байты идут в тот же inbox, что и drop (`FileData`/`Blob`, лимит
  512 МиБ); save постится `Host::post_save`, а не скачивается. Без хоста
  поведение single-user не меняется.
- Тесты: адаптер 114 (98 it + 16 unit; +3 commit-it), web 44 (+5
  command/committed/failed), io collab_codec 3/3. clippy `-D warnings`
  (adapter, io, web), wasm32 `check -p photocraft-web` с `--features collab` и
  без — чисто. `.github` не тронут; `Cargo.lock` + `craft-web-host`.
- Гейт — см. STATUS 5.34; truth `2ffdc116f7` (+ merge `origin/main`
  `44f5906913`).

## Пятнадцатый инкремент (2026-12-12, `collab/increment15-commit` `922076fdcb`)

- `wire`: `ClientMsg::Commit { id }` / `ServerMsg::Committed { id, version,
  bytes }`; `WireSession::commit` возвращает `CommitReceipt`, `RelayService`
  зовёт `MockClient::commit`, роль по-прежнему проверяет релей. Документ и
  его байты по проводу не едут: ответ — квитанция, документ сериализует
  серверный `CommitSink`.
- `browser_session`: `Request::Commit`, `Flight::Committing`,
  `BrowserSession::request_commit` и `BrowserEvent::Committed`; отказ
  `Unsupported` — сигнал fallback, `needs_reload` не ставится. `commit()`
  остаётся локальным путём владельца (кодек).
- Host-bridge §6: `photocraft:committed` `{id?, version, bytes:<размер>}` —
  квитанция без base64. Fallback-байты идут общим save-сообщением
  `craft::web_host` (`Host::post_save`, transferred `ArrayBuffer`, тот же `id`);
  `SaveSink` — тестируемый шов, `HostSave` — wasm-реализация. `Lane` сначала
  спрашивает сервер, локальный кодек — только при `Unsupported`; ошибка
  отвечается `photocraft:failed`, файл остаётся открытым.
- Тесты: адаптер 118 (102 it + 16 unit; wire-commit, browser-commit, no-sink
  refusal, lagging owner), web 44 (квитанция + save-шов). fmt/clippy/layers и
  wasm32 check чисты; `Cargo.lock` и `.github` не менялись.

## Восемнадцатый инкремент (2026-12-13, `collab/prod-commit-sink` `ae46e7abf8`)

- `photocraft_io::collab_commit` — production-`CommitSink` кабинетного хоста:
  `PcraftCommitSink` (`.pcraft` через `photocraft-format`), `PsdCommitSink`
  (писатель этого крейта), общий `CommitFile` (хост забирает байты после
  commit) и `relay_with_commit(doc, CommitFormat)` — релей с настоящим sink
  вместо `Unsupported`. `FailingSink` остаётся refusal-путём тестов; контракт
  адаптера не менялся.
- Копии sink'ов убраны из `tests/it/collab_commit.rs` и `tests/it/big_psd.rs`;
  новый `tests/it/collab_host.rs` коммитит комнату с raster- и text-слоем и
  переоткрывает байты io-reader'ом: те же слои, id (`.pcraft`), текст и
  пиксели обоих авторов, для `.pcraft` ещё пустой diff с авторитетным
  документом. `examples/collab_host.rs` — `RelayHost` с production sink.
- Что осталось на стороне кабинета: TLS, подпись идентичности и постоянное
  хранилище за `CommitFile`.

## Девятнадцатый инкремент (2026-12-13, `collab/cabinet-side` `c77e1e8974`)

- `crates/io/src/collab_cabinet.rs` (L4, `cfg(not(target_arch = "wasm32"))`) —
  три вещи кабинета вокруг адаптера; контракт адаптера и провод не менялись.
- `CommitStore`: `commit.bin` плюс манифест `commit.json` (формат, версия,
  размер, BLAKE3). Оба пишутся через synced `.tmp` и rename, манифест
  последним, поэтому стор, в котором процесс умер посередине, `latest`
  отвергает (`Corrupt`) вместо того, чтобы отдать файл с чужой версией; размер
  и digest сверяются до выдачи. `drain(format, version, file)` забирает
  ожидающий файл из `CommitFile` под версией из `CommitReceipt` — релей после
  рестарта отдаёт последний коммит.
- `CabinetKey` — подпись идентичности участника: тикет `peer.expiry.mac`,
  keyed BLAKE3 по `room`, `peer` и `expiry`; `identity_of_target` отвечает
  `Unsigned` на голый `?peer=`, `Forgery` на другую комнату, другой ключ,
  правку имени или срока, `Expired` по часам. Ключ redacted в `Debug`, в
  ошибках и в URL его нет; имя проверяется тем же узким правилом, что у
  `RelayHost`.
- `TlsFront` — TLS-листенер перед плоским сокетом релея: сертификат и ключ
  читаются один раз на старте (плохая пара — отказ старта, не первого
  клиента), rustls (`ring`, уже в графе зависимостей) терминирует соединение,
  тикет проверяется, и релею уходит head только с `?peer=<verified>`; голое
  имя, чужой и истёкший тикет получают `403` и до релея не доходят. После head
  дверь — байтовая труба; одна TLS-половина обслуживает оба направления через
  короткий read-таймаут с `yield` (rustls переживает повтор чтения).
- `crates/io/examples/collab_host.rs`: `--store DIR` — commit ложится на диск,
  рестарт печатает версию, размер и digest найденного файла.
- Зависимости: `rustls` и `serde` названы в `photocraft-io` (новых крейтов в
  графе нет — rustls/ring уже приходят через другие крейты); `Cargo.lock` заодно
  довёл `craft-web-host` до пина craft-libs.
- Тесты `crates/io/tests/it/collab_cabinet.rs`: рестарт отдаёт те же байты и они
  открываются как `.pcraft` комнаты (слой и имя); повреждённый файл, манифест
  без файла и нечитаемый манифест — `Corrupt`; идентичность — только
  подписанный этой комнатой тикет; дверь отдаёт подписанную идентичность живому
  релею и отвечает `403` голому имени и истёкшему тикету, мимо релея.

## Двадцатый инкремент (2026-12-13, `collab/server-listener`, truth `3f932cacf0`)

- `crates/collab-server` (L5; зарегистрирован в `xtask/src/layers.rs`): один
  TCP-listener = одна комната поверх `RelayService`; `wire::ClientMsg`/
  `ServerMsg` не менялись. Крейт пуст на wasm32
  (`#![cfg(not(target_arch = "wasm32"))]`) — сервер в браузере не существует.
- Дверь: `TcpWebSocket::read_handshake` читает head без ответа,
  `accept_head` завершает upgrade уже прочитанного head (так хост отвечает
  plain-HTTP до апгрейда). `door` маршрутизирует `/healthz`, `/metrics` и
  upgrade; всё остальное — `404`.
- Тикет кабинета (`CabinetKey::identity_of_target`, формат `peer.expiry.mac` из
  `photocraft_io::collab_cabinet`) проверяется **до** upgrade: голый `?peer=`,
  просроченный и чужой тикет получают `403` до `101`; ответ — фиксированная
  фраза, target и тикет в тело не попадают (`Malformed` печатает префикс
  тикета, поэтому его `Display` не используется). Пир берётся из тикета.
- `/healthz` (`{"status":"ok","connections":N}`) и `/metrics`
  (Prometheus: live/accepted, refusals по причинам, frames по направлениям)
  отвечают до upgrade и без тикета; пробы не занимают слот, поэтому полная
  комната остаётся наблюдаемой.
- `Limits`: `max_connections` (слот резервируется на upgrade; сверх —
  `503`), `max_frame_bytes` (`TcpWebSocket::set_frame_limit`, проверка до
  аллокации; сверх — закрытие и `refused_frame`) и `head_timeout` (только на
  чтение head; на upgrade снимается, иначе молчащий пир резался бы через 5 с).
- Сервер ничего не печатает: ни документа, ни тикета, ни имени пира. Метрики
  тоже не несут имён.
- Тесты `crates/collab-server/tests/it/main.rs` (6) + 2 unit: два клиента
  сходятся через сокет; голый/просроченный/чужой тикет отвергнут до upgrade без
  эха; пробы без тикета; лимит соединений отказывает `503`, а держатель слота
  продолжает писать; кадр сверх лимита закрывает соединение; молчащий пир
  переживает head-timeout.

## Что осталось до Phase 1 (по возрастанию цены)

| шаг | где |
|---|---|
| production-`CommitSink` (5.41) и сторона кабинета — TLS, подпись идентичности, хранилище коммитов (5.42) | кабинет |
| 100+ МП PSD round-trip после мержа; замеры `Patch`/`clone`/`compose`/digest сделаны (STATUS 5.22) | тесты/клиент |
| Замена локального `seam` общим контрактом `craft-crdt`/`craft-libs` | контракты |

## Гейты

- `cargo test -p photocraft-collab-adapter`
- `cargo test -p photocraft-io --test it collab_codec collab_commit collab_host collab_cabinet`
- `cargo clippy -p photocraft-collab-adapter --all-targets -- -D warnings`
- `cargo xtask layers`
- для затронутого движка (если понадобится) — `cargo test -p photocraft-engine`

- Форк-CI: ветка `gate/rfc0020-adapter` теперь `668b355109`
  (`origin/main` `2cab7a8ca1` + merge `89be90f240` + merge `a60eccfcf4`,
  `.github` закреплён на `fork/main`). Диспатч `ci.yml` 2026-12-09 вернул
  **HTTP 422 `Actions has been disabled for this repository`** — платформа, не
  workflow-scope: пункт `photocraft-fork-ci-actions-disabled` в очереди, условие
  снятия — включённые Actions в `copoka/photocraft`. Прогон `48182306762` на
  `fb65daed73` (без девятого инкремента) — **success**: Linux build/lint/test +
  gate, web/wasm, git-sources; Windows build/lint и test.
- Локальный прогон — вспомогательный, не замена CI: `cc` в системе нет,
  сборка идёт через подставной линкер и распакованный gcc-root
  (`/tmp/opencode/fakecc`, `/tmp/opencode/gccroot`). На `a60eccfcf4`:
  `cargo test -p photocraft-collab-adapter` 105/105 (90 it + 15 unit),
  `clippy --all-targets -- -D warnings` и `fmt --check` чисто,
  `cargo check --target wasm32-unknown-unknown` крейта и сборка примера,
  `cargo xtask layers` 31/31.

`../scripts/remote-build.sh` — когда агентский хост снова доступен.
