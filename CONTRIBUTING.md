# Contributing

Thanks for wanting to help. Bug reports, fixes, and focused improvements are welcome.

## Development setup

Requirements:

- Windows 11 (or Windows 10 x64)
- Rust stable with the MSVC toolchain (`rustup target add x86_64-pc-windows-msvc`)
- Node.js 22+
- Microsoft Edge WebView2 Runtime (preinstalled on Windows 11)
- WebView2 and the C++ build tools from Visual Studio Build Tools for the Tauri build

Commands:

```powershell
npm install
npm run tauri dev
```

Build installer and portable zip:

```powershell
npm run tauri build
pwsh -File scripts/build-portable.ps1
```

Run tests:

```powershell
npm test          # frontend (vitest)
cd src-tauri
cargo test        # Rust unit + integration tests
```

## Code layout

```
src/                         React + TypeScript frontend (one page)
  App.tsx                    page shell, toggle flow, settings
  api.ts                     typed wrappers over Tauri invoke
  components/                Dashboard, ProviderPanel, HowTo, Onboarding, Sidebar, Settings, Toggle
  styles.css, theme.ts       Fluent-style styling, theme/accent/density
src-tauri/src/
  lib.rs                     Tauri builder, plugins, command registration
  main.rs                    entry point
  commands.rs                #[tauri::command] handlers
  config.rs                  AppConfig, profiles, load/save
  engine.rs                  ON/OFF state machine, crash recovery, port fallback
  secrets.rs                 Credential Manager wrapper
  journal.rs                 crash journal (record before write)
  models.rs                  model mapping
  clients/                   config writer: claude_desktop.rs
  proxy/                     axum HTTP server, passthrough, SSE, translation
  tray.rs                    tray menu and events
  error.rs                   error type
src-tauri/tests/             integration tests and recorded fixtures
docs/                        background report and docs
```

## Guidelines

- Keep the app offline and self-contained: no telemetry, no update checks, no remote assets.
- Never log or store API keys, proxy tokens, or request/response bodies.
- Keep the proxy bound to loopback and keep host + bearer-token checks on every route.
- Every change to a client config file must be journaled first and must be restorable byte-for-byte.
- Add or update tests for behavior changes: `cargo test` for Rust, `npm test` for UI.
- Keep the UI one page, compact, and keyboard-accessible.

## Commit style

Use [Conventional Commits](https://www.conventionalcommits.org/):

```
feat: add provider profile duplicate action
fix: restore config when journal write fails
docs: update troubleshooting for port fallback
test: cover translated streaming tool calls
```

Keep the subject short and imperative. Keep unrelated changes in separate commits.

## Pull requests

1. Open an issue first for larger features or behavior changes.
2. Fork, branch from `main`, and make your change.
3. Run `npm test` and `cargo test` before opening the PR.
4. Describe what changed, why, and how you tested it.
5. Do not commit build outputs (`src-tauri/target/`, `dist/`, `dist-portable/`), secrets, or personal config files.

## License

By contributing, you agree that your contributions are licensed under the MIT License (see [LICENSE](LICENSE)).
