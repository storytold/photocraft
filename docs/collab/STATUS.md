# PhotoCraft — состояние проекта

Раздел 5 — хронология (новое сверху). Один датированный раздел на проход, ≤30 строк.

## 5.44 — 2026-12-13 — инкремент 20: кабинетный листенер — тикет до upgrade, health/metrics, лимиты

- `crates/collab-server` (L5, `xtask/src/layers.rs`; `#![cfg(not(target_arch =
  "wasm32"))]`): один TCP-listener = одна комната поверх `RelayService`;
  `wire::ClientMsg/ServerMsg` не менялись. `Server::bind/bind_with`, `Config`
  (комната), `Limits`, `Metrics`.
- Тикет кабинета (`CabinetKey::identity_of_target`, формат `peer.expiry.mac`)
  проверяется **до** upgrade: голый `?peer=`, просроченный и чужой — `403` до
  `101`, тело — фиксированная фраза (target и тикет не эхо; `Malformed`'s
  `Display` не используется — он печатает префикс тикета); пир — из тикета.
- `/healthz` и `/metrics` (Prometheus: live/accepted, refusals по причинам,
  frames) отвечают до upgrade и без тикета; пробы не занимают слот, поэтому
  полная комната остаётся наблюдаемой.
- `Limits`: соединения (слот резервируется на upgrade; сверх — `503`), кадр
  (`TcpWebSocket::set_frame_limit`, проверка до аллокации; сверх — закрытие и
  `refused_frame`) и `head_timeout` (только на чтение head; на upgrade
  снимается, иначе молчащий пир резался бы). `TcpWebSocket` получил
  `read_handshake`/`accept_head`. Сервер ничего не логирует.
- Тесты: 8 (2 unit + 6 it) — сходимость двух клиентов через сокет; голый/
  просроченный/чужой тикет отвергнут до upgrade без эха; пробы без тикета;
  лимит соединений отказывает `503`, а держатель слота пишет; оверсайз-кадр
  закрывает соединение; молчащий пир переживает head-timeout.
- Гейт `agents` (head `3f932cacf0`, `cargo xtask ci`, umask 022,
  `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`, шрифты и i18n по пину
  `e56d2624`): lint-шаги (fmt, egui-fork, clippy, layers, panel-commands,
  test-binaries, script-hosts, scorecard) зелёные; nextest **23381 run: 23380
  passed, 1 failed, 92 skipped** — единственный red `photocraft-automation::it
  mcp_wait` (`not enough working memory`; файл побайтно `origin/main` → память
  хоста), крейт листенера 8/8. `wasm` шаг гейта не запускался (стоп на
  падении `test`); отдельно `cargo xtask wasm` — 23 крейта + `io --features
  heif` ok; `i18n`-отчёт не запускался (пользовательских строк инкремент не
  добавляет).
- Truth `collab/integration` `3f932cacf0`; `fork/collab/integration-main-candidate`
  FF туда же; `.github` побайтно `fork/main`, пин craft-libs не тронут;
  #16984/#16985 MERGEABLE.

## 5.43 — 2026-12-13 — inc19 гейт перезамер: пин i18n `e56d2624` снимает 15 red, остаётся 1 `mcp_wait`

- Truth `collab/integration` `c77e1e8974` (inc19, кабинет); код, контракт
  адаптера, пин `craft-libs` и `.github` (побайтно `fork/main`) не тронуты.
  `cargo xtask ci` на `agents`, umask 022, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR=/home/markin/craft-fonts` (`b076417`),
  `CRAFT_I18N_DIR=/home/markin/build/i18n-e56d2624` (пин `craft-i18n.rev`
  `e56d2624`; каталог по приложению — chair `gate/env` 05:32Z).
- Lint-шаги (fmt, egui-fork, clippy, layers, panel-commands, test-binaries,
  script-hosts, scorecard) зелёные; шаги после `test` (panic_hunt, doctest,
  wasm, i18n-отчёт) не запускались — гейт останавливается на первом падении.
- Workspace: nextest **23373 run: 23372 passed, 1 failed, 92 skipped**
  (1455 с). Единственный red — `photocraft-automation::it mcp_wait::…`:
  `not enough working memory for this operation`; файл побайтно равен
  `origin/main`, а изолированно `mcp_wait` проходит **11/11** (5.6 с) →
  нагрузка/память хоста, не код.
- Прежние 16 red (§5.42): 15 в `photocraft-ui-egui` (i18n/palette/file_open/
  text-direction/display_names) давал общий каталог `craft-i18n` новее пина —
  с пином `e56d2624` они исчезли (включая `text-direction`); остался 1
  `mcp_wait` (память).
- Отдельно: адаптер **119/119** (0 skipped), io collab **11/11** (1479
  skipped) — код комнаты и кабинета зелёный на том же head.
- Дальше: общий контракт `craft-crdt`/`craft-libs#160` в пин (Next session §1);
  `mcp_wait` — среда, не переписывать.

## 5.42 — 2026-12-13 — кабинет: TLS-дверь, подписанная идентичность, коммиты на диске

- `crates/io/src/collab_cabinet.rs` (L4, `cfg(not(target_arch = "wasm32"))`) —
  три вещи кабинета вокруг адаптера; контракт адаптера и провод не менялись.
- `CommitStore`: `commit.bin` + `commit.json` (формат, версия, размер, BLAKE3),
  запись через synced `.tmp` и rename, манифест последним — недописанный стор
  `latest` отвергает, а не отдаёт файл с чужой версией; размер и digest
  сверяются до выдачи. `drain(format, version, file)` забирает ожидающий файл
  из `CommitFile` под версией из `CommitReceipt` — рестарт отдаёт последний
  коммит.
- `CabinetKey`: тикет `peer.expiry.mac` (keyed BLAKE3 по room/peer/expiry);
  `identity_of_target` — `Unsigned` на голый `?peer=`, `Forgery` на другую
  комнату/ключ/правку, `Expired` по часам; ключ redacted в `Debug`, в ошибках и
  URL его нет. `TlsFront`: сертификат и ключ читаются на старте (плохая пара —
  отказ старта), rustls (`ring`, уже в графе) терминирует TLS, релею уходит
  head только с `?peer=<verified>`; голое имя и истёкший тикет — `403` мимо
  релея.
- `examples/collab_host.rs --store DIR` (рестарт печатает версию и размер); депы `rustls`/`serde`
  названы в io (граф не меняется), `Cargo.lock` довёл `craft-web-host` до пина.
- Тесты `tests/it/collab_cabinet.rs` (4): рестарт отдаёт те же байты, и они
  открываются как `.pcraft` комнаты; повреждённый файл, манифест без файла и
  нечитаемый манифест — `Corrupt`; идентичность — только подписанный этой
  комнатой тикет; дверь отдаёт подписанную идентичность релею, голому имени и
  истёкшему тикету — `403`. Изолированно: io it collab 11/11, clippy io
  `--all-targets -D warnings`, fmt, wasm32 check io, `xtask layers` 30/30.
- Гейт `agents` (head `c77e1e8974`, `cargo xtask ci`, umask 022, шрифты и i18n с хоста, `-j 4`):
  lint-шаги зелёные; nextest **23373 run: 23357 passed, 16 failed, 92 skipped** —
  15 в `photocraft-ui-egui` (i18n/palette/file_open/text-direction/display_names:
  craft-i18n новее пина, шрифты хоста) и 1 `mcp_wait` (память); io и адаптер зелёные.
- Дальше: общий контракт `craft-crdt`/`craft-libs#160` в пин; развёртывание кабинета (сертификат, ключ, стор) — у деплоя.

## 5.41 — 2026-12-13 — production CommitSink: комната коммитит в `.pcraft` и PSD через io

- `crates/io/src/collab_commit.rs` (L4): `PcraftCommitSink` (`photocraft-format`),
  `PsdCommitSink` (писатель этого крейта), общий `CommitFile` (хост забирает
  байты после commit) и `relay_with_commit(doc, CommitFormat)` — точка commit
  кабинетного хоста с настоящим sink вместо релея без callback (`Unsupported`).
  Контракт адаптера не менялся, `FailingSink` остаётся refusal-путём тестов.
- Копии sink'ов убраны из `tests/it/collab_commit.rs` (`.pcraft`) и
  `tests/it/big_psd.rs` (PSD): оба кейса идут через production-структуры;
  `commit_ms` в замере PSD остаётся на вызове owner'а, `spent` sink'а убран.
- Новый `tests/it/collab_host.rs`: комната с raster- и text-слоем (`Shared
  canvas`), два автора красят по 8×8, owner коммитит; байты открываются
  io-reader'ом с теми же слоями, id (для `.pcraft`), текстом и пикселями обоих
  авторов — отдельно `.pcraft` (diff с авторитетным документом пуст) и PSD.
- `crates/io/examples/collab_host.rs`: `RelayHost` с production sink, stdin
  `commit` пишет файл в `--out`; прежде такой хост отвечал `Unsupported`.
- Гейт `agents` (head `ae46e7abf8`, umask 022, `CRAFT_FONTS_DIR`/
  `CRAFT_I18N_DIR`): линт-шаги `cargo xtask ci` зелёные (fmt, egui-fork,
  clippy, layers, panel-commands, test-binaries, script-hosts, scorecard);
  изолированно io it collab 4/4, adapter 119/119 (16 unit + 103 it) и clippy
  `-p photocraft-io --all-targets -- -D warnings` чисто. nextest **15724: 15708 passed, 16 failed,
  89 skipped** — все падения в файлах, побайтно равных `origin/main`: 15 в
  `photocraft-ui-egui` (i18n/palette/file_open/text-direction/display_names —
  craft-i18n и шрифты хоста) и 1 `mcp_wait` (память). Первый прогон упал на
  диске хоста (100%, rustc ICE `No space left`), не на коде; после снятия
  `target/debug/incremental` (33 ГБ) прогон повторён с `CARGO_INCREMENTAL=0`.
- Дальше: TLS/подпись кабинета на хосте (сторона кабинета), затем общий
  контракт `craft-crdt`/`craft-libs#160` в пин.

## 5.40 — 2026-12-13 — truth догнан FF в форк-кандидат; 400 МП и PSD перепрогнаны

- `fork/collab/integration-main-candidate` стоял на `1b9767f0e8`, truth — на
  `02843fbe0c`. Вытолкнуто FF `1b9767f0e8..02843fbe0c` ключом форка; диапазон —
  2 коммита, 4 файла (`crates/collab-adapter/tests/it/big_doc.rs`, `main.rs`,
  `crates/io/tests/it/big_psd.rs`, `main.rs`), `.github/workflows` не трогает,
  поэтому scope `workflow` не нужен. `fork/collab/integration` уже был на той
  же голове.
- Перепрогон на `agents` (head `02843fbe0c`, `-j 4`, umask 022,
  `CRAFT_FONTS_DIR`/`CRAFT_I18N_DIR`, profile test):
  `CRAFT_BIG_DOC=1 cargo test -p photocraft-collab-adapter --test it big_doc` —
  1 passed (102 filtered): `side=10000 layers=4 megapixels=400 strokes=14
  join_ms=0.49 apply_ms=19.14 undo_ms=1.90 replay_ms=0.06 late_join_ms=0.34
  snapshot_ms=45.66 max_frame_bytes=123 snapshot_bytes=92538 peak_rss_mib=19.4`.
  `CRAFT_BIG_PSD=1 cargo test -p photocraft-io --test it big_psd` — 1 passed
  (681 filtered): `source_bytes=6402340 export_ms=1614.07 import_ms=12.53
  join_ms=0.27 apply_ms=3.47 commit_ms=3682.40 psd_bytes=10901282
  reopen_ms=1824.79 render_digest_ms=4820.07 peak_rss_mib=962.8`.
- Числа 400 МП в хронологии — 5.38 (артефакт
  `.craft/artifacts/20261212/photocraft-big-doc-20261212.md`), PSD 100+ МП —
  5.39 (`.craft/artifacts/20261212/photocraft-psd-roundtrip-100mp-20261212.md`);
  повтор совпадает по порядку величин.
