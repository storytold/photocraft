# PhotoCraft adapter to RFC-0020 — plan and first increment

- Дата: 2026-11-25
- Ветка: `collab/adapter` (от `origin/main` 13520900d)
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
   `pub(crate)`, поэтому адаптер не может подписаться на него снаружи: нужен
   engine-side observation hook (см. таблицу), который отдаёт наружу пару
   `before`/`after` (в `edit_with` `before` уже склонирован, `after` — результат)
   без раскрытия всей сессии. По этой паре классификация операции
   (`command`/`primitive`/`structural`), дельта и undo-запись видят и прямые
   правки, и завершение задачи.
   Мимо шва идут:
   - undo/redo собственной истории (`session/history.rs`) — в сессии глобальный
     undo клиента не используется, откат даёт журнал адаптера;
   - перестройка текстовых кэшей (`session/layers.rs`) — производные кэши в
     дельту не входят;
   - `timeline.*`: `with_timeline` (`cmd/timeline_cmds.rs:31-45`) сохраняет и
     синхронизирует видео-кадры и заменяет документ напрямую. В v1 таймлайн и
     видео-слои **исключены** из совместного редактирования (адаптер несёт
     пиксели и маски); при их подключении понадобится отдельный шов, а не
     расширение `edit_with`.
   Порядок, дедуп `opId`, lease и роль — у сервера.
2. **Deltas.** `diff(&Document, &Document) -> ChangeSet`: пиксели и маски —
   `TileDelta::Patch` (разреженные пиксели + их новые байты), целый тайл —
   `TileDelta::Replace` (новый тайл, смена формата). `each_changed_tile`
   (`crates/engine-core/src/damage.rs:11`) остаётся в движке внутренним; его
   правило (сравнение указателей COW-тайлов, без чтения пикселей) адаптер
   повторяет для `Surface`, потому что ему нужны не только координаты, но и
   сами изменённые пиксели. Производные кэши (`text/shape/smart/fill`) в дельту
   не входят.
3. **Undo.** `UndoLog` на актора: шаг хранит before/after-образы затронутых
   тайлов и список реально изменённых пикселей. Undo сверяет только эти
   пиксели — правки других пикселей того же тайла не конфликтуют, — строит
   обратную дельту и применяет её как новую операцию; если другой актор изменил
   хотя бы один пиксель шага, отказ `undo-conflict` (retryable:false). Формат и
   default каждой затронутой поверхности сверяются в том же проходе до записи
   любого тайла. Для свойств слоя (`visible`, `opacity`, `blend`, `name`, `locks`,
   порядок) инверсия сверяет текущее значение с тем, что оставил шаг, и при
   расхождении отказывает по этому свойству — иначе она перезапишет чужую
   правку того же свойства. `crates/ops` не трогаем.
4. **Presence.** Курсор, выделение, активный слой, вьюпорт — отдельный кадр,
   не журналируется; в первый инкремент не входит (нет транспорта).
5. **Commit.** `Headless::save` на сервере; адаптер отдаёт авторитетный
   `Document`, не байты файла. Первый инкремент не коммитит.
6. **Host.** `photocraft:session`/`presence`/`commit` в iframe кабинета —
   после клиентского транспорта и общей оболочки.

## Первый инкремент (этот проход)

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

## Что осталось до Phase 1 (по возрастанию цены)

| шаг | где |
|---|---|
| Свойства слоя как дельта (`visible`, `opacity`, `blend`, `name`, `locks`, порядок) и обратные операции | адаптер |
| `Structural`-конверт: создание/удаление слоя, маска, смарт-объект; выдача `LayerId` сервером | адаптер + сервер |
| Сжатие `Patch` (zstd) и лимит кадра | адаптер (wire — общий слой) |
| Engine-side observation hook: публичный observer/callback на шве `edit_with`, отдающий пару `before`/`after` (или готовую дельту) адаптеру; `pub(crate)` наружу не открываем | движок + адаптер |
| Seam-трейт Session и mock-relay, как в `wordcraft-collab-adapter` | адаптер |
| Снапшот `.pcraft` из авторитетного документа, commit-callback | сервер + `Headless` |
| Транспорт WebSocket (native + wasm), presence, панель участников | клиент |
| Conformance «два браузера», 100+ МП, PSD round-trip после мержа | тесты |

## Гейты

- `cargo test -p photocraft-collab-adapter`
- `cargo clippy -p photocraft-collab-adapter --all-targets -- -D warnings`
- `cargo xtask layers`
- для затронутого движка (если понадобится) — `cargo test -p photocraft-engine`

Все запускаются на хосте `agents` через `../scripts/remote-build.sh`.
