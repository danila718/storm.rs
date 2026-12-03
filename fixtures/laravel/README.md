# Laravel fixture для этапа 5

Небольшое приложение для воспроизводимой проверки двух настоящих языковых серверов. Зависимости закреплены в `composer.lock`; `vendor`, runtime-кэш и storage не коммитятся. Node.js не нужен.

Из корня storm.rs:

```sh
python3 scripts/install_phpactor.py
python3 scripts/install_laravel_lsp.py
mkdir -p fixtures/laravel/bootstrap/cache fixtures/laravel/storage/framework/views fixtures/laravel/storage/framework/cache fixtures/laravel/storage/logs
php .local/tools/composer.phar install --working-dir=fixtures/laravel --no-scripts --no-plugins --no-interaction --prefer-dist
STORM_PHP="$(command -v php)" \
STORM_PHPACTOR="$PWD/.local/tools/phpactor.phar" \
STORM_LARAVEL_LSP="$PWD/.local/tools/laravel-lsp.phar" \
cargo test -p storm-lsp --test laravel -- --ignored --nocapture
```

Composer требуется только для установки зависимостей этого Laravel-приложения. В примере предполагается локальный [официальный Composer PHAR](https://getcomposer.org/download/) в `.local/tools/composer.phar`; можно использовать уже установленный `composer`. На текущей машине PHP находится в `/opt/homebrew/opt/php@8.5/bin/php`.

`scenarios.php` проверяет route/view/config/translation, отношения и local scope. `resources/views/welcome.blade.php` использует компонент `alert`. Тесты переименования/code actions строят и проверяют правки в памяти; исходные файлы остаются неизменными. Для ручной проверки откройте эту папку в IDE, нажмите **Trust project & start tools**, затем используйте меню **Code**.