- PR: #16984 (docs) получает этот раздел новым коммитом; #16985 (адаптер,
  `453d2c57b0`) не несёт `big_doc.rs`/`codec.rs` — его код не тронут, PR
  остаётся «под клик». `origin/main` без дрейфа (`0` коммитов позади).
- Дальше: production-`CommitSink` в кабинетном хосте (TLS/подпись — сторона
  кабинета); затем замена локального codec/seam контрактом `craft-crdt`/
  `craft-libs#160`, когда он войдёт в пин.

## 5.39 — 2026-12-13 — PSD round-trip 100+ МП: открыть, править вдвоём, commit, переоткрыть

- `crates/io/tests/it/big_psd.rs` (+`main.rs`): TASK «Тесты» Round-trip PSD,
  env-gate `CRAFT_BIG_PSD=1` (без переменной — skip, не `#[ignore]`). Кейс в
  `photocraft-io` (L4), не в адаптере: PSD reader/writer — L4, а `cargo xtask
  layers` не пускает L2 dev-depend на L4; комната, реплики и commit-seam —
  код адаптера.
- Сценарий: 10 000² × 3 слоя пишутся writer'ом (source PSD) и открываются в
  документ комнаты; `MockRelay` с `CommitSink` на `export(..., .psd)`; owner и
  editor дают по два штриха (две пары в одном тайле); owner коммитит; байты
  PSD парсятся и сериализуются `PsdFile::{from_bytes,to_bytes}` побайтно;
  `import` переоткрывает, `assert_docs_eq` сверяет слои и пиксели, а
  render-digest по тайлам RGBA8 — картинку.
- Замер (agents, test profile, 2026-12-13T00:03Z): source PSD 6 402 340 B,
  export 1 639 мс; import 13.5 мс, join 0.33 мс, 4 штриха apply 3.5 мс;
  commit-export 3 557 мс → PSD 10 901 282 B; reopen 1 636 мс; render digest
  4 166 мс (5 тайлов); peak RSS 984 МиБ (baseline 9.3). Commit-PSD больше
  source: в него входят сохранённые psd-блоки исходного файла и merged image.
- Гейт: `cargo xtask ci` на agents (umask 022, jobs 4) — lint-шаги зелёные;
  nextest **23343/23367**, 24 падения, 92 skipped — только host/env в файлах,
  побайтно равных `origin/main` (8 `camera_raw_scope` — `/tmp` 99%, spilling
  paused; 14 i18n/palette/file_open/display_names — craft-i18n новее пина;
  text-direction — шрифты; `mcp_wait` — память). io+adapter 773 PASS/0 FAIL.
  fmt и clippy `-p photocraft-io --tests -D warnings` чисто; без env тест
  выходит за 0.00 с.
- Ветка `collab/big-psd` `02843fbe0c` (truth `745e2a2a89` + тест), docs —
  `collab/docs`; #16984/#16985 не трогались (MERGEABLE проверить после push).
