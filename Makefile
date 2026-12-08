BACKEND_DIR := backend
FRONTEND_DIR := frontend

.PHONY: install update check build test coverage lint typecheck format security dependency-check pr-check docker-build docker-up docker-down run clean

install:
	cd $(BACKEND_DIR) && cargo fetch
	cd $(FRONTEND_DIR) && npm install

update:
	cd $(BACKEND_DIR) && cargo update
	cd $(FRONTEND_DIR) && npm update

check:
	cd $(BACKEND_DIR) && cargo fetch --locked
	cd $(FRONTEND_DIR) && npm ci
	$(MAKE) lint
	$(MAKE) typecheck
	$(MAKE) test
	$(MAKE) coverage
	$(MAKE) security
	$(MAKE) dependency-check
	$(MAKE) pr-check
	docker build --file Dockerfile --tag app-ci:check .

build:
	cd $(BACKEND_DIR) && cargo build --release --locked
	cd $(FRONTEND_DIR) && npm run build

test:
	cd $(BACKEND_DIR) && cargo test --locked
	cd $(FRONTEND_DIR) && npm run test

# Backend coverage needs cargo-llvm-cov: cargo install cargo-llvm-cov
coverage:
	cd $(BACKEND_DIR) && cargo llvm-cov --locked --summary-only
	cd $(FRONTEND_DIR) && npm run coverage

lint:
	cd $(BACKEND_DIR) && cargo fmt --check
	cd $(BACKEND_DIR) && cargo clippy --locked --all-targets -- -D warnings
	cd $(FRONTEND_DIR) && npm run lint

typecheck:
	cd $(FRONTEND_DIR) && npm run typecheck

format:
	cd $(BACKEND_DIR) && cargo fmt
	cd $(FRONTEND_DIR) && npm run format

# Needs cargo-audit: cargo install cargo-audit
security:
	cd $(BACKEND_DIR) && cargo audit
	cd $(FRONTEND_DIR) && npm run audit

dependency-check:
	cd $(BACKEND_DIR) && cargo metadata --locked --format-version 1 > /dev/null

pr-check:
	python3 scripts/pr_review.py

docker-build:
	docker compose build

docker-up:
	docker compose up -d

docker-down:
	docker compose down

run:
	cd $(BACKEND_DIR) && cargo run

clean:
	rm -rf $(BACKEND_DIR)/target
	rm -rf $(FRONTEND_DIR)/dist $(FRONTEND_DIR)/coverage
