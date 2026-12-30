# ccAppProxy

A Windows desktop app that runs a local loopback proxy and toggles one page: connect Claude Desktop to Hugging Face or any custom provider, then switch back to stock with one click.

## What it solves

- **Claude Desktop** (Code tab) injects `ANTHROPIC_BASE_URL=https://api.anthropic.com`. It ignores environment variables meant for the CLI, so a custom provider never reaches it.
- The **CLI** tools respect their environment variables and work fine. Only the desktop app needs help.

ccAppProxy runs a small loopback proxy on `127.0.0.1:15721` and points Claude Desktop at it while the toggle is ON. Toggling OFF restores the original config file byte for byte.

## Features

- **One-page GUI** with a big ON/OFF toggle, live status, and request/error counters.
- **Provider profiles**: save multiple providers (name, base URL, dialect, key, model mapping); switch the active one from a dropdown. A Hugging Face preset is built in.
- **Dialects**: Anthropic Messages (for the Hugging Face router at `https://router.huggingface.co`) and OpenAI Chat Completions (for Gemini, Groq, DeepSeek, OpenRouter, Mistral, Together, Cerebras, and similar). The proxy translates between Anthropic and Chat when the upstream uses a different dialect, including streaming and tool calls.
- **Model mapping**: Main, Background, and Subagent fields. Background and Subagent default to "same as main". Haiku-class requests use the Background model when it is set. Subagent is reserved for future/CLI parity and is not used in proxy routing. Fetch a model list from the provider, or type a model ID by hand.
- **Model routing**: the inbound Claude model ID is mapped to the profile's Main model (Haiku-class requests use Background when set) before forwarding.
- **Claude Desktop**: writes the 3P gateway fields in `%LOCALAPPDATA%\Claude-3p\claude_desktop_config.json`.
- **Safe rollback**: every modified file is backed up under `<config parent>/ccappproxy-backups/` and logged in a crash journal at `%APPDATA%\ccAppProxy\journal\`. If the app crashes, the next launch restores the configs and starts OFF.
- **Tray** (Open, Toggle Proxy, Quit), **close to tray**, **single instance**, and optional **Start with Windows** (starts to tray, OFF).
- **Appearance**: theme (system/light/dark), accent (follow system/blue/graphite), density (comfortable/compact).
- **Offline and self-contained**: no telemetry, no update checks, no CDN assets, no account sign-in.

## Install

Download from [GitHub Releases](https://github.com/ryvarma7/ccAppProxy/releases/latest):

- **Installer**: `ccAppProxy_0.2.0_x64-setup.exe` (per-user install, no admin prompt). It is not code-signed, so Windows SmartScreen shows a warning: choose **More info > Run anyway**.
- **Portable**: `ccAppProxy_0.2.0_portable.zip`. Extract and run `ccappproxy.exe`. Settings and journal live under `%APPDATA%\ccAppProxy\`.

Requirements: Windows 10/11 x64 and the Microsoft Edge WebView2 Runtime (already present on Windows 11; the installer bundles a bootstrapper if it is missing).

## First run

1. Open ccAppProxy.
2. Choose the **Hugging Face** profile, or pick **New profile** in the Profile dropdown to create a custom one. Enter the base URL without `/v1` (for Hugging Face: `https://router.huggingface.co`) and pick the upstream dialect (`Anthropic Messages (HF router compatible)` for Hugging Face).
3. Paste your API key and click **Save**. The key is stored in Windows Credential Manager, never in `config.json`.
4. Pick a model: click **Fetch models** and select one, or type a model ID by hand (for Hugging Face: `org/model:provider`, e.g. `deepseek-ai/DeepSeek-V4.1-Flash:cheapest`).
5. Click the toggle to turn it **ON**.
6. **Restart Claude Desktop**: click **Restart Claude Desktop** in the app (or run `explorer.exe shell:AppsFolder\Claude_pzs8sxrjxfjjc!Claude`). It reads its config at startup only.

### Claude Desktop setup

The app includes the same steps under **How to configure**; this is the short version.

1. Toggle the proxy **ON**.
2. Click **Restart Claude Desktop** in the app.
3. In Claude Desktop, open **Help > Troubleshooting > Enable Developer Mode**, then **Developer > Configure Third-Party Inference**.
4. Fill in:
   - Credential kind: **Static API key**
   - Gateway base URL: `http://127.0.0.1:15721/claude-desktop`
   - Gateway auth scheme: `bearer`
   - Gateway API key: the **Proxy token** shown in ccAppProxy (stable; paste once)
   - **Models**: turn **Model discovery OFF**, add Item 1: Model ID `claude-opus-5-6`, Display name `Opus 5.6`, Tier alias `opus`, Claude model behind this ID `claude-opus-5-6`.