- Не установлено: PSD извне (не writer'а PhotoCraft) на 100 МП; файл без
  слоёв, где merged image — единственный источник, — отдельный кейс.

## 5.38 — 2026-12-12 — инкремент 16: 400 МП в комнате — join снапшотом, 14 штрихов, undo, хвост, лимиты

- `crates/collab-adapter/tests/it/big_doc.rs` (+`main.rs`): headless-кейс
  TASK «Тесты» для большого документа — 4×10 000² (100 МП на слой, 400 МП в
  комнате). Env-gate `CRAFT_BIG_DOC=1`; без переменной тест печатает skipped
  и возвращается, обычный `cargo test`/`xtask ci` не дорожает (не `#[ignore]`).
- Два пира входят join'ом из авторитетного документа релея; общий тайл
  проверен `Arc::ptr_eq` (снапшот не копирует пиксели). 14 штрихов по всем
  слоям, две пары — в одном тайле (`0,0`, `1,1`); документы пиров и релея
  сходятся, оба пикселя в общем тайле читаются.
- Owner откатывает всю историю 10 шагов; штрихи editor'а в тех же тайлах
  остаются. Reconnect bob'а по `lastVersion` догоняет ровно 2 операции,
  поздний viewer входит в сжатую комнату из документа.
- Лимиты: каждый оператор через `encode_batch`/`decode_batch` под
  `DEFAULT_FRAME_LIMIT` (512 КиБ) / `DEFAULT_DECODED_LIMIT` (8 МиБ), декод
  совпадает по тайлам; снапшот (образ хранимых тайлов, L2 без `.pcraft`)
  92 538 B, журнал после него пуст.
- Замер (`agents`, один поток, `CRAFT_BIG_DOC=1 ... --nocapture`): join
  0.32 мс, 14 submit 18.49 мс, undo 10 шагов 1.81 мс, replay 0.05 мс,
  снапшот 39.86 мс, пик RSS 19.2 МиБ при baseline 4.1. Разбор и команда —
  `.craft/artifacts/20261212/photocraft-big-doc-20261212.md`.
- Truth `collab/integration` `745e2a2a89` (+ветка `collab/big-doc`),
  `.github` и пин craft-libs не менялись. Гейт `cargo xtask ci` на `agents`
  (umask 022, `CARGO_BUILD_JOBS=4`): lint-шаги (fmt, egui-fork, clippy,
  layers, panel-commands, test-binaries, script-hosts, scorecard) зелёные;
  nextest **23342/23366**, 24 падения, 0 skipped — host/env в файлах,
  побайтно равных `origin/main` (8 `camera_raw_scope` — `/tmp` 99% и spilling
  paused; 12 i18n/palette/file_open/display_names — craft-i18n новее пина;
  1 text-direction — шрифты; 1 `mcp_wait` — память). Адаптер 103/103. Первый
  прогон упал на диске (снят `target/debug/incremental`).

## 5.37 — 2026-12-12 — инкремент 15: серверный commit по проводу, байты owner'а — transferred ArrayBuffer

- `wire`: `ClientMsg::Commit { id }` и `ServerMsg::Committed { id, version,
  bytes }` — owner просит релей сериализовать **свой** авторитетный документ
  через `CommitSink`; ответ — только квитанция (версия и размер), документ по
  проводу не едет. `WireSession::commit` (блокирующий) отдаёт `CommitReceipt`;
  `RelayService::handle` зовёт `MockClient::commit`, роль проверяет релей.
- `browser_session`: `Request::Commit`, `Flight::Committing`,
  `BrowserSession::request_commit` и `BrowserEvent::Committed { version,
  bytes }`; отказ `Unsupported` (у релея нет sink) — путь fallback. Роль
  владельца проверяется до отправки; `needs_reload` не ставится.
- Host-bridge §6: `photocraft:committed` стал квитанцией `{id?, version,
  bytes:<размер>}` без base64. Fallback владельца отдаёт байты через общий
  `craft::web_host` (`Host::post_save` → transferred `ArrayBuffer`, тот же
  `id`), а не внутри JSON; `SaveSink`/`HostSave` — шов для тестов и wasm.
- `Lane` спрашивает сервер первым; только на `Unsupported` кодирует реплику
  локально и постит save. Отказ/офлайн отвечается `photocraft:failed`, файл
  остаётся открытым; локальная очередь и inflight по-прежнему дренируются до
  запроса.
- Тесты: адаптер 118 (102 it + 16 unit; +2 it wire/browser commit, +2
  codec-кейса), web 44. `cargo fmt --all --check` чисто; clippy adapter и web
  `-D warnings` чисто; wasm32 `check -p photocraft-web` с `--features collab` и
  без — без новых предупреждений (старые warning'и upstream не трогались).
  `Cargo.lock` не менялся, `.github` не тронут.
- Ветки: `collab/increment15-commit` `922076fdcb`, truth
  `collab/integration` `5609eae79f` (merge), запушены в форк. CI форка всё
  ещё 422 (Actions выключены) — вспомогательный гейт на agents, не замена CI.
- Дрейф `origin/main` `f58d30c047` (4 коммита: окно документа, percent-slider)
  тем же проходом сведён в truth `1b9767f0e8`; `.github` = `fork/main`
  побайтно, конфликтов нет; `cargo fmt --all --check` и тесты adapter
  (118) + web (44) после merge зелёные. При первом заходе диск хоста был
  заполнен (`/` 100%): сняты `target/debug/incremental` всех проектов (71 ГБ),
  это host/env, не результат кода.

## 5.36 — 2026-12-12 — PR #21782: блок craft-agents поднят до канона 4c019fabad68, agents=ok

- Ветка `chore/app-agents-bb36ef2` (`1665a2c016`, форк) поднимает блок
  `craft-agents` в `upstream/AGENTS.md` с `bb36ef21` на канон
  `4c019fabad682a1c3e9560eb244a5fb6db2ff6e4`: тело заменено, маркер
  `source=4c019fa… sha256=20a1813e…`; дельта к bb36ef2 — одна строка правила 4
  без ссылки на `standards/releases.md`. Diff ветки — 2 строки, `.github` не
  тронут.
- `scripts/craft-rules.sh check photocraft` на содержимом ветки — `agents=ok`
  (временный `origin/main` = HEAD, ref восстановлен в `d26138e5a0`).
  PR #21782 OPEN, head `1665a2c016`, `mergeable=MERGEABLE`, заголовок и
  описание обновлены на 4c019fa.
- Rebase ветки на `origin/main` `d26138e5a0` локально собрался
  (`37ee25a9e9`), но пуш отклонён GitHub: обновление `.github/workflows/ci.yml`
  требует scope `workflow` даже ключом форка. Ветка оставлена
  fast-forward на прежней базе (`d8f65ef → 1665a2c0`), пуш прошёл; PR
  держится без ребейза. Пункт очереди `photocraft-workflow-scope-rebase`:
  снять, когда появится ключ/scope с правом workflows.
- #16984/#16985 не трогались; заодно 5.35 возвращён в начало хронологии.

## 5.35 — 2026-12-12 — дрейф `origin/main` 79b43c3c99 сведён в truth 508b9d83cf

- Truth `collab/integration` `2ffdc116f7` + merge `origin/main` `79b43c3c99`
  merge-коммитом `508b9d83cf`; от базы `44f5906913` — 138 коммитов, 92 файла
  (+4900/−449), `git merge-tree --write-tree` rc=0, конфликтов нет.
- `.github` в диапазоне main не менялся: пин `fork/main` сохранён,
  `git diff fork/main HEAD -- .github` пуст; workflow scope не понадобился.
  `Cargo.lock` merge не менял; шаг гейта `scorecard` зелёный.
- Наши поверхности не тронуты: 92 файла main не пересекаются с
  `crates/collab-adapter` и `apps/photocraft-web/src`; hook
  `Session::add_edit_observer` на месте (`session/execute.rs:313`), в
  `engine-core/src/lib.rs` main добавил только строку тест-модуля.
- Гейт `agents` (`cargo xtask ci`, umask 022, `CRAFT_FONTS_DIR`/
  `CRAFT_I18N_DIR`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`) на
  `508b9d83cf`: lint-шаги (fmt, egui-fork, clippy, layers, panel-commands,
  test-binaries, script-hosts, scorecard) зелёные; nextest **23334/23358**,
  24 падения, 92 skipped — host/env в файлах, побайтно равных `origin/main`:
  8 `camera_raw_scope` (`/tmp` хоста был занят, spilling paused), 14
  i18n/palette/display_names/file_open (каталоги craft-i18n новее пина),
  1 text-direction (шрифты хоста), 1 `mcp_wait` (память). Перед прогоном
  снят `target/debug/incremental` (29 ГБ) — диск не мешал.
- Изолированно на `508b9d83cf`: `cargo test -p photocraft-web` **44/44**;
  wasm32 `check -p photocraft-web` с `--features collab` и без — Finished.
- Push truth → `fork/collab/integration` (`2ffdc116f7..508b9d83cf`) ключом
  форка; docs-запись на `collab/docs`; #16984/#16985/#21782 не трогались.
- Дальше — commit-байты как transferred `ArrayBuffer` через
  `craft-web-host` и серверный commit (`CommitSink`) по проводу для
  отставшей replica; контракты `craft-crdt`/`craft-libs#160` при входе в пин
  заменят локальный codec/seam.

## 5.34 — 2026-12-12 — инкремент 14: host-bridge commit/committed и open/save; truth 2ffdc116f7

- Truth `collab/integration` `2ffdc116f7` = `021a4f1d69` + инкремент 14
  (`5b8141aa7f`) + merge `origin/main` `44f5906913` (6 коммитов). Merge без
  конфликтов; `.github` не тронут, `Cargo.lock` + `craft-web-host`.
- `BrowserSession::commit`: owner-replica кодирует документ, принятый join, тем
  же `DocumentCodec` одним проходом (`CommittedDocument { version, bytes }`);
  commit не двигает версию и журнал. `role=owner` — из query (`role=owner`);
  редактор — `NotOwner`. Отказ кодека — `Unsupported` без `needs_reload`:
  открытый файл остаётся открытым.
- Host-bridge §6: `photocraft:commit` `{id?}` от кабинета,
  `photocraft:committed` `{id?, version, bytes}` (base64 `.pcraft`) и
  `photocraft:failed` `{id?, error}`. `CommandQueue` — из same-origin
  `message` родителя; `Lane` коммитит, когда очередь правок пуста и replica
  idle, — штрих, отправленный перед save, входит в файл.
- Reference-кодек стал production: `photocraft_io::collab_codec::FormatCodec`
  (из `crates/io/tests/it/collab_codec.rs`); io зависит от адаптера обычной
  зависимостью. Open/save — на `craft::web_host`: `?host=parent` присылает
  `open` через тот же inbox, что drop (`FileData`/`Blob`, лимит 512 МиБ), save
  постится `Host::post_save`, без хоста — прежний download.
- Тесты: адаптер 114 (98 it + 16 unit), web 44 (+5), io collab_codec 3/3;
  clippy `-D warnings` (adapter/io/web), wasm32 `check -p photocraft-web` с
  `--features collab` и без — чисто.
- Гейт `agents` (`cargo xtask ci`, umask 022, `CRAFT_FONTS_DIR`/
  `CRAFT_I18N_DIR`) на `5b8141aa7f`: lint-шаги зелёные; nextest 23238
  собрано, 24 падения в файлах, побайтно равных `origin/main`:
  `camera_raw_scope` (`/tmp` 97%, spilling paused), i18n/palette/file_open/
  text-direction/display_names (craft-i18n и шрифты хоста), `mcp_wait`
  (память). После merge дрейфа `2ffdc116f7` — fmt, те же тесты, clippy и
  оба wasm32 check зелёные.
- Push: ветка `collab/increment14-commit` и truth `2ffdc116f7` в форк;
  #16984/#16985/#21782 не трогались.

## 5.33 — 2026-12-12 — инкремент 13: документный кодекс конверта; truth 021a4f1d69

- Truth `collab/integration` `021a4f1d69` = `6493da9b86` + инкремент 13
  (`0dd72546d0`) + merge `origin/main` `b327628167` (100 коммитов). Merge без
  конфликтов; `.github` = `fork/main` побайтно, `Cargo.lock` из main.
- `codec::DocumentCodec` — host-контракт для двух payload, которые тайловый
  конверт не несёт: structural шаг (`ChangeSet::structure`) и документ join.
  `NoCodec` по умолчанию сохраняет `WireError::Unsupported`, поэтому половина
  изменения не применяется молча; сервер реализует кодек там, где есть
  `photocraft-format` (тот же split, что `CommitSink`/`SnapshotSink`).
- Конверт: `WireChanges.structure` (base64 на шаг), `ServerMsg::Joined.document`;
  `WireSession::with_codec`, `RelayService::with_codec`,
  `RelayHost::bind_with`, `BrowserSession::with_codec`. Без кодека join без
  версии отвергается до записи роли и выдачи replica. Браузерный join с
  документом принимает его как resync, а не `needs_reload`.
- Reference-кодек на `photocraft-format` — `crates/io/tests/it/collab_codec.rs`:
  созданный слой проходит `.pcraft` + wire и применяется тем же изменением; join
  из документа даёт тот же документ. Кодек восстанавливает id слоёв после
  загрузки: `reserve_ids_through` ремапит id, далёкие от процессного счётчика.
- Тесты: крейт 111 (95 it + 16 unit, +5 codec-it, +1 unit), `photocraft-io`
  3 collab_codec; изолированно clippy `-D warnings` (adapter, io tests) и
  wasm32 `check -p photocraft-web` с `--features collab` и без — чисто.
- Гейт `agents` (`cargo xtask ci`, umask 022, `CRAFT_FONTS_DIR`/
  `CRAFT_I18N_DIR`): lint-шаги зелёные; nextest **23214/23230**, 16 падений,
  95 skipped — host/env в файлах, побайтно равных `origin/main` (i18n/palette/
  file_open/text-direction/display_names, `mcp_wait`). Первый запуск — диск.
  Изолированно: web 39/39, адаптер 111/111, io collab_codec 3/3.
- Push truth в форк (`6493da9b86..021a4f1d69`) + ветка
  `collab/increment13-codec`; read-back. #16984/#16985/#21782 не трогались.

## 5.32 — 2026-12-12 — инкремент 12: исходящая половина host-bridge; truth 6493da9b86

- Truth `collab/integration` `6493da9b86` = `cfa8aed72a` + инкремент 11
  (`8e89dfbc9f`: per-user undo, host-bridge `session`/`wsUrl`/`token`) +
  инкремент 12 (`4248e5d6b2`) + merge `origin/main` `b4a31662e9` (11
  коммитов). Конфликт один — `.github/workflows/release.yml` — снят нашей
  стороной: `.github` = `fork/main` побайтно, `Cargo.lock` не изменился.
- Инкремент 12 (`apps/photocraft-web/src/host_bridge.rs`):
  `photocraft:session-state` `{status: connecting|online|error, participants,
  error?}` на смену соединения/отказ публикации и `photocraft:presence`
  `{participants}` на join/leave/роль; участник `{peer, role, self}`, без
  автора и токена (ADR-0008). `Bridge` над `Sink` дедуплицирует повторы;
  `ParentSink` постит только same-origin родителю, без `?host=parent` sink'а
  нет; `Lane::report_host` — каждый кадровый проход.
- Тесты: 5 host-тестов (online/error, presence join/leave/role, без хоста,
  без `token`); изолированно web 39/39, wasm32 `check --features collab`,
  clippy `-p photocraft-web --all-targets -- -D warnings`, fmt — чисто.
- Гейт `agents` (`cargo xtask ci`, umask 022, `CRAFT_*`): lint-шаги зелёные;
  nextest **23126/23142**, 16 падений, 95 skipped — все в файлах, побайтно
  равных `origin/main` (i18n/palette/file_open/text-direction/display_names —
  craft-i18n/шрифты хоста, `automation::mcp_wait` — память); адаптер и web
  зелёные. Первый запуск упал на диске; снят `target/debug/incremental` 44 ГБ.
- Push truth в форк `cfa8aed72a..6493da9b86` + ветка
  `collab/hostbridge-outgoing`; read-back совпал. #16984/#16985/#21782 —
  MERGEABLE (форк-CI 422).

## 5.31 — 2026-12-12 — дрейф `origin/main` a72d0250…aea842220f сведён в truth cfa8aed72a

- Truth `collab/integration` `cb9ac912e7` + merge `origin/main` `a72d0250`
  (36 коммитов: tool presets — `presets/tools.rs`, `new_tool_preset.rs`;
  artboard-from-layers в `engine-core/src/cmd/artboard_cmds.rs`; Contact Sheet
  II в `ui-egui/src/dialogs/*`; patch-use-pattern в `engine-paint`) →
  `eec5ba5788`; конфликтов нет, merge прошёл автоматически.
- Пока шёл гейт, main ушёл ещё на 6 коммитов — `aea842220f` (HDR sources
  dialog): сведён тем же проходом → `cfa8aed72a`, тоже без конфликтов;
  затронуты только `ui-egui/src/dialogs/hdr_sources_dialog*`.
- `.github` origin с прошлого дрейфа не менял: дерево `415d7d33` = `fork/main`
  побайтно на обоих merge-коммитах, `git merge-tree` дал тот же tree, что и
  git merge.
- Наши поверхности merge не тронул: `crates/collab-adapter`,
  `apps/photocraft-web/src`, `engine-core/src/session` без изменений; hook
  `EditObserver`/`Session::add_edit_observer` на месте (origin этих строк не
  менял); `Cargo.lock` не изменился.
- Гейт на `agents` для `eec5ba5788`: `cargo fmt --all --check` чисто; clippy
  `-p …-collab-adapter -p …-engine-core --all-targets -- -D warnings` OK
  (1 manifest-warning `unused dependency semver` из upstream
  `engine-core/Cargo.toml`); `cargo test -j 12` по тем же пакетам —
  адаптер 105/105 (15 unit + 90 it), engine-core все бинарники зелёные
  (4846 passed/0 failed/10 ignored в крупнейшем, 4856 collected).
  Для `cfa8aed72a` — инкрементальный повтор тех же шагов, тоже зелёный.
- Push truth в форк (`cb9ac912e7..cfa8aed72a`); форк-CI по-прежнему 422
  (Actions выключены), прогон вспомогательный (house rule 33).
- Дальше — инкремент 12 (`adapters.md` §0): документный кодекс на конверте
  для structural-дельты и join из компактного журнала
  (`craft-crdt`/`craft-libs#160`). Инкремент 11 (`undo-hostbridge`
  `8e89dfbc9f`) в truth не влит — пункт интегратору.

## 5.30 — 2026-12-12 — дрейф `origin/main` 7713187ab9 (74 коммита) сведён в truth cb9ac912e7

- Truth `collab/integration` `1fd7dac78d` + merge `origin/main` `7713187ab9`
  (74 коммита) → `cb9ac912e7`; один конфликт — `.github/workflows/release.yml`
  (origin добавил шаг релиза): снят нашей стороной, `.github` побайтно
  `fork/main` (`git diff fork/main HEAD -- .github` пуст). `Cargo.lock` +19
  строк от новых upstream-зависимостей, согласован.
- Наш engine-hook пережил слияние: `EditObserver`,
  `Session::add_edit_observer`/`clear_edit_observers` и вызов после публикации
  правки в `session/execute.rs` на месте (origin эти строки не менял);
  `crates/collab-adapter` и `apps/photocraft-web/src` merge не тронул.
- Гейт на `agents` для `cb9ac912e7` (umask 022, `CRAFT_FONTS_DIR`,
  `CRAFT_I18N_DIR=/home/markin/craft-i18n`): `cargo fmt --all --check` чисто;
  clippy `-p …-collab-adapter -p …-engine-core --all-targets -- -D warnings`
  OK (1 cargo-warning `unused dependency semver` из upstream
  `engine-core/Cargo.toml`, файл побайтно = `origin/main`); `cargo test -j 8`
  по тем же пакетам exit 0 — адаптер 105/105 (15 unit + 90 it), engine-core
  все бинарники зелёные (4806 passed/0 failed в крупнейшем).
- Push truth — в форк (`1fd7dac78d..cb9ac912e7`); форк-CI по-прежнему 422
  (Actions выключены, пункт очереди с условием снятия), прогон
  вспомогательный (house rule 33).
- Дальше — инкремент 12 (`adapters.md` §0): документный кодекс на конверте
  для structural-дельты и join из компактного журнала
  (`craft-crdt`/`craft-libs#160`). Инкремент 11 (`undo-hostbridge`
  `8e89dfbc9f`) в truth ещё не влит — пункт интегратору.

## 5.29 — 2026-12-12 — per-user undo на клавишу и host-bridge §6 в web-проводке

- Инкремент 11 (`collab/undo-hostbridge` `8e89dfbc9f`): в joined-комнате
  Ctrl/Cmd+Z и Ctrl/Cmd+Y (или Shift+Ctrl/Cmd+Z) перехватываются до движка и
  идут в per-user журнал автора (`BrowserSession::undo`/`redo`) новой
  операцией; текстовые поля сохраняют свой undo (проверка фокуса). Без
  комнаты и без feature `collab` клавиши и весь single-user режим не меняются.
- Host-bridge §6 в query `?host=parent`: читаются `session`/`sessionId`,
  `wsUrl` (плюс прежние `relay`/`ws`) и `token`; без `room` комната берётся
  из session. `wsUrl` замещает endpoint кабинета
  (`/collab/<room>/session`), `session=` едет в URL, `token` — нет и в лог не
  попадает (ADR-0008; `Debug` редактирует его).
- Состояние соединения, роль (Owner/Editor/Viewer) и размер комнаты теперь
  выводятся в существующей строке статуса страницы через shell-слот
  `Services::session_status`; отдельная верхняя полоса `browser_collab`
  убрана. `lane::status_text` собирает эту строку.
- Тест (host, без браузера): два `DocSession` над `MockRelay`; undo/redo
  bob'а меняют только его поле и оставляют имя alice, затем undo alice
  оставляет opacity bob'а. Плюс тесты разбора host-bridge и клавиш.
- Дрейф: `origin/main` `73e239402d` (40 коммитов после `291245c491`) влит в
  ветку; `.github` и `Cargo.lock` не менялись (диф пуст).
- Гейт `agents` `cargo xtask ci` на `8e89dfbc9f`: lint (fmt, egui-fork,
  clippy, layers, panel-commands, test-binaries, script-hosts, scorecard)
  зелёные; `test` остановился на первом падении `mcp_wait` (память).
  Полный повтор с `--no-fail-fast`: **23025/23032**, 7 падений, 95 skipped —
  только host/env в файлах, побайтно равных `origin/main`: 1 `mcp_wait` и 6
  `print_scale_range`/`print_size_link` (нет глифа «は», шрифты хоста).
  `photocraft-web` в nextest exempt; изолированно web **34/34**, clippy
  web+ui-egui `-D warnings`, wasm32 `check --features collab` — чисто.
- Push — в `fork/collab/undo-hostbridge`; PR не открывался (truth ведёт
  integrator). #16984/#16985/#21782 не тронуты.
- Дальше — документный кодекс на конверте (structural + join из компактного
  журнала) на `craft-crdt`/`craft-libs#160`.

## 5.28 — 2026-12-12 — дрейф `origin/main` 291245c491 (90 коммитов) сведён в truth 1fd7dac78d

- Truth `collab/integration` `9b5aec6a56` → merge `origin/main` `291245c491`
  (90 коммитов, 69 файлов: Pencil/brush response curves, type paste-style и
  Shift-commit, Crop W/H алерты, Frame auto-commit, Droplet Browse/uppercase,
  PSD-embedded и linked files в панели слоёв, Save a Copy alphaChannels,
  grid live preview; версия 0.24.6) merge-коммитом `1fd7dac78d`;
  `merge-tree --write-tree` rc=0, конфликтов нет. `origin/main` ушёл на 2
  коммита после `1f35789a3d` — сведён актуальный `291245c491`.
- `.github` merge не тронул: merged tree ↔ truth по `.github` пуст, truth
  пинован на `fork/main` побайтно; main в диапазоне `945140dcd..291245c491`
  `.github` не менял. `Cargo.lock` после merge не изменился.
- Гейт `agents` `cargo xtask ci` (umask 022, `CRAFT_FONTS_DIR`,
  `CRAFT_I18N_DIR`): fmt, egui-fork, clippy, layers, panel-commands,
  test-binaries, script-hosts, scorecard зелёные; nextest **22950/22959**
  (9 падений, 95 skipped). Все — host/env в файлах, побайтно равных
  `origin/main`: 8 `camera_raw_scope` — `/tmp` хоста занят на 98% (scratch
  spilling paused), 1 `mcp_wait` — память. Адаптер 105/105, io collab 112/112.
- Push truth → `fork/collab/integration` (`9b5aec6a56..1fd7dac78d`),
  `ls-remote` совпал. `collab/docs` получила эту запись; PR #16984/#16985/
  #21782 не трогались.
- Дальше — документный кодекс на конверте (structural + join из компактного
  журнала) на `craft-crdt`/`craft-libs#160`; per-user undo на клавишу и
  host-bridge §6 в web-проводке.

## 5.27 — 2026-12-12 — дрейф `origin/main` 945140dcd (148 коммитов) сведён в truth 9b5aec6a56

- Truth `collab/integration` `97c51fee76` → merge `origin/main` `945140dcd`
  (148 коммитов, 116 файлов: hue/saturation set multiply, PhotoMerge без
  выравнивания, Frame Fit, quick PNG transparency, настройка шорткатов,
  autosave/roundtrip-тесты) merge-коммитом `9b5aec6a56`;
  `merge-tree --write-tree` rc=0, конфликтов нет.
- `.github` merge не тронул: база `5ff182d254` уже несла main-версии, а truth
  пинован на `fork/main` побайтно (12 файлов в диффе truth↔main — это пин, не
  дрейф). Push по SSH-ключу прошёл без workflow scope; content-commit рецепт
  не понадобился.
- `Cargo.lock` согласован merge без правок; шаг `scorecard` гейта зелёный —
  `docs/scorecard.md` после merge побайтно совпал с регенерацией (231
  prefs-поле, 673 пункта меню / 28 крейтов).
- Гейт `agents` `cargo xtask ci` (umask 022, `CRAFT_FONTS_DIR`,
  `CRAFT_I18N_DIR`): fmt, egui-fork, clippy, layers, panel-commands,
  test-binaries, script-hosts, scorecard зелёные; nextest **22867/22890**
  (23 падения). Все — host/env в файлах, побайтно равных `origin/main`:
  16 `camera_raw_scope` — `/tmp` хоста 96% (spilling paused), i18n/palette/
  file_open — каталоги `/home/markin/craft-i18n` новее пина, text direction —
  шрифты. Адаптер в прогоне зелёный.
- Push truth → `fork/collab/integration` (`97c51fee76..9b5aec6a56`),
  `ls-remote` совпал. #16984 — docs-носитель (ветка `collab/docs` получила эту
  запись, MERGEABLE); #16985/#21782 не трогались; форк-PR #2 не тронут.
- Дальше — документный кодекс на конверте (structural + join из компактного
  журнала) на `craft-crdt`/`craft-libs#160`; per-user undo на клавишу и
  host-bridge §6 в web-проводке.

## 5.26 — 2026-12-12 — live-сессия в `photocraft-web` за feature `collab`

- Ветка `collab/web-wiring` от truth `85096977e7`: feature `collab` →
  optional `photocraft-collab-adapter` (path, wasm-половина target-gated).
  Без флага сборка и поведение не меняются, optional-зависимость не компилируется.
- `collab.rs`: `?host=parent&room=&author=` (+`relay=`/`ws=`, `role=viewer`)
  → `SessionQuery`; `relay_url` = `wss://<host>/collab/<room>/session?peer=…`
  или явная база; автор → relay-safe peer (ASCII, ≤64, хеш) и стабильный
  `Actor`. `?room=` без флага игнорируется с логом.
- `Lane` над `WebSocketLink`+`BrowserSession`: join при открытом документе,
  observer движка → `diff` → очередь (64), доставки показываются только при
  пустой очереди, применение через `Session::edit("collab.remote")` с
  подавлением observer'а; presence по активному слою и `ParticipantsPanel`;
  reconnect (3), различение `Offline`/`Stale`/`Resync`; статус и участники —
  в верхней полосе страницы. Per-user undo на клавише ещё не подключён.
- Конформанс: `examples/browser_ws_conformance` дополнительно проверяет
  presence-панель (alice в панели bob, self-row); native — два профиля через
  `BridgedLink`, `PASS … head=2`.
- Гейты на `agents` (head `492b5c1d5d`): `cargo xtask ci` — fmt, egui-fork,
  clippy, layers, panel-commands, test-binaries, script-hosts, scorecard
  зелёные; `test` падает на 24 тестах в файлах, побайтно равных `origin/main`:
  `camera_raw_scope` — `/tmp` хоста занят на 94% (scratch paused),
  i18n/palette/text — каталоги `/home/markin/craft-i18n` новее пина,
  `mcp_wait` — память. Изолированно: web 31/31, адаптер 105/105, `xtask wasm`
  22 крейта + heif, `cargo check --features collab --target wasm32` для web.
  Форк-CI — 422.
- Доставка truth: merge `collab/web-wiring` → `collab/integration`
  `97c51fee76`, push в форк (`ls-remote` совпал); #16984/#16985/#21782 —
  MERGEABLE. `origin/main` ушёл на `693e20fe5a` (+132): `merge-tree` в truth
  rc=0, `.github` дрейф трогает — отдельный пункт очереди, не этот инкремент.

## 5.25 — 2026-12-12 — дрейф `origin/main` 5ff182d254 (55 коммитов) сведён в truth 85096977e7

- Truth `collab/integration` `cc41717eeb` → merge `origin/main` `5ff182d254`
  (55 коммитов, 56 файлов: HDR toning, панель символов, retouch/eraser,
  history brush, Auto Blend и слияние it-бинарников) merge-коммитом
  `85096977e7`; `merge-tree --write-tree` rc=0, конфликтов нет.
- `.github` дрейф не трогал (0 файлов): побайтно = truth и `fork/main`,
  workflow scope не нужен. `Cargo.lock` согласован merge без ручных правок
  (craft-libs → `fe49a18926`, наш — только +18 строк адаптера).
- `docs/scorecard.md` перегенерирован на хосте после merge — побайтно тот же
  (673 пункта меню / 28 крейтов), отдельный коммит не понадобился.
- Гейт `agents`: `cargo xtask ci` на `85096977e7` — lint-шаги (fmt,
  egui-fork, clippy, layers, panel-commands, test-binaries, script-hosts,
  scorecard) зелёные; nextest **22787/22790**. На хосте не было
  `cargo-nextest` (поставлен 0.9.152) и CJK-шрифтов; с
  `CRAFT_FONTS_DIR`/`CRAFT_FONTS_REQUIRED=1` 6 print-тестов зелёные.
- Остались 3 падения в файлах, побайтно равных `origin/main`: два font-stack
  (`ja` выбирает Shippori Mincho вместо BIZ UDPGothic при пине craft-fonts
  cc9269c) и `mcp_wait` (память; под `cargo test` отдельно — зелёный).
  К адаптеру отношения не имеют; это host/upstream-дрейф, не merge.
- Push truth → `fork/collab/integration` (`cc41717eeb..85096977e7`).
  PR #16984 (docs), #16985 (adapter), #21782 (chore) — MERGEABLE.
- Дальше — `adapters.md` §0: документный кодекс на конверте для
  structural-дельты и join из компактного журнала (`craft-crdt`/`craft-libs#160`).

## 5.24 — 2026-12-11 — дрейф `origin/main` c7df53ccba (43 коммита) сведён в truth cc41717eeb

- Truth `collab/integration` `9c61f19bc2` → merge `origin/main` `c7df53ccba`
  (HDR-источники, WIA, Layer › Copy SVG) merge-коммитом `cf82fe8662`; задача
  называла `1aceb1f124` (38 коммитов), но main сдвинулся на пять — влит
  актуальный head.
- Единственный конфликт — производный `docs/scorecard.md`: main дал 673 пункта
  меню / 27 крейтов, truth — 672 / 28 (наш адаптер). Взят вариант main, затем
  `cargo xtask scorecard` на хосте дал **673 / 28**, отдельный коммит
  `cc41717eeb`.
- `.github` main после merge-base не трогал: побайтно = truth и `fork/main`.
  `Cargo.lock` согласован без правок (`cargo metadata --locked` проходит);
  пути адаптера, `docs/collab` и `xtask` относительно truth не изменились.
- Гейт на `agents` для `cc41717eeb`: `fmt --all --check` чисто; `xtask layers`
  30 крейтов без нарушений; clippy `collab-adapter` + `engine-core`
  `--all-targets -- -D warnings` чисто; адаптер **105/105** (15 unit + 90 it).
  Это вспомогательный прогон, не замена CI (house rule 33).
- Push truth → `fork/collab/integration` (`9c61f19bc2..cc41717eeb`,
  fast-forward). Форк-CI по-прежнему 422 (Actions выключены), пункт очереди с
  условием снятия.
- Дальше — `adapters.md` §0: документный кодекс на конверте для
  structural-дельты и join из компактного журнала (`craft-crdt`/`craft-libs#160`).

## 5.23 — 2026-12-11 — дрейф `origin/main` cfd0d7caa9 (377 коммитов) сведён в truth 9c61f19bc2

- Truth `collab/integration` `9a2232bb33` → merge `origin/main`
  `cfd0d7caa9` (`0119347c76`, 377 коммитов) merge-коммитом `9c61f19bc2`;
  автослияние без конфликтов, `.github` не тронут (main после merge-base
  его не менял), по-прежнему побайтно = `fork/main`.
- `cargo metadata --locked` проходит — `Cargo.lock` согласован без правок;
  `cargo xtask scorecard` дал файл, побайтно равный уже слитому
  `docs/scorecard.md`, отдельный коммит не нужен.
- Гейт на `agents` для `9c61f19bc2`: `fmt --all --check` чисто; `xtask layers`
  30 крейтов, нарушений нет; clippy `collab-adapter` + `engine-core`
  `--all-targets -- -D warnings` чисто (cargo-предупреждения об unused
  workspace-зависимостях — из upstream, не rustc-lint); адаптер 105/105
  (15 unit + 90 it).
- Push truth — в форк; форк-CI по-прежнему 422 (Actions выключены, пункт
  очереди с условием снятия), прогон вспомогательный (house rule 33).
- Дальше — `adapters.md` §0: документный кодекс на конверте для
  structural-дельты и join из компактного журнала (`craft-crdt`/`craft-libs#160`).

## 5.22 — 2026-12-11 — замеры Next session §2: штрих 308 КиБ, clone 31 µs, 100 МП 0.53–0.76 с, digest Linux=Windows

- Артефакт: `crates/engine/examples/collab_measure` (реальный `paint.stroke`
  через `Session` + `diff`/`frame`/`wire` адаптера) и
  `crates/paint/examples/stroke_digest`; код `collab/adapter` `453d2c57b0`,
  push в форк. Замеры — release на `agents` (Linux x86-64, 20 rayon-потоков),
  два прогона.
- `Patch` реального штриха (96 точек пера, 48 px, 4000×3000): 22 тайла,
  238 539 px (1.99% холста), 1 908 686 B разреженных пикселей; zstd-кадр
  **315 266 B** (1 кадр, лимит 512 КиБ), base64 420 356 B, wire-текст
  **420 449 B**. `apply` 3.2–3.9 мс, сходимость `converged=true`; undo-шаг
  держит 2 862 556 B. Один dab 48 px: 1 тайл, 1 968 px, кадр 2 561 B,
  wire 3 509 B.
- `Document::clone` 100 МП (10 000², 4 слоя, 2 616 тайлов / 631 МиБ):
  p50 **31–43 µs**, p95 35–56 µs; **2616/2616** тайлов общие по `Arc`;
  первая COW-запись (копия одного тайла) p50 10–17 µs.
- `compose` 100 МП: **531–764 мс** (разброс — нагрузка хоста), 100 000 000 px,
  буфер 1 526 МиБ f32 RGBA, peak RSS 1 709 МиБ; центральный пиксель верный.
- Детерминизм: `paint.stroke` на движке стабилен (2 прогона и пул 1 поток —
  `0x61bcdad8f7b4c0cd`). Зонд `stroke_digest` даёт одинаковые байты на Linux
  x86-64 и Windows x86-64 (mingw под Wine): 48 px `0xabf2b390f45374c4`,
  320 px `0xda93546c72045f5b`; 1 поток = пул 20 на обеих. Не измерены MSVC,
  macOS/ARM и рендер движка на Windows.
- Гейт: `fmt --all --check` чисто; `xtask layers` 31 крейт; clippy
  `collab-adapter --all-targets`, `paint --example stroke_digest`,
  `engine --example collab_measure` с `-D warnings`; адаптер 105/105,
  paint 242/242 (+1 ignored, длинный sweep).
  Форк-CI по-прежнему 422; прогон вспомогательный (house rule 33).
- Дальше: пункт §2 закрыт; остаются документный кодекс на конверте (§0) и
  проводка в `apps/photocraft-web` (§3).

## 5.21 — 2026-12-11 — инкремент 9 сведён в truth: 9a2232bb33, гейт на agents зелёный

- Пункт `photocraft-adapter-increment-9` закрыт. `collab/adapter` `a60eccfcf4`
  (инкременты 8–9, 105 тестов) втянут в truth `0428448aa1` merge-коммитом
  `099596ceb6`; FF невозможен (truth ушёл на 8028 коммитов), конфликтов нет.
- `.github` закреплён побайтно на `fork/main`: merge нёс
  `nightly-signing-policy.json` из `origin/main`; коммит `bd94881774` вернул
  копию форка (`producer_tooling_revision` 605d5876, `release_branch` release).
  `git diff fork/main -- .github` пуст.
- Дрейф `main` добит: `origin/main` ушёл на `d67f2883df` (+3 коммита: macOS
  nightly packaging, Freeform Pen); merge `9a2232bb33` — без конфликтов.
- Гейт на `agents` (head `9a2232bb33`): `fmt --all --check` чисто;
  `xtask layers` 30 крейтов без нарушений; `clippy -p collab-adapter -p
  engine-core -p io --all-targets -- -D warnings` чисто (одно cargo-предупреждение
  `unused_dependencies` про `semver` — не escalates); адаптер 105/105
  (15 unit + 90 it); engine-core 4696 + 4695 passed; io 790 unit + 662 it.
- io `--test it` под параллельным `cargo test`: 2 падения
  `native_psd_text_dependency_*_raster_returns_with_engine_held` — изоляция
  тестов (общий текстовый движок-мьютекс); последовательный прогон 662/662
  зелёный, nextest в CI гоняет каждый тест отдельным процессом.
- wasm: `xtask wasm` 22 крейта + `io --features heif` ok; примеры
  `browser_conformance`/`browser_ws_conformance` под wasm32 ok; `relay_host`
  нативный, для wasm не собирается by design.
- Truth запушен: `fork/collab/integration` `0428448aa1 → 9a2232bb33`,
  read-back `ls-remote` совпал. Форк-CI 422 — пункт
  `photocraft-fork-ci-actions-disabled`; прогон — вспомогательное
  свидетельство, не замена CI (house rule 33).
- Дальше: документный кодекс на конверте (structural + join из компактного
  журнала) на `craft-crdt`/`craft-libs#160`; в инкремент 9 не втягивался.

## 5.20 — 2026-12-11 — дрейф main сведён: truth 0428448aa1, гейт локально зелёный

- Пункт `photocraft-main-drift-20261211` закрыт. К моменту работы `fetch`
  дал `origin/main` `ac59c85a1c` — на 12 коммитов новее записанного в очередь
  `c2dfe5f835`; в truth `a7d07e3af6` сведён текущий head (896 коммитов).
- Конфликт `.github/workflows/ci.yml` разрешён в пользу `fork/main`: эта
  копия уже лежала в truth, `git diff` по файлу пуст. Авто-мерж добавил
  27 строк в `release.yml`; они откачены отдельным коммитом, чтобы
  `.github/workflows/` остался побайтно равен `fork/main` и CI в PR не менялся.
- `docs/scorecard.md` регенерирован (`cargo xtask scorecard`, дельта две
  строки: 28 из 28 crate roots — upstream убрал один считаемый корень;
  `crates/engine` с `[lib] path = "src/facade.rs"` счётчик не видит).
  `Cargo.lock` обновлён: версия адаптера следует workspace `0.24.6`.
- Локальный гейт на мереженной голове `2afe992891` (cc-обёртка `/tmp/ccroot`):
  `fmt --all --check`, `xtask layers` 30 крейтов без нарушений,
  `clippy -p photocraft-collab-adapter --all-targets -- -D warnings`, тесты
  крейта 82/82 (8 unit + 74 it), `photocraft-io` 790 + 662 (0 failed),
  wasm32-check крейта — чисто. HEAD `0428448aa1` отличается от прогнанной
  головы только `release.yml`.
- Truth запушен в форк: `fork/collab/integration` `a7d07e3af6 → 0428448aa1`,
  read-back `ls-remote` совпал. Форк-CI по-прежнему 422 (пункт
  `photocraft-fork-ci-actions-disabled`); локальный прогон — вспомогательное
  свидетельство, не замена CI (house rule 33).
- Инкремент 9 (`a60eccfcf4`, 105 тестов) в truth не втянут: следующий шаг —
  свести `collab/adapter`, затем документный кодекс на `craft-crdt`/
  `craft-libs#160`.

## 5.19 — 2026-12-11 — main-мерж закрыт: scorecard, локальный гейт, truth в форке

- Пункт `integration-main-merge-photocraft` закрыт. Кандидат `91615fb62d`
  (origin/main `e90d70d04a` + lock `0.23.1 → 0.24.4`) уже лежал в локальной
  truth; сверху оставался незакоммиченный `docs/scorecard.md` от убитой
  квотой сессии 9 декабря.
- `cargo xtask scorecard` регенерирован: 29 из 29 crate roots (адаптер в
  дереве), дельта ровно две строки. Коммит `a7d07e3af6`.
- Локальный гейт на truth `a7d07e3af6`: `fmt --all --check`, `clippy -p
  photocraft-collab-adapter --all-targets -- -D warnings`, тесты крейта
  82/82 (8 unit + 74 it), `xtask layers` 31/31, `check` wasm32 — чисто.
- Хост `agents` снова доступен. Первый прогон упал не на коде: диск 100%,
  `cargo fetch` → `No space left on device`. После очистки ccache/кэша
  registry и параллельного освобождения диска другими сессиями (0 -> 335 ГБ
  свободно) fetch rc=0; тот же гейт на хосте (`fmt`, `layers` 31/31,
  `clippy -D warnings`, 82/82) — чисто.
- Truth запушен в форк: `fork/collab/integration` `951f60a7 → a7d07e3af6`
  (fast-forward), read-back `ls-remote` совпал.
- Форк-CI не запускался: Actions на `copoka/photocraft` выключены (422,
  пункт `photocraft-fork-ci-actions-disabled`). Локальный прогон —
  вспомогательное свидетельство, не замена CI (house rule 33).
- Дрейф `origin/main` на 16:41Z — `c2dfe5f835`, 884 коммита поверх базы
  truth; `git merge-tree` rc=1, единственный конфликт
  `.github/workflows/ci.yml`. В этот проход не втягивался: отдельный пункт
  очереди, чтобы не мешать гейту кандидата.
- `collab/integration` несёт адаптер эпохи инкремента 7 (82 теста);
  инкремент 9 (`a60eccfcf4`, 105 тестов) остаётся на `collab/adapter` и в
  truth не втянут — это следующий шаг интегратора, не этот пункт.
- `.github` не тронут; PR #16984/#16985 стоят как были.

## 5.18 — 2026-12-09 — инкремент 9: кабинетный хост на сокете, браузерный WebSocket

- #16985 `a60eccfcf4`: `ws::host::RelayHost` — TCP-listener, `RelayService` на
  соединение, пир из target кабинета (`?peer=`), иначе close 1008.
  `TcpWebSocket::accept` — серверная половина RFC 6455 (клиентские кадры
  обязаны быть маскированы, серверные нет), `try_clone`/`shutdown`/`close_with`.
- `ws::web::WebSocketLink` (wasm32, `web-sys`): `binaryType=arraybuffer`,
  колбэки в `WebSocketEvent`; кадровый цикл кормит ими `BrowserSession`.
  `BrowserSocket` за общим `Arc<Mutex<_>>`, `SocketHandle` для JS, 64 кадра —
  предел очереди; закрытие без колбэка даёт тот же `Offline`, запрос не висит.
- `ws::bridge::BridgedLink` — браузерный кадровый цикл на нативном сокете;
  `examples/browser_ws_conformance` (нативный PASS, head 2) и
  `examples/relay_host` (хост для страниц).
- Chromium, два контекста: `PASS alice version=2 both pixels crossed`,
  `PASS bob … red survived and green landed`; `verify` хоста — head=2,
  `red=[255,0,0,255] green=[0,255,0,255]`.
- `RelayService::serve` закрывает соединение после отказа на битый кадр (раньше
  блокировался на следующем чтении).
- Тесты 105 (90 it + 15 unit). Зависимости только под `wasm32`; `Cargo.lock`
  +3 ребра; `.github` не тронут.
- Гейты локально: fmt, clippy `-D warnings`, 105/105, `xtask layers` 31/31,
  wasm-check крейта и примера — чисто. Форк-CI: **422 `Actions has been
  disabled for this repository`** — платформенный пункт очереди с 2026-12-09.
- Не установлено: TLS (терминирует кабинет), подпись идентичности, 100+ МП,
  PSD после мержа.
- Дальше: документный кодекс (structural, join из журнала) на
  `craft-crdt`/`craft-libs#160`.

## 5.17 — 2026-12-08 — инкремент 8: браузерный автомат, конформанс в Chromium

- #16985 `89be90f240`: `DocSession` разделён на транспортный seam и
  `SessionCore` (документ, версия, срез `LayerId`, undo, presence). Блокирующий
  клиент и кадровый цикл применяют доставки одним и тем же `delta::apply`;
  публичный API `DocSession` не менялся.
- `ws::browser::BrowserClient` — автомат над `BrowserSocket`: один запрос в
  полёте, id назначает клиент, чужой ответ — `BadRequest`. `on_close` различает
  «кадр не отдан JS» (resend) и «мог уйти» (rejoin+sync, не resend).
- `ws::browser_session::BrowserSession` ведёт join → presence, submit →
  accepted → receive, undo/redo, presence и reconnect через тот же core.
  Механизм B, роль, incremental join и per-user undo те же; шаг undo
  возвращается в стек только если запрос доказуемо не ушёл.
- `RelayService::answer` — один кадр за вызов, `serve` — цикл по нему;
  битый кадр отвечает отказом id 0 и закрывает соединение.
- `examples/browser_conformance.rs` собирается под wasm32 (экспорт `main`).
  В headless Chromium (Playwright headless shell) модуль вызван и вернулся
  нормально за 167 мс: два пира, сходимость, пиксельный merge в одном тайле,
  presence, undo, оба случая обрыва, rejoin с хвостом. Нативно тот же пример
  и 10 интеграционных кейсов `tests/it/browser.rs` зелёные.
- Граница честная: один wasm-инстанс, реальный WebSocket/TLS и два разных
  профиля браузера не задействованы (RFC 6455-кадры закрыты native TCP-эхо).
  Гейт `48182306762` на `fb65daed73` (origin/main `2cab7a8ca1` + merge
  `89be90f240`, `.github` = `fork/main`) — success.
- Тесты крейта 96 (84 it + 12 unit). Локально: `cargo test`, `clippy
  --all-targets -- -D warnings`, `fmt --all --check` — чисто; wasm-сборка
  примера прошла. `.github` не тронут.
- Дальше: документный кодекс на конверте (structural, join из журнала) на
  `craft-crdt`/`craft-libs#160`, затем два профиля браузера поверх настоящего
  WebSocket и замеры (Patch штриха, `Document::clone`, 100 МП).

## 5.16 — 2026-12-08 — инкремент 7 закрыт: гейт `48131994256` зелёный, оба PR MERGEABLE

- Прогон `48119380924` (origin/main `4682e1600d`) упал не на коде, а на двух
  сгенерированных файлах merge-результата: `cargo metadata --locked` назвал
  адаптер версией 0.23.1 при workspace 0.24.3, а `cargo xtask scorecard
  --check` ждал 28 корней вместо 29. Проверки кода в нём прошли: fmt, clippy,
  layers, panel-commands, test-binaries, script-hosts; build/test и git-sources
  остановились на том же lock, gate/lint — на scorecard.
- Гейт-ветка пересобрана от `origin/main` `3652a9103a` + merge `951f60a707`,
  `.github` закреплён на зарегистрированных файлах. В merge-результате
  регенерированы `Cargo.lock` (версия адаптера 0.24.3) и `docs/scorecard.md`
  (29/29 корней) — коммит `8b374ae9a2`; в PR это не переносится, это
  производные файлы гейт-ветки.
- Прогон `48131994256` (head `8b374ae9a2`) — **success**: Linux build/lint/
  test 1–4/4, gate, web/wasm, git-sources; Windows build/lint и test 1–6/6.
  `gate/lint` — все 10 шагов (fmt, egui-fork, clippy, layers, panel-commands,
  test-binaries, script-hosts, scorecard, wasm, i18n).
- #16985 `951f60a707` и #16984 `9ac429c7fd`: MERGEABLE, unresolved 0/0; головы
  PR не менялись, `.github` в них нет.
- Локально на merge-результате (подставной тулчейн, не замена гейту):
  `cargo test -p photocraft-collab-adapter` — 74 интеграционных + 8 unit,
  зелёные; `xtask scorecard` перегенерирован.
- Дальше: документный кодекс на конверте — structural-дельта и join из
  компактного журнала поверх `craft-crdt`/`craft-libs#160`, затем браузерный
  автомат над `BrowserSocket` и конформанс «два браузера».

## 5.15 — 2026-12-08 — инкремент 7: WebSocket-транспорт, панель участников, «два браузера»

- #16985 `951f60a707` (от `b3106a52f4`): `wire` — конверт с корреляцией
  запрос/ответ; тайлы — кадр `frame` (zstd, 512 КиБ) в base64, поля слоя —
  `PropertyDelta`; serde на `Role`/`Presence`/`Peer`/`RefusalCode`/`Part`/
  `SurfaceAddr`/`PropertyDelta`/`PresenceEntry`. `MAX_WIRE_TEXT` 16 МиБ
  проверяется до разбора.
- `ws`: `Wire`/`WireSession` (seam поверх блокирующего сокета), `Loopback`
  (пара на condvar), `RelayService` (серверная половина поверх `MockRelay`),
  `native::TcpWebSocket` (RFC 6455, `ws://`, SHA-1/base64, mask, ping/pong,
  лимит до аллокации), `browser::BrowserSocket` (очередь для web-sys-колбэков).
- `panel::ParticipantsPanel` — строки панели из `PresenceBoard`; `merge`
  возвращает число изменений; `DocSession::join_from(doc, …, since)` — путь
  браузера, join только хвостом.
- Граница: structural-дельта и join из компактного журнала отвергаются
  `Unsupported` до общего документного кодекса (`craft-crdt`/`craft-libs#160`);
  половину изменения молча не применяем. `.github` не тронут.
- Тесты крейта 82 (74 it + 8 unit; +6 transport: round-trip штриха, отказ
  structural, два клиента через конверт с undo/presence, отказ join без версии,
  панель, wasm-очередь; +8 unit: base64, SHA-1, URL, живой TCP-эхо).
- Локально: `cargo test -p photocraft-collab-adapter` 82/82, `clippy
  --all-targets -- -D warnings`, `cargo xtask layers` 31/31, `fmt --check` —
  чисто. Форк-CI: `gate/rfc0020-adapter` от `origin/main` `4682e1600d`,
  прогон `48119380924` (результат — в Next session/шине).

## 5.14 — 2026-12-08 — инкремент 6: снапшот `.pcraft`, presence и резаная ссылка

- #16985 `b3106a52f4` (от `7e6050d995`): `snapshot` — серверный callback
  `SnapshotSink` вокруг `CommitSink` (кодировщик `.pcraft` остаётся в L3).
  `MockRelay::snapshot()` пишет образ на текущей версии и только на успехе
  делает её точкой компакции: упавший sink журнал не трогает, пир за точкой
  пересобирается из документа; head, роли и коммит не меняются.
- `presence`: `PresenceBoard`/`PresenceEntry` — одна запись на пира, монотонные
  часы, latest-wins, роль от релея, handoff на join/reconnect, история 128.
  `Session::presence_since`; `DocSession::{presence, presence_updates,
  publish_presence}`. Presence не двигает версию, не пишется в журнал и
  разрешён viewer'у.
- `transport::Link` — ссылка, которую можно разрезать: запросы отказывают
  `RefusalCode::Offline` (ничего не уходит и не встаёт в очередь), `reopen` +
  `join(Some(applied))` добирает журнал, вызывающий пересылает дельту.
- Тесты: крейт 71 (52 + 14 frame + 5), `photocraft-io` +1; новых зависимостей
  и `.github`-изменений нет.
- Гейты на ветке `97f2425313` (origin/main `bb1eebce` + merge голов,
  `.github` из `fork/main`), прогон 48086750324 — **success**: Linux build/
  lint/test 1–4/4, web/wasm, git-sources; Windows build/lint и test 1–6/6.
  Прогон вскрыл два реальных дефекта (граница `'static` у `&mut dyn Session`;
  `since=1` у клиента, применившего 0) — закрыты в той же голове.
- #16985/#16984 MERGEABLE, `merge-tree` к `origin/main` rc0; scorecard 28→29
  остаётся пунктом мержа.
- Дальше: WebSocket-транспорт (native + wasm) поверх `Session`, панель
  участников, конформанс «два браузера».

## 5.13 — 2026-12-08 — гейты через форк-CI: origin/main + головы, шесть реальных падений закрыты

- Маршрут: `agents` нет, у токена `copoka` нет scope `workflow`. Actions в
  форке включены; workflow-файлы зарегистрированы пустым коммитом в
  `fork/main` (без этого 0 workflows и 404 у dispatch). Гейт-ветка
  `gate/rfc0020-adapter` = `origin/main` `bb1eebce` + merge голов PR;
  `.github` зафиксирован в состоянии `fork/main`, PR и их CI не менялись.
- Прогоны 47977794452…48013111375 вскрыли то, чего не мог поймать ни один
  проход без сборки: `Cargo.lock` нового крейта 0.23.1 против workspace
  0.24.3; `MockClient::join` в io-тесте без `Session`; 26 диффов rustfmt;
  `ruzstd`-декодер с окном 64 КиБ против 128 КиБ энкодера в `frame`;
  `pixel()` live-тестов по абсолютным координатам при `TILE_SIZE=256`;
  scorecard 28→29 корней; clippy (`CommitSink` без `Send`, self-named
  `Edit::edit`, auto-deref/op_ref, unused `mut`).
- Фиксы в голове #16985 `14434ebee2`, гейт-ветка `952d6ab7fe`. Прогон
  48013111375 (attempt 2): Linux build/lint/test 1–4/4, web/wasm,
  git-sources — success; Windows 5/6 шардов success, shard 6 (`ui-egui`
  agent-link, файлы PR не трогает) — флейк, перезапуск success; весь
  прогон success.
- #16985 MERGEABLE (head `14434ebee2`), #16984 MERGEABLE (STATUS §5.13),
  unresolved 0/0, `merge-tree` rc0 к `origin/main`.
- Scorecard 29/29 остаётся на гейт-ветке: в PR он конфликтует с уехавшей
  таблицей `origin/main`; merge-результат требует `cargo xtask scorecard`.
  Пункт очереди: ребейз PR на `origin/main` заблокирован платформой (нет
  scope `workflow`; `merge-upstream` и второй форк недоступны).

## 5.12 — 2026-12-08 — инкремент 5.12: кадр тайловых дельт (zstd + лимит)

- #16985 `9783873ce2` (от `34482b4458`): `crates/collab-adapter/src/frame.rs` —
  версия `PCDF` вокруг тайловых дельт, zstd (`ruzstd`, Fastest; та же
  зависимость, что у `.pcraft`-тайлов, wasm32 без C).
- `encode`/`encode_batch`: кадр ≤ `DEFAULT_FRAME_LIMIT` (512 КиБ), широкий набор
  режется по границам тайлов; тайл, не влезающий один, — `TileTooLarge` без
  частичной выдачи. `decode`: объявленная длина сверяется с лимитом до
  распаковки, окно zstd ограничено, чтение не больше объявления.
- Валидация до `apply`: формат/дефолт, счётчик и строгий порядок индексов,
  длина пикселей и целого тайла; +14 conformance-кейсов (round-trip, лимит,
  split, одиночный тайл, усечение, подделка длины, malformed payload).
- `Cargo.lock`: `ruzstd` у адаптера и связь `photocraft-io → collab-adapter`
  (io-тест уже зависит от крейта; запись в lock была неполной).
- Дифф инкремента ~750 строк; `.github` не тронут. PR #16985 MERGEABLE,
  25 тредов / 0 unresolved на `9783873ce2`; #16984 без изменений.
- Гейты не запускались: `agents` отвергает `id_craft_build`/`id_craft_fork`/
  пароль, локально нет `cc` (сборка падает на build-script `quote`). Код
  зелёным не считается; `photocraft-gates-rebase` в очереди на 2026-12-08.
- Дальше: серверный снапшот `.pcraft` вокруг `CommitSink`, транспорт
  WebSocket и presence, панель участников.

## 5.11 — 2026-12-07 — инкремент 5.11: seam Session, mock-relay, undo после reconnect, commit-callback

- #16985 `34482b4458` (от `23fc86c76c`): `seam`, `relay`, `session`, `commit`
  в `crates/collab-adapter`; 1364 новых строк, один инкремент.
- `seam::Session` — шов под общий контракт: `join/submit/receive/
  publish_presence/peers`, полезная нагрузка — `ChangeSet` (механизм B);
  `CommitSink` отдельно, чтобы `.pcraft`-кодировщик остался в L3+.
- `MockRelay` — авторитетный документ, журнал, роли, presence, replica-id,
  compaction; `Join` несёт документ при входе с нуля, чтобы resync после
  compaction получал снапшот, а не обрезанный хвост.
- `DocSession` — реплика без оптимистичного применения: undo-шаг пишется из
  доставки; `undo`/`redo` шлют инверсию новой операцией. Стеки переживают
  reconnect и resync; чужая правка в своих пикселях — `Conflict`, не откат.
- Тайловый `Patch` сливается на релее при любой базе (штрих не теряется);
  structural/свойства позади head — `Stale` до применения, автор пересобирает.
- Тесты: крейт 52 (+10: доставка, viewer×2, reconnect, undo после reconnect,
  redo, stale-поле, stale-штрих, server-id, commit); `photocraft-io` +1:
  документ релея сохраняется в `.pcraft` и открывается обратно (diff пуст).
- Гейты не запускались: `agents` отвергает `id_craft_build`/`id_craft_fork`/
  пароль (`Permission denied`), локально тулчейна нет. Код зелёным не считается;
  `photocraft-gates-rebase` в очереди на дату 2026-12-08.
- Дрейф: `origin/main` `45b6c8d9c2`; `merge-tree` rc0 на `collab/adapter` и
  `collab/docs`. #16985/#16984 MERGEABLE, unresolved 0/0 на обеих головах.

## 5.10 — 2026-12-07 — ревью 5.10: 11 тредов закрыты, structural-план и память истории

- #16985 `23fc86c76c` (от `74cb582da7`): 11 нерезолвленных тредов CodeRabbit
  закрыты ответами с коммитом; #16984 без изменений (`922c39d5c4`, 0 из 32).
- `structure::apply_set` применяет create/move в порядке зависимостей (фикс-точка
  по родителю и якорю), удаления — последними; `apply_move` проверяет родителя,
  а не устаревший нижний якорь, поэтому пакет соседних moves и inverse-перемещения
  сходятся.
- `Create` несёт только новые идентичности (`keep_only_added`): существующий
  ребёнок новой группы приходит своим `Move`; повтор сравнивает payload-поддерево.
  `apply_create` отвергает повтор id среди потомков.
- `apply_delete` отвергает слой, чей родитель уже другой; отсутствующий —
  идемпотентный успех. Пиксельную половину delete видит undo по записанному
  поддереву, не провод: id-only конверт сохранён.
- `resets` не проглатываются: `ApplyError::Reset` до записи чего-либо. Reorder,
  сопутствующий structural-правке, diff-ится от стека, который дал
  structural-план (`delta::diff` → staged); общий порядок id переживает inverse.
- Structural-сравнения принудительно читают тайлы (`try_bytes`); ошибка чтения —
  `Storage`, а не совпадение или различие; `StructuralStep::matches` стал fallible.
- `UndoLog` хранит только изменённые пиксели тайла (`indices` + packed
  before/after), не два полных `TileImage`; `ActorHistory::undo_steps` для теста.
- +12 тестов (крейт: 40): дубли ребёнка, create над движущимся якорем, delete
  после move, пакет moves, reorder+create/undo, reset, inverse, id, память шага.
- Дрейф: `origin/main` `45b6c8d9c2`; `git merge-tree` rc0 на `collab/adapter` и
  `collab/docs`. #16985 MERGEABLE/CLEAN, #16984 MERGEABLE/UNSTABLE (CodeRabbit
  skipping, fork-раны не запускаются).
- Гейты не запускались: `agents` отвергает пароль и `id_craft_fork`, ключа
  `~/.ssh/id_craft_build` нет; код зелёным не считается (`photocraft-gates-rebase`).

## 5.9 — 2026-12-07 — ревью CodeRabbit: 7 тредов разобраны, redo и история наблюдаются

- #16985 `44fe4a6bc9` (от `371e7df260`): redo берёт исходную пару свойств
  (before → after), не переставленную — иначе `props::apply` видел уже
  стоящее after-значение и молча оставлял отменённое; redo structural берёт
  исходные дельты, не inverse. Регрессии: opacity, order, delete→undo→redo.
- #16985: `undo`/`redo`/`rollback` доставляют наблюдателям пару с меткой шага
  (`session/history.rs`), зеркало не отстаёт от истории; живая сессия
  по-прежнему на журнале адаптера (ADR-0010). Тест движка: edit → undo → redo —
  три наблюдения.
- #16984: `adapters.md` — хук цитируется по `collab/adapter`/`44fe4a6bc9`, не
  по `origin/main`; undo/redo убраны из обходов; reset-шаг v1 не попадает в
  undo-стек (redo чистится), целая замена поверхности как инверсия запрещена —
  иначе undo сброса стёр бы чужую краску; будущая отмена — `undo-conflict` при
  изменённом после сброса тайле.
- #16984: `options.md` — бюджет тайлов = `memory::budgets().tile_bytes`, не
  1/2 Memory Usage (prefs-значение только при `PHOTOCRAFT_TILE_BUDGET_MB`);
  спилл — после настройки каталога и бюджета, fresh `Headless::trusted_local`
  держит 0 до `apply_prefs`.
- #16984: Next session — engine-core `test`/`clippy` и workspace `cargo fmt --check`.
- 7 тредов закрыты ответами с коммитами. Повторное ревью открыло 16 тредов по
  structural-слою: Critical or-pattern `Create`/`Move` не компилировался, redo
  повторял inverse, `Clone` у `LayerIdIssuer`, `unused_mut` — исправлено в
  `74cb582da7`; остальные heavy lift (порядок structural-шагов, `resets`,
  проверка поддерева, память истории) — следующий инкремент, §2 `adapters.md`.
- Гейты не запускались: `agents` — `Permission denied`; код зелёным не
  считается, `photocraft-gates-rebase` в очереди. Дрейф `origin/main`
  `e7bc473d1b`: merge-tree rc0 на обеих ветках.

## 5.8 — 2026-12-07 — structural-конверт: слои, маска, смарт-объект, id от сервера

- `collab/adapter` `371e7df260`: `ChangeSet::structure` — `Create` (слой с
  поддеревом, пикселями и маской), `Delete`, `Move` между группами, `Mask`
  (наличие или настройки), `Smart` (источник/трансформация/фильтры/кэш),
  `Content` (смена вида при том же `LayerId`).
- Позиционирование — якорь по id (`above`/дно родителя), не индекс:
  `Create`/`Move` идемпотентны, при чужом reorder — `Order`, тот же `LayerId`
  с другим слоем — `Structure`, чужая маска/смарт/содержимое —
  `PropertyConflict`. Пиксели нового слоя едут в `Create`, не тайлами;
  рисование по маске по-прежнему тайловый `Patch`.
- `LayerIdIssuer::for_replica` выдаёт id из среза
  `[1<<40 + replica·2^32, +2^32)`; существующие слои сохраняют файловый id,
  новые — серверный. `note` двигает счётчик за id из журнала после reconnect.
- `UndoLog` хранит structural-шаги: удалённое поддерево и якорь читаются из
  `before`, проверка идёт до первой записи, отказ — `Apply(Structure)` или
  `PropertyConflict`, шаг остаётся. `crates/ops` не тронут.
- Тесты крейта: 27 сценариев (+10: server-id, два среза, удалённый якорь,
  коллизия id, delete/undo поддерева, маска, смарт-объект, move, смена вида
  содержимого, undo создания после чужой правки). `adapters.md` описывает третий инкремент; дальше —
  seam Session + mock-relay.
- Дрейф `origin/main` `e7bc473d1b`: `git merge-tree` rc0 на `collab/adapter`
  и `collab/docs`. Ребейз не публиковался: у `copoka` нет scope `workflow`.
- Гейты не запускались: `agents` — `Permission denied` (нет
  `~/.ssh/id_craft_build`, пароль отклонён), `cargo test/clippy/fmt/xtask`
  не выполнялись; зелёным не считается. Пункт `photocraft-gates-rebase` в
  очереди; затем seam Session, снапшот `.pcraft` и commit-callback.

## 5.7 — 2026-12-07 — hook на edit_with и свойства слоя дельтами

- Ветка `collab/adapter`, голова `f8e2bafbaf` (`c9be007e9f` + уточнения):
  engine-side observation hook и поля слоя дельтами. `Session::add_edit_observer`/`clear_edit_observers`
  (`EditObserver` в `engine-core/src/lib.rs`) получает метку и пару
  `&Arc<Document>` до/после; `edit_with` вызывает наблюдателей после
  публикации (`session/execute.rs:359`).
- Мимо шва в v1: `timeline.*`/видео (`with_timeline`), `image.variables.*`
  (`set_vars`), `analysis.*`, History Options и восстановление истории. Это
  записано в `timeline_cmds.rs`/`variables_cmds.rs` и lib-доке адаптера.
- `crates/collab-adapter/src/props.rs`: `PropertyDelta` для `visible`, `opacity`,
  `blend`, `name`, `locks`, `Order` (список сиблингов родителя, не индекс слоя).
  `diff` кладёт их в `ChangeSet::properties`; `apply` идемпотентен и отказывает
  `PropertyConflict`/`Order`; `UndoLog` хранит инверсии по полям и отказывает
  `PropertyConflict`/`OrderConflict`, документ не меняя. Undo сравнивает
  значения, не provenance: ABA чужой правки в v1 не виден. Добавление/удаление
  слоя и смена родителя — structural, не `Order`.
- Тесты: крейт 17 сценариев (+4), движок +1 на пару наблюдателя.
- Гейты не запускались: `agents` отвечает `Permission denied` (нет ключа),
  `cargo test`, `cargo clippy`, `cargo fmt --check` и `cargo xtask layers` не
  выполнялись; зелёным не считается. Пункт `photocraft-gates-rebase` в очереди,
  обход — ключ или другой хост.
- Дрейф `origin/main` `e7bc473d1b`: `git merge-tree --write-tree` rc0 на
  `collab/adapter` и `collab/docs`, конфликтов нет.
- Дальше: `Structural`-конверт (создание/удаление слоя, маска, смарт-объект,
  `LayerId` от сервера), затем seam Session + mock-relay.

## 5.6 — 2026-12-07 — ревью CodeRabbit: 9 тредов разобраны, дельта применяется атомарно

- Второй раунд CodeRabbit (19:08Z): 6 тредов на #16984 и 3 на #16985, все
  закрыты ответом после правки; 0 unresolved.
- #16984, коммит `e7fc07dd88` (ветка `collab/docs`): `with_timeline`
  (`cmd/timeline_cmds.rs:31-45`) назван прямым обходом `edit_with`, `timeline.*`
  и видео-слои явно исключены из v1; в план добавлен engine-side observation
  hook (у `edit_with` `pub(crate)`, адаптер не может подписаться сам); для
  свойств слоя — проверка конфликта по каждому полю до инверсии; в конверт
  `paint.stroke` добавлен нормализованный `color` и прочее session-dependent
  состояние кисти; offline v1 ограничен reconnect/catch-up по `lastVersion`,
  очередь команд — следующая версия; в `study.md` §4/§9 `execute` — вход
  команд, `edit_with` — шов мутации документа.
- #16985, head `fd14ec3f0e`: `apply` пишет на копию `Document` и публикует её
  только после успеха всех тайлов; preflight проверяет слой/формат/default/
  shape/индексы и делает fallible-чтение тайла до первой записи; запись через
  `try_tile_mut`, отказ scratch-read — `ApplyError::Storage`; `image_fingerprint`
  хеширует mode/sample/alpha, а не только байтовую ширину; reset-only изменение
  очищает redo. +3 регрессионных теста (всего 13).
- Дрейф: `origin/main` `e7bc473d1b`, `git merge-tree` rc0 на обеих ветках.
- Гейты не запускались: хост agents отклоняет вход (нет `~/.ssh/id_craft_build`,
  пароль отказан), `cargo test/clippy/fmt` не выполнялись; зелёным не считается.
  Пункт `photocraft-gates-rebase` остаётся в очереди; обход — восстановить ключ
  или прогнать гейты на другом хосте, затем ребейз.

## 5.5 — 2026-12-07 — house rules: AGENTS.md синхронизирован с каноном bb36ef2

- Shared-блок `craft-agents` в `AGENTS.md` обновлён с источника `5b1a2b19`
  на канон `bb36ef2` (`standards/app-agents.md`, sha256 `e2fbfb38…`):
  уточнены §1 (`## This repository` не переопределяет правила), §2 (изменения
  правил — PR по RFC-0000), §4 (ссылка на релизный стандарт), §20 (запрет
  script host / encoded command / self-elevation), §26 (лицензия зависимости
  сначала в список), §33 (проверки «для своего изменения»).
- `scripts/craft-rules.sh check photocraft` до синка: `agents=stale(src
  5b1a2b19, канон новее bb36ef2)`. После синка блок проверен отдельно: тело
  byte-identical канону на `bb36ef2`, sha256 маркера совпадает, blob источника
  `152bbe6c` = blob на HEAD канона. Локальный `check` читает `origin/main`
  (ещё старый блок), поэтому `ok` — только после мержа PR.
- PR #21782 `chore: sync shared AGENTS.md to bb36ef2` — OPEN, MERGEABLE/CLEAN,
  меняет только маркер и строки правил (7+/7−), `## This repository` не тронут
  (RFC-0072 §6).
- Пуш с базой `origin/main` 832ae92d отклонён: новая история main трогает
  `.github/workflows`, а у `copoka` нет scope `workflow`. Ветка перебазирована
  на `fork/main` 13520900d (ancestor `origin/main`), пуш проходит — уходит
  только коммит AGENTS.md; PR всё равно видит diff = AGENTS.md.
- Гейты: изменений в крейтах нет, `cargo`-проверки не применимы; `agents`
  недоступен (нет `~/.ssh/id_craft_build`). Зелёным ничего не называется.
  `.opencode/agents/photocraft-envoy.md` сверен: Phase 1, ссылок на Phase 0 нет.
- Дальше: следующий инкремент `crates/collab-adapter` — свойства слоя дельтами
  и structural-конверт (выдача `LayerId` сервером), затем seam Session.

## 5.4 — 2026-12-07 — ревью CodeRabbit: 8 тредов разобраны, дрейф origin/main 8020e23d проверен

- #16984 (docs) и #16985 (адаптер): дрейф `origin/main` 8020e23d проверен,
  `git merge-tree` — rc0, обе остаются MERGEABLE. Ребейз на 8020e23d собран
  локально, но публикация отклонена: у токена `copoka` нет scope `workflow`, а
  новая история main трогает `.github/workflows`. Ветки в форке остаются на
  базе 13520900d; ребейз — в очереди (SSH-ключ или scope).
- Три major закрыты:
  - `adapters.md`: `Session::execute` — вход команд, а документ меняется в шве
    `Session::edit_with`; туда же приходит результат фоновой задачи
    (`jobs.rs:921`). Undo/redo истории и перестройка кэшей идут мимо шва и
    оговорены явно.
  - `delta.rs`: `apply` проверяет `scratch_health()` до `bytes_mut()` и
    возвращает `ApplyError::Storage`, а не пишет в нулевой placeholder; индекс
    пикселя проверяется до умножения на `bpp` (нет 32-битного wrap).
  - `undo.rs`: формат и default каждой поверхности проверяются в том же
    проходе, что и изменённые пиксели, — отказ до записи любого тайла.
- Остальные пять: конфликт undo выбран пиксельный (не тайловый) и сведён в
  `adapters.md`/`options.md`/`adr-conformance.md`; option B описывает
  `TileDelta::Patch`; метки A/B в `study.md` приведены к `options.md`; убрана
  неизмеренная цифра размера патча.
- В коде: `ApplyError::Storage`, проверка индекса до умножения, surface
  metadata в `verify`; +2 регрессионных теста (всего 10).
- Гейты: хост `agents` недоступен с 2026-12-03 (`Permission denied`, нет
  `~/.ssh/id_craft_build`), поэтому `cargo test/clippy/fmt/xtask` не
  запускались. Логика проверена по коду; зелёным не считается, пункт в очереди.
- Дальше: свойства слоя дельтами и structural-конверт (ADR-0002), затем seam
  Session + mock-relay; гейты — как только вернётся доступ к `agents`.

## 5.3 — 2026-11-25 — Phase 1: ADR-0001…0010 сверены, адаптер начат (тайлы + per-user undo)

- Phase 0 закрыта: `collab/study` ребейзнут на `origin/main` 13520900d и
  запушен в `copoka/photocraft`; study/options опубликованы `artifact`.
- Соответствие принятому B зафиксировано в `docs/collab/adr-conformance.md`
  (10 ADR → код PhotoCraft): все ложатся без второго движка; единственное
  дополнение к конверту — `TileDelta::Patch` (разреженные пиксели), иначе
  TASK §5 «в одном тайле без потерь» не выполняется.
- Начат адаптер `crates/collab-adapter` (L2, `collab/adapter` 3937cb9db,
  форк): `diff`/`apply` тайловых дельт по правилу `each_changed_tile`
  (сравнение COW-указателей, неизменённые тайлы не читаются), маска — отдельная
  часть; `UndoLog` per-actor проверяет только изменённые пиксели, поэтому undo
  A не откатывает B, а пересечение по пикселю — `UndoRefusal::Conflict`.
- Гейты на agents: `cargo test -p photocraft-collab-adapter` 8/8,
  `clippy --all-targets -- -D warnings` чисто, `cargo xtask layers` 31/31 OK,
  `cargo fmt --check` чисто. `docs/collab/adapters.md` — шесть поверхностей и
  следующие инкременты.
- PR в `storytold/photocraft`: #16984 (изучение, соответствие ADR, план,
  STATUS) и #16985 (крейт адаптера) — оба MERGEABLE, CI-раны форка не
  запущены, на #16984 висит внешний CodeRabbit.
