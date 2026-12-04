# Этап 7: Rust и стабилизация локальной alpha

Статус: завершён. Дата: 2026-12-04. Решение: [ADR-0009](../adr/0009-rust-profile-and-alpha-runtime.md).

## Результат

Локальная developer alpha для macOS 15+ Apple Silicon: PHP/Laravel и Rust через общую LSP-инфраструктуру, переносимый `.app`, проверенные ограничения и сценарии восстановления.

## Работы

- [x] Выбор PHP/Laravel/Rust-профилей по корню проекта и открытым документам.
- [x] rust-analyzer: completion/hover, определения/ссылки, диагностика, переименование с общим preview/undo; Cmd-click и история переходов.
- [x] Настройка пути rust-analyzer; установка компонента для закреплённого и системного stable toolchain.
- [x] Общий PATH для LSP/Git/PTY при запуске из Finder; диагностика `--check-tools`.
- [x] Завершение групп LSP, обнаружение падения с живыми потомками, освобождение запросов и restart.
- [x] Сценарий реального Rust-сервера на отдельном Cargo fixture без внешних dependencies.
- [x] Скрипт `.app` без путей checkout и локальная ad-hoc подпись.
- [x] Повторные проверки PHP/Laravel, редактора, recovery, терминала и Git.
- [x] Нативный smoke-тест alpha и сборка release.
- [x] Обновление README, CI, ограничений и результатов проверок.

## Проверки и результаты

- `cargo fmt --all -- --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `scripts/check_boundaries.py` — пройдены, границы 8 crates сохранены.
- `cargo test --locked --workspace`: 55 успешных тестов, 5 внешних сценариев штатно ignored. macOS watcher/PTY и проверки процессов запускались вне sandbox.
- Отдельный прогон всех 4 ignored LSP-сценариев: Phpactor, совместный PHP/Laravel, PHP-навигация с несохранёнными буферами и Rust — пройден. Phpactor index fixture построен заранее в изолированном cache. LazyGit PTY smoke — пройден отдельно. Итого 60 автоматических тестов.
- Rust 1.100.1 / rust-analyzer 1.100.1; PHP 8.5.13, Phpactor 2026.11.22.0, Laravel LSP v0.0.32. Реальный Rust-тест проверяет UTF-16, definition/hover/references/completion, двухфайловое unsaved rename, cargo check diagnostics после save, stop/restart. При старте ждёт фактических результатов индексации.
- Транспортный тест моделирует stop/drop и crash сервера, чей потомок держит stdout: запрос освобождается, потомок завершён, новый сервер работает. Сохранились проверки stale responses и отказа одного из двух серверов.
- Debug и release `.app` собраны; `codesign --verify --deep --strict` пройден. `--check-tools` из bundle с PATH `/usr/bin:/bin` обнаружил Git, PHP, Rust, Cargo и rust-analyzer. CLI-тест отдельно проверяет Cargo bin и explicit PHP path с минимальным PATH.
- Нативный UI: отдельный `StormAlpha.app` на release-бинарнике, отдельные настройки и минимальный PATH. Rust completion popup; Cmd-click call → declaration → usages; rename preview двух файлов, Apply и общая Undo — проверены.
- Нагрузка редактора: PHP-файл 100 000 строк с Unicode (3 488 861 байт), переход к концу, вставка, undo; строка 204 000 Unicode-символов (396 000 байт) — открытие и отображение. UI оставался доступен; каждый проверочный пакет действий с получением снимка завершался менее чем за 10 секунд. Это smoke-критерий, не измерение p95 ввода. Проверки PTY покрывают интенсивный вывод, scrollback 5000 строк, resize, Ctrl+C, zsh/Vim, независимые сессии и остановку jobs.
- Recovery: закрытие с несохранённым большим файлом, перезапуск release, восстановление четырёх вкладок, курсора и точного текста `// alpha recovery 😀`; shell и LSP требуют доверия заново. Автотесты дополнительно проверяют атомарность, CRLF/Unicode, конфликты внешних правок, приватность и изоляцию сессий.
- Пробный Laravel-цикл на отдельной копии fixture: F12 из view() в Blade, добавление маршрута, Save, `php artisan route:list --path=alpha` в терминале, Changes → diff в редакторе → stage hunk → commit → push в локальный bare remote. Проверочный коммит `25bd64a` появился на origin/master, рабочее дерево чистое.
- После выхода из проверочной IDE её LSP и foreground sleep завершились. Пользовательская `.local/Storm.app` в процессе проверки не закрывалась.

CI дополнен установкой rust-analyzer, реальным Rust-тестом и упаковкой debug `.app`. Команды выполнены локально; результат удалённого CI после push отдельно не проверялся.

## Границы проверки

Это локальная alpha, не обещание равенства PhpStorm. Короткий пробный рабочий цикл проверяется на fixture; длительная ежедневная эксплуатация и большие реальные проекты требуют последующих наблюдений. Метрики smoke-теста — наблюдения конкретного запуска, не гарантии задержек.

## Исправление упаковки LSP и иконка (2026-12-04)

- Phpactor и Laravel LSP включаются в обе `.app`, с проверкой SHA-256 и manifest версий. Решение: [ADR-0010](../adr/0010-bundled-php-language-servers.md).
- Поиск ресурсов относительно executable; перенос папки приложения не требует настройки путей. Explicit settings/env сохраняют приоритет. PHP остаётся системным.
- Добавлена красная молния на тёмно-серой плитке. PNG-исходник и prompt сохранены в `crates/storm-app/assets/app-icon/`; размеры 16–1024 px собираются в ICNS и подключаются через CFBundleIconFile.
- Проверки исправления: fmt, Clippy workspace/all-targets, границы 8 crates; 20 затронутых unit/integration-тестов и реальный PHP/Laravel-тест из ресурсов `.app` — пройдены. CLI-регрессия проверяет перенос bundle и приоритет overrides. Нативный запуск отдельной перенесённой `.app` с пустыми настройками и минимальным PATH показал `Phpactor ready · Laravel ready`. SHA-256 ресурсов, подпись bundle и отрендеренный ICNS проверены. Обе локальные сборки обновлены без остановки пользовательского окна.
