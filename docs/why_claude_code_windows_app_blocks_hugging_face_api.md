# Technical Report: Why the Claude Code Windows App Fails with Hugging Face (While the CLI Works)

## Executive Summary

If you try to connect the **Claude Code Windows Desktop App** to the **Hugging Face API** (or any third-party/open-source model), it will fail or silently ignore your configuration—even if the exact same setup works smoothly in the **Claude Code CLI**.

This is not a random bug in your Hugging Face token. It is the result of **architectural restrictions in the Desktop app**, specifically how it spawns its internal process, pins API endpoints, enforces OAuth authentication, and handles model names. Below is a point-by-point breakdown of why this happens, why Anthropic allows it in the CLI, and how proxy software bypasses these limitations.

---

## 1. Point-by-Point: Why the Claude Code Windows App Fails with Hugging Face

### A. Hardcoded `ANTHROPIC_BASE_URL` Injection
When you open the **Code** tab in the Claude Windows Desktop app, the app spawns its own bundled background process of `claude`. During launch, the Desktop app **explicitly injects** the following environment variable into the spawned process:
```text
ANTHROPIC_BASE_URL=https://api.anthropic.com
```
Because process-level environment variables take precedence over your `~/.claude/settings.json` file (and Windows system/user environment variables), the Desktop app **overrides and ignores** your custom Hugging Face router URL.

### B. Isolated Bundled Binary
On Windows, the Claude Desktop app does not use the global `claude` CLI you installed via `npm`, `winget`, or the native installer. Instead, it runs an isolated, bundled binary buried inside:
```text
%LOCALAPPDATA%\Packages\Claude_<id>\LocalCache\Roaming\Claude\claude-code\
```
Because it is launched by the Electron desktop wrapper rather than your PowerShell or Command Prompt session, it does not inherit your terminal's exported environment variables (`ANTHROPIC_BASE_URL`, `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_MODEL`).

### C. OAuth Subscription Lock-In
The Windows Desktop app is tightly bound to your `claude.ai` consumer account (Pro, Max, or Team) via OAuth (`CLAUDE_CODE_OAUTH_TOKEN`). 
* Even if you configure a custom endpoint in `settings.json`, the Desktop app attempts to authenticate using your Anthropic OAuth session.
* While the Desktop app does have a hidden **Developer Mode** option (`Help > Troubleshooting > Enable Developer Mode` $\rightarrow$ `Developer > Configure Third-Party Inference`), this switches the entire app into an enterprise Third-Party (3P) gateway mode designed for Amazon Bedrock, Google Vertex AI, or Microsoft Foundry, disconnecting your normal account flow and still enforcing strict gateway checks.

### D. Strict UI Model Picker & Hardcoded Model IDs
The Desktop app's graphical interface uses a hardcoded dropdown menu for official Claude models (e.g., Opus, Sonnet, Haiku). 
* It expects official Anthropic model identifiers (like `claude-sonnet-...`) and does not provide a native UI field to type arbitrary Hugging Face model IDs (like `Qwen/Qwen3-Coder-Next` or `deepseek-ai/DeepSeek-V3`).
* If a request *does* reach a third-party API with a hardcoded Claude model ID, the third-party provider immediately rejects it with a `400 Bad Request` or `404 Model Not Found` error.

---

## 2. Why the Claude Code CLI Works with Hugging Face

The terminal-based **Claude Code CLI** is designed as a flexible developer tool rather than a locked-down consumer GUI. It works with Hugging Face for four main reasons:

1. **Full Environment Control:** When you run `claude` in PowerShell, CMD, or WSL, there is no Electron wrapper forcefully injecting `ANTHROPIC_BASE_URL=https://api.anthropic.com`. The CLI natively reads your shell variables and `~/.claude/settings.json`.
2. **Anthropic-Compatible Routing:** Hugging Face's Inference Providers router natively accepts Anthropic-formatted `/v1/messages` requests. Setting `ANTHROPIC_BASE_URL` to the Hugging Face router and `ANTHROPIC_AUTH_TOKEN` to your HF token lets the CLI talk to Hugging Face directly.
3. **Flexible Model Mapping:** The CLI allows you to override Claude's internal model tiers using environment variables or startup flags:
   * `claude --model <model-id>`
   * `ANTHROPIC_MODEL`
   * `ANTHROPIC_DEFAULT_OPUS_MODEL`
   * `ANTHROPIC_DEFAULT_SONNET_MODEL`
   * `ANTHROPIC_DEFAULT_HAIKU_MODEL`
4. **Clean Token Authentication:** Setting `ANTHROPIC_AUTH_TOKEN` in the CLI cleanly bypasses the `claude.ai` OAuth login flow and sends your Hugging Face token as a standard `Authorization: Bearer` header.

---

## 3. Why Anthropic Allows This in the CLI, But Restricts the Desktop App