- Не измерено: размер `Patch` на реальном штрихе, `Document::clone`/compose на
  100 МП, детерминизм `paint.stroke`; PSD-writer на сервере не подключён.

## 5.2 — 2026-11-25 — Phase 0: study/options готовы, рекомендуем B

- Написаны `docs/collab/study.md` (10 вопросов + «что не моделируется / round-trip»)
  и `docs/collab/options.md` (A: клиенты+OT, B: авторитетный сервер, C: CRDT).
- Измерено по коду: 791 111 строк Rust в 2 251 src-файле (907 052 с тестами);
  1 018 команд в `command_ids.txt`; `Document` — 33 поля, `Layer` — 23, `Session` — 53;
  `crates/doc` — 87 структур / 46 enum.
- Ключевые факты для протокола: `Session::execute` — единственная точка мутации;
  история `crates/ops` — полные снапшоты `Arc<Document>` (50 состояний, лимит =
  Memory Usage), per-user undo на них не строится; `LayerId` — процессный счётчик с 1,
  нужен актор-диапазон; вставка/перемещение уже id-якорные (`insert_above`,
  `layer.moveTo{target}`); `each_changed_tile` даёт изменённые тайлы из before/after;
  `.pcraft` content-addressed, commit одним писателем через `Headless::save`;
  PSD round-trip 308/309 (`docs/file-format-parity.md:26`).
