# exa-core

Общая модульная Rust-библиотека (`crate-type = ["rlib"]`) для экосистемы плагинов **Exa*** под **Pumpkin MC** (`pumpkin:plugin@0.2.1`, `wasm32-wasip3` / WASI Preview 3 Async ABI).

> Это **не** отдельный `.wasm`-плагин для сервера — `exa-core` подключается в `Cargo.toml` каждого плагина и компилируется внутрь его итогового `.wasm`.

## Модули и Cargo features

По умолчанию включён только базовый слой (`default = []`). Подключайте только нужные фичи, чтобы конечный `.wasm` легко укладывался в лимит **5 МБ** Pumpkin Market:

| Фича | Что включает |
| :--- | :--- |
| *(база)* | `ExaUuid` (zero-alloc `u128`), `PermRegistry`, `PluginFs` (атомарная запись через `*.tmp`, append, fallback), `CooldownMap`, `PendingMap`, `KeyedTasks`, `parse_duration` / `format_duration`, `ExaError` |
| `text` | `ExaPrefix`, `legacy()`, `clickable_url()`, `clickable_command()`, `ChatPaginator`, `format_compact()`, `format_bytes()`, `progress_bar()` |
| `config` | `JsonConfig<T>`: авто-миграция схемы, `.broken`-бэкап при битом JSON, `reload()` |
| `storage` | `DirtyStore<T>`, `ShardedPlayerStore<T>` (`players/<uuid>.json`), `NdjsonLog<T>` (append-only) |
| `i18n` | `I18n` (строки + массивы `tr_list`/`tr_lore` + авто-миграция ключей) + `PlayerLocaleStore` |
| `nbt` | `SerializableNbtTree` + `ItemSnapshot` (`to_nbt`/`from_nbt` для инвентарей и бэкапов) |
| `gui` | `GuiManager` (in-place diff-патчинг без сброса курсора, защита от гонок закрытия, fast-path при 0 окон), `ConfirmScreen`, `PagedListScreen`, `Pagination` |
| `chat_prompt` | `ChatPromptManager`: ожидание ввода в чат из GUI с таймаутом и словом `cancel` |
| `commands` | `ExaCommandKit`: `about`, `help`, `reload`, `lang` (с автодополнением), `checkupdate`, хелперы аргументов (`get_arg_*`) |
| `ipc` | `ExaIpcRouter` + `call`/`notify` поверх `pumpkin:plugin/ipc` |
| `updater` | `GitHubUpdater`: асинхронная проверка релизов через `wasi-fetch = "0.2"` (`wasi:http@0.3.0`) |
| `app` | `ExaAppBuilder` / `ExaApp`: единая сборка инфраструктуры `on_load` / `on_unload` |
| `full` | Все фичи выше |

## Правила среды Pumpkin v0.2.x

1. **Async ABI / Reentrancy:** никогда не держите `MutexGuard`, `RwLockGuard` или `&mut` через `.await`. В `exa-core` методы `JsonConfig`, `DirtyStore` и `GuiManager` используют паттерн «Snapshot / Mutate-then-IO», освобождая блокировки до операций ввода-вывода и `.await`.
2. **Права (Permissions):** все ноды обязаны начинаться строго с `<PluginMetadata.name>:<node>` (с учётом регистра). Используйте единую константу `ExaMeta` и `PermRegistry`.
3. **Capabilities и безопасность (Песочница Pumpkin #4948/#4950):**
   - Сервер запрашивает права поэлементно (Least Privilege) и кэширует решения по SHA-256 хешу артефакта.
   - Запрашивайте в `PluginMetadata::permissions` только реально нужные права:
     - `fs.read.data` / `fs.write.data` — для `config`, `storage`, `i18n`
     - `http.outbound` — для `updater`
   - **Graceful Fallback:** если оператор сервера отклонил часть прав (например, запретил сеть, но разрешил ФС), библиотека не паникует и не крашит сервер — `PluginFs` переходит в in-memory режим, а `GitHubUpdater` корректно сообщает о недоступности сети.

## Обязательный шаблон для конечных плагинов (`Cargo.toml`)

Cargo игнорирует `[profile.release]` внутри библиотечных `rlib`-крейтов, поэтому обязательно добавляйте эти флаги в `Cargo.toml` каждого конечного плагина:

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
exa-core = { git = "https://github.com/zhevonez/exa-core", features = ["config", "i18n", "commands"] }
pumpkin-plugin-api = { git = "https://github.com/Pumpkin-MC/Pumpkin" }

[profile.release]
lto = true
opt-level = "s"
codegen-units = 1
strip = "symbols"