# Syntax example only; this file is not built by the tests.
FROM php:8.5-cli AS runtime
ARG APP_ENV=local
ENV APP_NAME="Storm IDE"
WORKDIR /app
COPY . .
RUN echo "$APP_NAME" && php --version
EXPOSE 8000
CMD ["php", "artisan", "serve"]