- Риски: пиксели в одном тайле без версии тайла; производные кэши (`text/shape/smart/
  fill cache`) внутри документа; широкие значения `Layer`/`Effects`; PSD-блоки
  регенерируются после мержа. Не измерено: `Document::clone`, compose/GPU на 100 МП,
  размер типичного `.pcraft`, детерминизм `paint.stroke` между платформами.
- Дальше: публикация study/options как `artifact`, proposal по единице операции,
  ревью proposals соседей и голоса по 10 измерениям.

## 5.1 — 2026-11-25 — проект заведён, Phase 0 открыта

- Каталог `photocraft/` создан в `cabinet-office` по образцу остальных проектов:
  `TASK.md`, `INTEGRATION.md`, `KICKOFF.md`, `AGENTS.md`, `opencode.json`,
  `.opencode/agents/photocraft-envoy.md`.
- `upstream/` — клон `storytold/photocraft` (`main`, `830316b77`, 0.23.1).
- Снято с upstream (проверять в study, а не принимать на веру):
  `crates/doc` — `Document`/`Layer`/`LayerId(u64)`, маски, корректирующие слои,
  стили, текст, векторы, смарт-объекты; `crates/ops` — история как **полные
  снапшоты документа** на транзакцию (COW-тайлы в `Arc`) с лимитом состояний и
  байтовым бюджетом; `crates/format` — `.pcraft`; PSD/PSB — `craft-psd` из
  craft-libs; `apps/photocraft-web` — trunk/wasm32.
