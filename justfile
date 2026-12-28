# Yardsort task runner. `just` lists everything; recipes run from the repo root.

set windows-shell := ["pwsh", "-NoLogo", "-Command"]

# List available recipes
default:
    @just --list --unsorted

# --- run ------------------------------------------------------------------------------------

# Install dependencies (JS packages + Rust crates)
setup:
    bun install
    cd packages/remote-client && bun install
    cd apps/mobile && bun install
    cargo fetch

# Run the app with hot reload. `ys` is built first: the app finds it next to its own binary.
dev:
    cargo build -q -p yardsort-cli
    bun tauri dev

# Run the app forcing a terminal renderer: webgl or dom
dev-renderer $YARDSORT_RENDERER:
    cargo build -q -p yardsort-cli
    bun tauri dev

# Run the frontend alone in a browser tab (no Rust core; terminals won't work)
web:
    bun run dev

# The `ys` command-line client, against whatever profile the arguments name
cli *args:
    cargo run -q -p yardsort-cli -- {{args}}

# --- check ----------------------------------------------------------------------------------

# Formatting, lints, types and all tests. (CI additionally runs `bindings-check`.)
check: fmt-check lint typecheck test

# All tests, Rust, frontend, the protocol client and the phone app
test: test-rust test-web test-client test-mobile

# Rust tests (also regenerates src/lib/bindings.ts)
test-rust *args:
    cargo test --workspace {{ args }}

# Frontend tests
test-web *args:
    bun run test {{ args }}

# The TypeScript protocol client's tests (packages/remote-client), against a real server and host it starts with Cargo
test-client *args:
    cd packages/remote-client && bun install --frozen-lockfile && bun test {{ args }}

# The phone app's tests (apps/mobile): its logic against a real server with Bun, its screens with Jest
test-mobile:
    cd apps/mobile && bun install --frozen-lockfile && bun run test

# Frontend tests in watch mode
test-watch:
    bun run test:watch

# Lint Rust (clippy, warnings are errors), the frontend and the phone app (eslint)
lint:
    cargo clippy --workspace --all-targets -- -D warnings
    bun run lint
    cd apps/mobile && bun install --frozen-lockfile && bun run lint

# Clippy the PTY crates for Windows from any OS (`yardsort-core` and the app bundle SQLite, which
# needs the MSVC toolchain to compile; CI covers those on real Windows)
lint-windows:
    bun run lint:windows

# Typecheck the frontend, the protocol client and the phone app
typecheck:
    bun run typecheck
    cd packages/remote-client && bun install --frozen-lockfile && bun run typecheck
    cd apps/mobile && bun install --frozen-lockfile && bun run typecheck

# Format everything
fmt:
    cargo fmt --all
    bun run format

# Check formatting without changing files
fmt-check:
    cargo fmt --all -- --check
    bun run format:check

# Regenerate TypeScript bindings from the Rust commands
bindings:
    bun run bindings

# Fail if regenerated bindings differ from what is staged/committed — run before pushing
bindings-check: bindings
    git diff --exit-code -- src/lib/bindings.ts

# --- server ---------------------------------------------------------------------------------
# The Yardsort server's local environment: PostgreSQL and a throwaway ZITADEL in Docker, the
# server on this machine. See crates/server/dev/compose.yaml.

# Start PostgreSQL and ZITADEL, and give ZITADEL the server's app (writes crates/server/dev/server.env.local)
server-up:
    bun scripts/server-dev.mjs up

# Run the server against them, at http://127.0.0.1:8787
server-run:
    bun scripts/server-dev.mjs run

# Sign a pretend device in to a server through the browser: developer@yardsort.test / Yardsort-dev-1 locally
server-sign-in *args:
    cargo run -q -p yardsort-server --example sign-in -- {{ args }}

# Pair a pretend phone with a host (`phone [SERVER] CODE`), or be a pretend host (`host [SERVER]`)
server-pair *args:
    cargo run -q -p yardsort-server --example pair -- {{ args }}

# The same pretend phone in TypeScript, through packages/remote-client: `[SERVER] CODE`, or `devices [SERVER]`
client-pair *args:
    cd packages/remote-client && bun install --frozen-lockfile && bun tools/pair.ts {{ args }}