| Factor | Claude Code CLI (Allowed) | Claude Windows Desktop App (Restricted) |
| :--- | :--- | :--- |
| **Target Audience** | Developers, DevOps, and Enterprise engineering teams. | Consumer & Pro/Max subscription users. |
| **Enterprise Requirements** | Companies *must* route CLI traffic through internal LLM gateways (Bedrock, Vertex, LiteLLM) for security, auditing, and Zero Data Retention (ZDR). Blocking `ANTHROPIC_BASE_URL` would break enterprise adoption. | Designed as a unified, turnkey consumer product tied directly to `claude.ai` billing. |
| **OAuth Security** | Users explicitly opt into API keys/tokens (`ANTHROPIC_AUTH_TOKEN`) instead of OAuth. | **Token Leakage Prevention:** Pinning `api.anthropic.com` prevents the Electron app from accidentally sending your sensitive `claude.ai` OAuth session token to an untrusted third-party server. |
| **UI/UX Stability** | Terminal output degrades gracefully if a non-Claude model lacks a specific feature. | The GUI relies heavily on Anthropic-specific features (extended thinking blocks, prompt caching headers, strict tool-calling schemas). Non-Claude models frequently break the Desktop UI. |

---

## 4. How Proxy Software Bypasses the "Naming Thing" and Makes It Work

Tools like **LiteLLM**, **Claude Code Router**, and **OpenRouter** act as a "man-in-the-middle" translation layer between Claude Code and third-party APIs like Hugging Face. Here is exactly how they bypass model-naming and API restrictions:

### 1. Model Name Aliasing (The Naming Bypass)
Claude Code constantly sends requests asking for specific Claude model names (e.g., `"model": "claude-sonnet-4-..."` for main coding tasks, and `"model": "claude-haiku-..."` for fast background tasks like generating commit messages or summarizing context).

A proxy intercepts the outgoing HTTP POST request to `/v1/messages` and runs a **mapping table** (aliasing):
```yaml
# Example LiteLLM Proxy Configuration
model_list:
  - model_name: claude-sonnet-4-20250514   # What Claude Code asks for
    litellm_params:
      model: huggingface/Qwen/Qwen3-Coder  # What the proxy actually calls
      api_key: os.environ/HF_TOKEN

  - model_name: claude-haiku-4-20250514    # Background sub-agent requests
    litellm_params:
      model: huggingface/Qwen/Qwen3-Coder  # Redirected to the same HF model
      api_key: os.environ/HF_TOKEN
```
* **Result:** Claude Code *believes* it is talking to an official Claude model, so its internal validation checks pass. Meanwhile, the proxy rewrites the JSON payload on the fly so Hugging Face receives a valid model ID.

### 2. Protocol & Schema Translation
Claude Code strictly speaks the **Anthropic Messages API** dialect (`/v1/messages`), which uses:
* A top-level `system` prompt field.
* Anthropic-specific `tool_use` and `tool_result` JSON blocks.
* Anthropic-specific Server-Sent Events (SSE) for streaming (`content_block_delta`, `message_start`).

Many Hugging Face endpoints and local servers only speak the **OpenAI Chat Completions API** dialect (`/v1/chat/completions`). The proxy translates:
$$\text{Anthropic Request} \xrightarrow{\text{Proxy}} \text{OpenAI/HF Request} \xrightarrow{\text{Hugging Face}} \text{OpenAI/HF Stream} \xrightarrow{\text{Proxy}} \text{Anthropic Stream}$$

### 3. Header & Authentication Rewriting
Claude Code attaches Anthropic-specific headers (`x-api-key`, `anthropic-version`, `anthropic-beta`). A proxy strips these headers (which would otherwise cause errors on third-party servers) and injects the exact `Authorization: Bearer <HF_TOKEN>` header that Hugging Face requires.

### 4. Handling Silent Sub-Agent Calls
Even when you select one model, Claude Code silently fires background requests to smaller models (like Haiku) for title generation, file indexing, and sub-agents. Without a proxy (or explicit `ANTHROPIC_DEFAULT_HAIKU_MODEL` overrides), these hidden calls fail with `404 Model Not Found`. Proxies use wildcard routing or tier mapping to catch *all* model names and route them cleanly to your chosen Hugging Face model.

---

## Summary Recommendation

* **If you want to use Hugging Face models with Claude Code on Windows:** Use the **Claude Code CLI** (in Windows Terminal, PowerShell, or VS Code's integrated terminal) rather than the Claude Desktop app's Code tab.
* **If a Hugging Face model doesn't natively support Anthropic's `/v1/messages` format:** Run a lightweight local proxy like **LiteLLM** (`http://localhost:4000`), point the CLI's `ANTHROPIC_BASE_URL` to the proxy, and let the proxy handle the model name rewriting and protocol translation.