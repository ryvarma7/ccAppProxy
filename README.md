<p align="center">
  <img src="docs/banner.png" alt="ccAppProxy — One toggle. Claude Desktop, your provider." width="100%">
</p>

<p align="center">
  <a href="https://github.com/ryvarma7/ccAppProxy/releases/latest"><img src="https://img.shields.io/github/v/release/ryvarma7/ccAppProxy?style=flat-square" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078D4?style=flat-square" alt="Windows 10/11 x64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green?style=flat-square" alt="MIT License"></a>
</p>

**ccAppProxy** connects Claude Desktop to Hugging Face or any provider you choose — one toggle ON, one toggle OFF. It runs a small local proxy on `127.0.0.1:15721`, points Claude Desktop at it, and restores the original config byte for byte when you switch it off.

Fully offline. No telemetry. No account. No admin rights. Keys stay in Windows Credential Manager.

## Why

Claude Desktop's Code tab always talks to `api.anthropic.com` and ignores the environment variables that work for the CLI. ccAppProxy is the missing switch: it runs the loopback proxy Claude Desktop needs and rewrites its 3P gateway config while the toggle is ON.

## Features

- **One toggle** — ON starts the proxy and connects Claude Desktop; OFF stops it and restores the original config exactly.
- **Your provider, your model** — Hugging Face preset built in, plus any Anthropic Messages or OpenAI Chat Completions endpoint (Gemini, Groq, DeepSeek, OpenRouter, Mistral, Together, Cerebras, and more). Streaming and tool calls are translated automatically.
- **Keys stay local** — provider API keys live in Windows Credential Manager, never in JSON or logs. The proxy listens on loopback only and requires a local bearer token.
- **Tiny footprint** — the window is created only when you open it. Autostart and tray-only runs use ~3–6 MB, with no WebView2 processes and no idle GPU use.
- **Crash-safe** — every config change is journaled before it is written. If the app crashes, the next launch restores your files and starts OFF.

## Install

1. Download from [GitHub Releases](https://github.com/ryvarma7/ccAppProxy/releases/latest):
   - **Installer** — `ccAppProxy_0.3.0_x64-setup.exe` (per-user, no admin prompt). It is unsigned, so SmartScreen may warn: choose **More info → Run anyway**.
   - **Portable** — `ccAppProxy_0.3.0_portable.zip`. Extract and run `ccappproxy.exe`.
2. Requires Windows 10/11 x64 and Microsoft Edge WebView2 Runtime (already on Windows 11).

## Quick start

1. **Open ccAppProxy** and choose the **Hugging Face** profile (or create a custom profile).
2. **Paste your API key** and click **Save**.
3. **Pick a model** — click **Fetch models** or type an ID like `deepseek-ai/DeepSeek-V4.1-Flash:cheapest`.
4. **Turn the toggle ON**.
5. **Click Restart Claude Desktop**, then follow the in-app **How to configure** guide once:
   - Enable **Help → Troubleshooting → Enable Developer Mode**
   - Open **Developer → Configure Third-Party Inference**
   - Gateway base URL: `http://127.0.0.1:15721/claude-desktop`
   - Gateway auth: `bearer`, key = the **Proxy token** shown in ccAppProxy (stable — paste it once)
   - Turn **Model discovery OFF**, add model ID `claude-opus-5-6` with tier alias `opus`

That's it. The Code tab now routes through your provider. Toggle OFF whenever you want stock Claude Desktop back.

## Safety and privacy

- Binds `127.0.0.1` only. Non-loopback `Host` gets `403`; missing or wrong token gets `401`.
- Provider keys live in **Windows Credential Manager** only. Logs contain method, route, models, status, and latency — never headers, keys, or bodies.
- **No telemetry, no update checks, no CDN, no remote fonts.** The only outbound call is your proxy forwarding to the provider you configured.
- Toggle OFF restores every changed file from backup. If a file did not exist before, it is removed. Running apps are never killed.
- No CA certificates installed, no binaries patched, no system proxy changes.

See [SECURITY.md](SECURITY.md) for the full policy.

## Troubleshooting

| Problem | Fix |
| --- | --- |
| Claude Desktop still talks to Anthropic | It reads config at startup only. Click **Restart Claude Desktop**. |
| `invalid proxy token` | Paste the **Proxy token** from ccAppProxy into **Configure Third-Party Inference → Gateway API key**. |
| "Gateway returned no usable models" | Turn **Model discovery OFF** and add `claude-opus-5-6` as shown above. |
| Port 15721 busy | ccAppProxy picks a free port and writes it into the configs; check the status bar. |
| SmartScreen warning | Installer is unsigned. Choose **More info → Run anyway**, or use the portable zip. |

More in the in-app **How to configure** guide.

## Build from source

```powershell
npm install
npm run tauri build
pwsh -File scripts/build-portable.ps1
```

Requires Node.js 22+, Rust stable (MSVC), and the WebView2 Runtime. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
