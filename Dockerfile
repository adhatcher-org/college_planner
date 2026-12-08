FROM node:26-alpine AS frontend-build
WORKDIR /src/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
COPY frontend/ ./
RUN npm run build

FROM rust:1.97-bookworm AS backend-build
WORKDIR /src/backend
COPY backend/Cargo.toml backend/Cargo.lock ./
COPY backend/src ./src
COPY backend/migrations ./migrations
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 999 app && useradd --system --uid 999 --gid app --home /app app \
    && mkdir -p /app/backend /logs /config \
    && chown -R app:app /app /logs /config
WORKDIR /app/backend
COPY --from=backend-build /src/backend/target/release/college-planner /usr/local/bin/college-planner
COPY --from=frontend-build /src/frontend/dist ./static
USER app
EXPOSE 8000
HEALTHCHECK --interval=30s --timeout=5s --retries=3 CMD ["college-planner", "healthcheck"]
# Database migrations run at startup, before the server begins listening.
CMD ["college-planner"]
