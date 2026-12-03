# Darcula Contrast

`Darcula_Contrast.icls` — исходная схема, предоставленная пользователем. `darcula-contrast.json` — её встроенное представление для GPUI Kit. При запуске PhpStorm и исходный файл в Documents не требуются. Цвета применяются в тёмном режиме; светлый режим использует штатную палитру Kit.

Экспорт `.icls` содержит только отличия от `parent_scheme="Darcula"`. Родительские значения сверены с ресурсами установленного PhpStorm: `DefaultColorSchemesManager.xml` (Darcula) и `colorScheme/PhpDarcula.xml`. В проект перенесены значения цветов, исходники приложения не копируются.

| Категория | Цвет | Источник |
| --- | --- | --- |
| Фон / текст | `#1e1f22` / `#a9b7c6` | TEXT из `.icls` |
| Текущая строка | `#2b2d30` | CARET_ROW_COLOR |
| Номера строк / активный | `#4e5157` / `#9da0a8` | LINE_NUMBERS_COLOR / LINE_NUMBER_ON_CARET_ROW_COLOR |
| Направляющие | `#313438` | INDENT_GUIDE |
| Выделение / курсор | `#214283` / `#bbbbbb` | Родительская Darcula |
| Ключевые слова | `#cc7832` | DEFAULT_KEYWORD |
| Строки / числа | `#6a8759` / `#6897bb` | DEFAULT_STRING / DEFAULT_NUMBER |
| Объявления функций и вызовы методов | `#ffc66d` | Цвет функций/методов Darcula |
| Вызовы обычных функций / имена типов | `#a9b7c6` | Основной текст Darcula |
| Переменные / свойства | `#9876aa` | PHP_VAR / DEFAULT_INSTANCE_FIELD |
| Комментарии / PHPDoc | `#808080` / `#629755` (курсив) | DEFAULT_LINE_COMMENT / DEFAULT_DOC_COMMENT |

PHP-запросы в `../queries/php.scm` задают синтаксические категории для общей палитры. Они используются и для PHP внутри Blade. Объявления функций, статические вызовы (`Route::get`) и цепочки методов (`->name`, `?->profile`) выделены цветом методов. Обычные вызовы функций, например `view()`, сохраняют основной цвет текста. Проверки сервера независимо показывают диагностику.

GPUI Kit не имеет полного соответствия всем атрибутам JetBrains. Эффекты инспекций, семантическая классификация ссылок, оформление breadcrumbs, шрифты и интервалы из `.icls` не переносятся этим адаптером. Изменение `.icls` само по себе не регенерирует JSON; полноценный импортёр тем здесь не реализован.

Грамматики: JSON встроен в Kit; YAML и Bash включены его Cargo features; [Dockerfile/Containerfile](https://github.com/wharflab/tree-sitter-containerfile) закреплён на 0.9.2, [dotenv](https://github.com/pnx/tree-sitter-dotenv) — на ревизии `4c9b86bcb61e3dac3225535f6eaf23487a66337f`. Сборка использует готовые C-парсеры через Rust bindings, Node.js не нужен.