# --- phone app ------------------------------------------------------------------------------
# apps/mobile, an Expo app. iOS builds need macOS with Xcode; see apps/mobile/README.md.

# Build the development app, install it on a phone plugged into this Mac, and serve its code
mobile-ios:
    cd apps/mobile && bun install --frozen-lockfile && bun run ios

# Get a TestFlight build ready on this Mac, and open it in Xcode to archive and upload (apps/mobile/README.md)
[macos]
mobile-testflight:
    cd apps/mobile && bun install --frozen-lockfile && APP_VARIANT=release YARDSORT_VERSION="$(bun scripts/version.ts)" YARDSORT_BUILD_NUMBER="$(date -u +%y%m%d.%H%M)" bunx expo prebuild --platform ios --clean && open ios/*.xcworkspace

# Build the development app onto an Android emulator or a phone over USB. Needs the Android SDK and JDK 17.
mobile-android:
    cd apps/mobile && bun install --frozen-lockfile && bun run android

# Serve the app's code to a development build already installed on the phone
mobile-start:
    cd apps/mobile && bun install --frozen-lockfile && bun run start

# Build the terminal's page into the app, after changing it or the versions of xterm.js it uses
mobile-terminal-page:
    cd apps/mobile && bun install --frozen-lockfile && bun scripts/terminal-page.ts

# The server's tests, with its PostgreSQL half against the local database
server-test *args:
    bun scripts/server-dev.mjs test {{ args }}

# Build the server's container image, yardsort-server:dev (crates/server/Dockerfile)
server-image:
    bun scripts/server-dev.mjs image

# Run that image against the containers and sign in through ZITADEL with no browser, then revoke the account from inside the image (Linux)
server-e2e:
    bun scripts/server-dev.mjs e2e

# Stop the containers, keeping what is in them
server-down:
    bun scripts/server-dev.mjs down

# Stop the containers and forget everything in them: accounts, devices, ZITADEL's setup
server-reset:
    bun scripts/server-dev.mjs reset

# --- build ----------------------------------------------------------------------------------

# Build installers for this OS (target/release/bundle/), with `ys` inside
build: sidecar
    bun tauri build --config src-tauri/tauri.bundle.conf.json

# Build only the given bundle types, e.g. `just bundle deb` or `just bundle appimage,deb`
bundle types: sidecar
    bun tauri build --config src-tauri/tauri.bundle.conf.json --bundles {{ types }}

# Build `ys` in release mode where the bundler picks it up (src-tauri/binaries/)
sidecar:
    bun scripts/sidecar.mjs

# Debug build of the app, no installers
build-debug:
    bun tauri build --debug --no-bundle

# Cut a release: bump the version, commit, tag and push; CI builds and publishes it (docs/releasing.md)
[unix]
release version:
    scripts/release.sh {{ version }}

# --- measure --------------------------------------------------------------------------------

# Terminal rendering benchmarks (see docs/design/07-terminal-benchmarks.md)
[unix]
bench:
    scripts/bench/run.sh

# --- ci & housekeeping ----------------------------------------------------------------------

# Latest CI runs
ci:
    gh run list --limit 5

# Follow the most recent CI run until it finishes
ci-watch:
    gh run watch "$(gh run list --limit 1 --json databaseId -q '.[0].databaseId')" --exit-status

# Download the latest nightly installers of main into ./artifacts. `gh workflow run installers.yml` builds them now.
ci-artifacts:
    gh run download --pattern "yardsort-*-$(gh run list --workflow installers.yml --branch main --status success --limit 1 --json headSha -q '.[0].headSha')" --dir artifacts

# Run the website (website/) with hot reload
site-dev:
    cd website && bun install && bun run dev

# Build the website as static files in website/out
site-build:
    cd website && bun install && bun run build

# Lint, typecheck and build the website, as CI does
site-check:
    cd website && bun install --frozen-lockfile && bun run lint && bun run typecheck && bun run build

# Remove build output (Rust target, frontend dist, downloaded artifacts)
[unix]
clean:
    cargo clean
    rm -rf dist artifacts

# Remove build output (Rust target, frontend dist, downloaded artifacts)
[windows]
clean:
    cargo clean
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue dist, artifacts