5. Save, then restart Claude Desktop and use the Code tab.

The Code tab now sends requests to the local proxy, which maps the model ID to your Main model and forwards them to your provider.

> Claude Desktop stores its gateway config in `%LOCALAPPDATA%\Claude-3p\configLibrary\` and seals the API key there, so ccAppProxy cannot rewrite it. The stable proxy token means you paste it once, not after every toggle.

## How it works

```
Claude Desktop --(Anthropic /v1/messages)--> http://127.0.0.1:15721/claude-desktop --> provider
```

- The app starts an embedded axum proxy on `127.0.0.1:<port>` (default `15721`; if busy, it retries once on a free OS-assigned port and writes that port into the app configs).
- A stable local bearer token is generated once, saved in `%APPDATA%\ccAppProxy\config.json`, and reused across toggles. It is written into the app configs automatically and shown in the app so you can paste it once if an app asks; it is never logged.
- Requests pass through unchanged when the inbound and upstream dialects match. Otherwise the proxy translates between Anthropic Messages and OpenAI Chat Completions for requests, SSE events, and tool calls.
- The requested model ID is mapped to the profile's Main model (Haiku-class requests use Background when set) before forwarding. The Subagent field is not consulted in proxy routing.
- The provider key is read from Windows Credential Manager, injected as `Authorization: Bearer <key>`, and never forwarded from inbound headers.

## Security

- Provider API keys live in **Windows Credential Manager** (service `CcAppProxy:<profile id>`), not in JSON or logs.
- The proxy binds **loopback only** (`127.0.0.1`), so it does not trigger a Windows Firewall prompt.
- Requests need the **stable local bearer token** and a **loopback `Host`** header. Other hosts get `403`, bad tokens get `401`.
- Upstream errors and logs are **redacted**; request and response bodies are not logged by default.
- **No telemetry, no crash reporting, no update checks, no remote assets.** The only outbound network call is the proxy forwarding to the provider you configure. Settings and UI work offline.
- No OS-level CA install and no binary patching.

See [SECURITY.md](SECURITY.md) for the full policy and how to report issues.

## Rollback and uninstall

- **Toggle OFF** stops the proxy and restores every modified config file from its backup. If a file did not exist before, it is removed. Running apps are never killed; restart them to return to stock.
- **Crash recovery**: on launch, if the journal lists connected apps, ccAppProxy restores them and starts OFF.
- **Backups** are kept in `ccappproxy-backups/` next to each config file, and the journal is under `%APPDATA%\ccAppProxy\journal\`.
- **Uninstall** removes the app from Settings > Apps. Before uninstalling, toggle OFF so the config files are restored. To remove secrets, delete the `CcAppProxy:*` entries in Windows Credential Manager.

## Build from source

Requirements: Node.js 22+, Rust stable with the MSVC toolchain (`x86_64-pc-windows-msvc`), and the WebView2 Runtime (present on Windows 11).

```powershell
npm install
npm run tauri build
```

This produces `src-tauri/target/release/bundle/nsis/ccAppProxy_0.2.0_x64-setup.exe`.

Portable zip (after the release build):

```powershell
pwsh -File scripts/build-portable.ps1
```

Output: `dist-portable/ccAppProxy_0.2.0_portable.zip`.

Tests:

```powershell
npm test
cd src-tauri
cargo test
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for details.

## Troubleshooting

| Problem | Fix |
| --- | --- |
| Claude Desktop still talks to Anthropic | Claude Desktop reads its config at startup only. Click **Restart Claude Desktop**, or run `explorer.exe shell:AppsFolder\Claude_pzs8sxrjxfjjc!Claude`. |
| Claude Desktop Code tab fails with `invalid proxy token` | Paste the **Proxy token** shown in ccAppProxy into **Developer > Configure Third-Party Inference > Gateway API key**. The token is stable across toggles. |
| Claude Desktop shows "Gateway returned no usable models" | Turn **Model discovery OFF** and add `claude-opus-5-6` under Models (see the in-app **How to configure** guide). |
| Port 15721 is in use | ccAppProxy falls back to a free port and writes it into the app configs. Check the status bar for the active port. |
| Fetch models fails or returns nothing | The upstream may not expose `/v1/models` or may need the key saved first. Type a model ID manually (e.g. `org/model:provider`). |
| The app behaves badly after a crash | It restores configs automatically on next launch from the journal. Backups stay in `ccappproxy-backups/`. |
| SmartScreen blocks the installer | The installer is unsigned. Choose **More info > Run anyway**, or use the portable zip. |

## License

[MIT](LICENSE) © ccAppProxy contributors.

## Background reading

[Why Claude Desktop blocks the Hugging Face API](docs/why_claude_code_windows_app_blocks_hugging_face_api.md) explains the desktop-app behavior this project works around.