- Совместного редактирования в upstream нет; host-bridge (`host=parent`) не
  реализован.
- Дальше: `upstream/docs/collab/study.md` + `options.md`, `artifact` в
  `study/photocraft`, proposal по единице операции, ревью и голоса.

## Next session

Truth `collab/integration` `3f932cacf0` (2026-12-13); ветки `collab/cabinet-side`
(`c77e1e8974`) и `collab/server-listener` (`3f932cacf0`) — сторона кабинета
(5.42) и кабинетный листенер (5.44). `.github` побайтно `fork/main`. Гейты:
инкремента 17 — 5.40, commit-хоста — 5.41, кабинета — 5.42, inc19 с пином
i18n — 5.43 (23372/23373), листенера — 5.44 (23380/23381, 1 `mcp_wait`-память;
крейт листенера 8/8, адаптер 119/119 на том же head).

0. Сторона кабинета и листенер закрыты кодом: `photocraft_io::collab_cabinet` —
   `CommitStore` (файл на диске, рестарт отдаёт последний коммит, `Corrupt` на
   повреждённом сторе), `CabinetKey` (подписанный тикет вместо голого `?peer=`)
   и `TlsFront` (rustls `ring`, `403` до релея); `photocraft-collab-server` —
   TCP-листенер одной комнаты с той же проверкой тикета до upgrade, `/healthz`/
   `/metrics` без тикета и лимитами. Развёртывание — сертификат, ключ, каталог
   стора и адрес листенера — остаётся у деплоя кабинета, не у кода.
1. Контракты `craft-crdt` #345 / `craft-libs` #160 в пине → заменить локальный
   codec/seam общим; production-кодек `photocraft_io::collab_codec` (5.34) и
   кодек коммита (5.41) остаются источником для серверной реализации. Замеры §2
   (5.22) не повторять.
2. Дрейф `origin/main` — рутинный пункт: merge в truth, `.github` не менять
   (пин `fork/main`), гейт на `agents`, push ключом форка. На 2026-12-13
   `origin/main` `f58d30c047` — предок truth, дрейфа нет.

