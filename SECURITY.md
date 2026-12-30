# Security Policy

## Supported versions

| Version | Supported |
| --- | --- |
| 0.3.x | Yes |
| Earlier / unreleased builds | No |

## Reporting a vulnerability

Report privately through GitHub Security Advisories:

https://github.com/ryvarma7/ccAppProxy/security/advisories/new

Do not open a public issue for vulnerabilities. Include the version, steps to reproduce, and impact. This is a small volunteer project, so responses may take a few days.

## Threat model

ccAppProxy runs a local HTTP proxy on the same machine as Claude Desktop. The proxy forwards requests to the provider the user configures, using the provider API key the user stores. The design assumes the user's Windows account is trusted and that other local processes may be untrusted.

Controls:

- **Loopback only.** The proxy binds `127.0.0.1` explicitly. It never binds `0.0.0.0` or a LAN interface, and it does not trigger a Windows Firewall prompt.
- **Stable bearer token.** Generated once, stored in `%APPDATA%\ccAppProxy\config.json`, written to the app config, and required on every proxy route except `/health`. Missing or wrong tokens get `401`.
- **Loopback `Host` check.** Requests whose `Host` header is not `localhost` or `127.0.0.1` (with an optional port) get `403`. This blocks DNS-rebinding attempts from browsers on the same machine.
- **No inbound credential forwarding.** Inbound `Authorization`, `x-api-key`, `cookie`, and related headers are stripped. The upstream receives only the configured provider key as `Authorization: Bearer <key>`.
- **Fail closed on partial failure.** Config changes are journaled before any write and rolled back if a write fails. A crash is recovered on next launch: configs are restored and the proxy starts OFF.
- **No OS trust changes.** The app does not install a CA certificate, patch binaries, or modify system proxy settings.

The proxy token is stored in the desktop apps' own config files while the toggle is ON (the same place those apps store their own credentials). Toggling OFF restores the config files from backup and removes the token.

## Secret handling

- Provider API keys are stored in **Windows Credential Manager** under service `CcAppProxy:<profile id>`.
- Keys are never written to `config.json`, logs, backups, release artifacts, or the repository.
- The proxy redacts credential-looking values (bearer tokens, `sk-`, `hf_`, `x-api-key`) from error text, and request/response bodies are not logged by default.
- The local proxy token is generated once and never logged.

## What makes network calls

The app itself makes **no network calls** other than:

- **Proxy forwarding** to the provider base URL you configure, and only while the toggle is ON.
- **Model picker / connection test**, when you click Fetch models or Test in the UI, to `<base URL>/v1/models` with your saved key.

There is no telemetry, crash reporting, analytics, account sign-in, update checker, or remote asset loading. All UI assets are bundled in the installer. Settings and the UI work fully offline.

## Release integrity

Releases are built by GitHub Actions from tagged commits in this repository (`.github/workflows/release.yml`) and published as GitHub Release assets. Release installers are unsigned: verify the GitHub Release asset SHA-256 digest of downloaded files or build from source if you need a verifiable binary.

## Scope

In scope: proxy authentication or host checks bypassed, provider keys exposed outside Credential Manager or to non-configured hosts, config restore leaving modified files behind, unintended network calls.

Out of scope: vulnerabilities in Claude Desktop, the configured provider, or Windows itself; issues that require an attacker who already controls your Windows account.
