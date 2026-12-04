# Rust fixture для alpha

Cargo crate без сторонних dependencies. `src/lib.rs` вызывает функцию из `greeting.rs` с Unicode-строкой.

```sh
rustup component add rust-analyzer rust-src
cargo test --locked -p storm-lsp --test rust -- --ignored --nocapture
```

Тест копирует fixture во временный каталог, запускает Rust-профиль, ждёт индексации и проверяет definition, hover, references, completion, переименование в двух несохранённых документах, диагностику cargo check после сохранения и повторный запуск. Исходный fixture не меняется.

В IDE откройте эту папку и доверьте проекту запуск инструментов. Cmd-click на `greet` в вызове открывает объявление, на объявлении — usages. Переименование доступно по Shift+F2 с предпросмотром. Для диагностики типов сохраните файл. Установите компоненты для toolchain проекта; переопределение пути: `rust_analyzer_executable` в settings.json или `STORM_RUST_ANALYZER`.
