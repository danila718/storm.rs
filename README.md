# storm.rs

Нативная IDE на Rust с GPUI и GPUI Kit. Реализован сквозной прототип для macOS: редактирование PHP, дополнение через Phpactor, PTY-терминал и Git status/diff в одном окне.

## Репозиторий и коммиты

Основная ветка — `master`, remote `origin` — `git@github.com:danila718/storm.rs.git`.

Каждый завершённый этап фиксируется отдельным коммитом. Внутри этапа коммиты создаются по законченным, проверенным частям работы. Правила для дальнейшей разработки сохранены в [AGENTS.md](AGENTS.md).

## Запуск

Нужны macOS 15+ и Xcode Command Line Tools. Rust 1.100.1 закреплён в `rust-toolchain.toml`; rustup устанавливает его при первом запуске Cargo.

```sh
cargo run --locked
```

Можно передать каталог проекта:

```sh
cargo run --locked -- .
```

GPUI Kit 0.12.0 подключает GPUI 0.3.15 и включает `runtime_shaders`. Локальная сборка проверена на Apple Silicon с Command Line Tools без полного Xcode.

## Что работает

- Главное окно с боковой панелью проекта, центральной областью и нижними вкладками Terminal / Git.
- Выбор папки проекта через системный диалог.
- Палитра команд, горячие клавиши и системное меню macOS.
- Светлая и тёмная темы, изменение размеров и скрытие панелей.
- Сохранение темы, размеров, видимости и выбранной нижней панели между запусками.
- Настройки JSON, фоновые атомарные записи и файловые логи.

- Один редактируемый UTF-8-файл до 5 MiB: подсветка PHP/Rust, номера строк, undo/redo, dirty state.
- Атомарное сохранение с проверкой внешнего изменения. Закрытие и переключение требуют сохранить текущие правки.
- Семантическое дополнение PHP через настоящий Phpactor; ручной вызов и автоматическое дополнение при вводе.
- Одна оболочка в PTY, cwd проекта, ANSI-цвета, ввод, Ctrl+C, resize, прокрутка, вставка.
- Git status и diff выбранного файла; обновление после сохранения и каждые три секунды.

Сначала откройте проект и нажмите **Trust project & start tools**. Эта команда разрешает запуск shell, Git и языкового сервера в текущем проекте. Открытие папки само по себе инструменты не запускает. Затем откройте файл через Cmd+P.

Это второй этап, а не готовая IDE: дерево, вкладки, watcher и восстановление — этап 3; полноценные терминальные сессии — этап 4; Laravel LSP, диагностика и навигация — этап 5; stage/commit/ветки — этап 6. Сейчас закрытие несохранённого документа блокируется до сохранения или undo; принудительное завершение приложения ещё не восстанавливает текст.

## PHP и Phpactor

Для установки закреплённой версии сервера в проект:

```sh
python3 scripts/install_phpactor.py
```

Скрипт загружает официальный Phpactor 2026.11.22.0 и проверяет SHA256. Файл остаётся в игнорируемой `.local/tools/phpactor.phar`. PHP нужен отдельно; для этой машины установлен Homebrew `php@8.5` (8.5.13). Node.js и Composer для PHAR не нужны.

Пример запуска с путями:

```sh
STORM_PHP=/opt/homebrew/opt/php@8.5/bin/php \
STORM_PHPACTOR="$PWD/.local/tools/phpactor.phar" \
cargo run --locked -- /absolute/path/to/project
```

Пути также можно задать в JSON-настройках полями `php_executable` и `phpactor_executable`. Настройки имеют приоритет над окружением; без них используются `php` и `phpactor` из PATH. Команда **Restart Phpactor** повторно подключает сервер, не перезапуская работающий терминал.

Дополнение вызывается через **Complete** или Ctrl+Alt+Space. Прототип поддерживает обычные completion edits одного документа; snippets, auto-import с дополнительными правками и completion resolve оставлены этапу 5. Семантика Laravel пока не подключена.

Терминал: Cmd+V — вставка до 64 KiB, Cmd+C — копия видимого экрана, Ctrl+C — прерывание. Выделение мышью и IME ещё не реализованы. История ограничена 2000 строками; скрытие панели сохраняет процесс. **Restart terminal** завершает текущую оболочку и запускает новую.

Git: два символа перед путём обозначают index/worktree. При наличии рабочих изменений показывается рабочий diff, иначе staged diff. Панель пока только читает репозиторий; Git-команды можно выполнять в терминале.

## Команды

| Действие | Сочетание по умолчанию |
| --- | --- |
| Открыть проект | Cmd+O |
| Открыть файл | Cmd+P |
| Сохранить | Cmd+S |
| Дополнить PHP | Ctrl+Alt+Space |
| Доверить проекту запуск инструментов / перезапустить Phpactor | Cmd+Alt+R |
| Обновить Git | Cmd+Alt+G |
| Перезапустить терминал | Cmd+Alt+Backspace |
| Палитра команд | Cmd+Shift+P |
| Показать / скрыть проект | Cmd+B |
| Показать / скрыть нижнюю панель | Cmd+J |
| Терминал | Ctrl+` |
| Git | Cmd+Shift+G |
| Сменить тему | Cmd+Alt+T |
| Выйти | Cmd+Q |

В палитре работают поиск, стрелки и Enter. Escape сначала очищает запрос, затем закрывает палитру.

## Настройки и логи

На macOS настройки находятся в `~/Library/Application Support/storm/settings.json`, логи — в `~/Library/Logs/storm/`. Файл настроек создаётся при первом открытии окна. Логи ротируются ежедневно; сохраняются последние семь файлов.

Параметры настроек: `theme` (`dark` / `light`), `font_size` (10–28), `sidebar_visible`, `sidebar_width` (180–480), `bottom_visible`, `bottom_height` (120–600), `bottom_panel` (`terminal` / `git`). Отсутствующие параметры получают значения по умолчанию.

Переопределения клавиш задаются в `keybindings`:

```json
{
  "schema_version": 1,
  "theme": "dark",
  "keybindings": {
    "open_project": "cmd-shift-o",
    "command_palette": "cmd-shift-p"
  }
}
```

Настройки читаются при запуске. Перед ручным изменением файла следует закрыть приложение: открытое окно сохраняет собственное текущее состояние. Повреждённый файл, неизвестные поля, несовместимая версия схемы и некорректные значения приводят к понятной ошибке запуска; исходный файл сохраняется.

Для проверки конфигурации без окна:

```sh
cargo run --locked -- --check-config
```

`STORM_DATA_DIR` переопределяет корень настроек и логов абсолютным путём. Для изолированного запуска из корня репозитория:

```sh
STORM_DATA_DIR="$PWD/.local/manual" cargo run --locked
```

Уровень логирования задаётся стандартной переменной `RUST_LOG`, например `RUST_LOG=info`.

## Локальная оболочка .app

Для запуска через Finder и проверки нативного UI можно обернуть уже собранный бинарный файл:

```sh
cargo build --locked -p storm-app
python3 scripts/dev_app.py
open .local/Storm.app
```

Этот вспомогательный bundle хранится в игнорируемой `.local/`, использует отдельные настройки `.local/dev-data/`, подключает локальный PHAR и Homebrew PHP 8.5 при их наличии и обновляется повторным запуском скрипта после сборки. Перед обновлением bundle закройте его окно. Подписание, notarization и упаковка для распространения относятся к этапу стабилизации.

## Структура

| Crate | Ответственность |
| --- | --- |
| `storm-app` | Окно, команды, меню, темы, палитра и логирование |
| `storm-core` | Общие типы, настройки и идентификаторы команд |
| `storm-platform` | Системные каталоги, настройки, ограниченный захват subprocess |
| `storm-project` | Открытие проекта, загрузка и сохранение файла |
| `storm-editor` | Документ и адаптер GPUI Kit Editor |
| `storm-lsp` | Stdio JSON-RPC, Phpactor и completion |
| `storm-terminal` | PTY, оболочка, alacritty_terminal, ограниченные очереди |
| `storm-git` | Read-only status/diff через системный Git |

GPUI-представления терминала/Git и мост CompletionProvider находятся в `storm-app`; сервисы от GUI не зависят.

## Проверки

```sh
cargo fmt --all -- --check
python3 scripts/check_boundaries.py
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked -p storm-app
```

Проверка границ анализирует граф зависимостей для Apple Silicon: сервисные crates не должны зависеть от GPUI даже транзитивно. В GitHub Actions те же проверки описаны в [CI workflow](.github/workflows/ci.yml).

Тесты проверяют настройки и CLI, конфликт сохранения, CRLF/Unicode, LSP framing/UTF-16, диапазон completion edit, реальные Git status/diff и PTY с resize/Ctrl+C. Тест настоящего сервера запускается отдельно:

```sh
STORM_PHP=/opt/homebrew/opt/php@8.5/bin/php \
STORM_PHPACTOR="$PWD/.local/tools/phpactor.phar" \
cargo test --locked -p storm-lsp real_phpactor_completion -- --ignored
```

Обычный CI не требует установленного Phpactor. Workflow запускается на push и pull request; результаты доступны в [GitHub Actions](https://github.com/danila718/storm.rs/actions).

## План и решения

- [Индекс документации](.ai/README.md).
- [ADR-0001: архитектура](.ai/adr/0001-ide-architecture.md).
- [План первой версии](.ai/plans/0001-mvp-implementation.md).
- [Результаты первого этапа](.ai/plans/0002-app-foundation.md).

- [ADR-0002: контракты прототипа](.ai/adr/0002-prototype-integration.md).
- [Результаты второго этапа](.ai/plans/0003-vertical-prototype.md).
