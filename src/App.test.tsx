import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

import { invoke } from "@tauri-apps/api/core";
import type { InvokeArgs } from "@tauri-apps/api/core";
import App from "./App";
import type { AppConfig, AppModel, Profile, Status } from "./api";

const invokeMock = vi.mocked(invoke);

const APP_MODELS: AppModel[] = [
  { id: "claude-opus-5-6", label: "Opus 5.6", tier: "opus" },
  { id: "claude-fable-5-2", label: "Fable 5.2", tier: "sonnet" },
  { id: "claude-sonnet-5-6", label: "Sonnet 5.6", tier: "sonnet" },
  { id: "claude-haiku-5-5", label: "Haiku 5.5", tier: "haiku" },
];

const sampleProfile = (): Profile => ({
  id: "huggingface",
  name: "Hugging Face",
  base_url: "https://router.huggingface.co",
  dialect: "anthropic",
  models: {
    main: "deepseek-ai/DeepSeek-V4.1-Flash:cheapest",
    background: null,
    subagent: null,
  },
});

const baseConfig = (overrides: Partial<AppConfig> = {}): AppConfig => ({
  port: 15721,
  active_profile: "huggingface",
  profiles: [sampleProfile()],
  proxy_token: "0123456789abcdef0123456789abcdef",
  onboarded: true,
  selected_model: "claude-opus-5-6",
  connect_claude: false,
  autostart: false,
  theme: "system",
  density: "comfortable",
  accent: "system",
  close_to_tray: true,
  ...overrides,
});

const stoppedStatus = (): Status => ({
  running: false,
  port: 15721,
  token: "0123456789abcdef0123456789abcdef",
  requests: 0,
  errors: 0,
  clients: { claude: false },
});

const runningStatus = (): Status => ({
  running: true,
  port: 15721,
  token: "0123456789abcdef0123456789abcdef",
  requests: 3,
  errors: 1,
  clients: { claude: true },
});

async function dashboardSwitch(): Promise<HTMLElement> {
  const switches = await screen.findAllByRole("switch");
  return switches[0];
}

let state: { config: AppConfig; status: Status; keys: Record<string, boolean> };

function installMock(initial: Partial<AppConfig> = {}) {
  state = {
    config: baseConfig(initial),
    status: stoppedStatus(),
    keys: { huggingface: true },
  };

  invokeMock.mockImplementation(async (cmd: string, args?: InvokeArgs) => {
    switch (cmd) {
      case "get_config":
        return state.config;
      case "get_status":
        return state.status;
      case "get_version":
        return "0.2.0";
      case "get_recovery_error":
        return null;
      case "get_app_models":
        return APP_MODELS;
      case "complete_onboarding": {
        const { remember } = args as { remember: boolean };
        state.config = {
          ...state.config,
          onboarded: remember,
          connect_claude: true,
          selected_model: "claude-opus-5-6",
        };
        return state.config;
      }
      case "set_selected_model": {
        const { model } = args as { model: string };
        state.config = { ...state.config, selected_model: model };
        return state.config;
      }
      case "set_proxy_token": {
        const { token } = args as { token: string };
        state.config = { ...state.config, proxy_token: token };
        state.status = { ...state.status, token };
        return state.config;
      }
      case "has_key": {
        const { profileId } = args as { profileId: string };
        return state.keys[profileId] ?? false;
      }
      case "save_profile": {
        const { profile, key } = args as { profile: Profile; key: string | null };
        const exists = state.config.profiles.some((p) => p.id === profile.id);
        state.config = {
          ...state.config,
          profiles: exists
            ? state.config.profiles.map((p) => (p.id === profile.id ? profile : p))
            : [...state.config.profiles, profile],
        };
        if (key) state.keys[profile.id] = true;
        return state.config;
      }
      case "delete_profile": {
        const { id } = args as { id: string };
        const profiles = state.config.profiles.filter((p) => p.id !== id);
        state.config = {
          ...state.config,
          profiles,
          active_profile:
            state.config.active_profile === id
              ? (profiles[0]?.id ?? "")
              : state.config.active_profile,
        };
        return state.config;
      }
      case "set_active_profile": {
        const { id } = args as { id: string };
        state.config = { ...state.config, active_profile: id };
        return state.config;
      }
      case "toggle": {
        const { power } = args as { power: boolean };
        if (power) {
          state.status = runningStatus();
        } else {
          state.status = stoppedStatus();
        }
        return state.status;
      }
      case "restart_client":
        return undefined;
      case "test_provider":
        return "connected: 12 models";
      case "fetch_models":
        return ["deepseek-ai/DeepSeek-V4.1-Flash", "meta-llama/Llama-4"];
      case "set_theme":
      case "set_accent":
      case "set_density":
      case "set_tray_close_to_tray":
      case "set_autostart":
        return state.config;
      default:
        return state.config;
    }
  });
}

beforeEach(() => {
  invokeMock.mockReset();
  installMock();
});

describe("Onboarding", () => {
  it("shows welcome, remember checkbox, and calls complete_onboarding", async () => {
    installMock({ onboarded: false });
    const user = userEvent.setup();
    render(<App />);

    expect(await screen.findByText("CC App")).toBeInTheDocument();
    expect(
      screen.getByText(/Use Claude Desktop with your own AI provider/i)
    ).toBeInTheDocument();
    expect(screen.getByText(/MIT License/i)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^dashboard$/i })).not.toBeInTheDocument();
    expect(screen.getByLabelText(/remember my choice/i)).toBeChecked();

    await user.click(screen.getByRole("button", { name: /get started/i }));
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("complete_onboarding", {
        remember: true,
      })
    );
    expect(await screen.findByRole("button", { name: /^dashboard$/i })).toBeInTheDocument();
  });

  it("passes remember=false when the checkbox is unchecked", async () => {
    installMock({ onboarded: false });
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByLabelText(/remember my choice/i));
    await user.click(screen.getByRole("button", { name: /get started/i }));
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("complete_onboarding", {
        remember: false,
      })
    );
  });
});

describe("Shell and Dashboard", () => {
  it("renders sidebar nav and status when onboarded", async () => {
    render(<App />);
    await screen.findByRole("button", { name: /^dashboard$/i });
    expect(screen.queryByRole("button", { name: /^providers$/i })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^how to configure$/i })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^settings$/i })).toBeInTheDocument();
    expect(screen.getAllByText("STOPPED").length).toBeGreaterThan(0);
    expect(screen.getAllByText(/127\.0\.0\.1:15721/).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/requests: 0/).length).toBeGreaterThan(0);
  });

  it("toggles ON", async () => {
    const user = userEvent.setup();
    render(<App />);
    const sw = await dashboardSwitch();
    expect(sw).toHaveAttribute("aria-checked", "false");
    await user.click(sw);
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("toggle", { power: true })
    );
    await waitFor(() => expect(sw).toHaveAttribute("aria-checked", "true"));
    expect(screen.getAllByText("RUNNING").length).toBeGreaterThan(0);
  });

  it("toggles OFF and shows restart banner", async () => {
    state.status = runningStatus();
    const user = userEvent.setup();
    render(<App />);
    const sw = await dashboardSwitch();
    await waitFor(() => expect(sw).toHaveAttribute("aria-checked", "true"));
    await user.click(sw);
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("toggle", { power: false })
    );
    expect(
      await screen.findByText(/Restart Claude Desktop to return to stock/i)
    ).toBeInTheDocument();
  });

  it("shows a banner when toggle rejects", async () => {
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (cmd: string, args?: InvokeArgs) => {
      if (cmd === "toggle") throw "API key missing for profile";
      return original(cmd, args);
    });
    const user = userEvent.setup();
    render(<App />);
    await user.click(await dashboardSwitch());
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("API key missing for profile");
    expect(await dashboardSwitch()).toHaveAttribute("aria-checked", "false");
  });

  it("changes model via set_selected_model", async () => {
    const user = userEvent.setup();
    render(<App />);
    const picker = await screen.findByLabelText(/^model$/i, { selector: "select" });
    await waitFor(() => expect(picker).toHaveValue("claude-opus-5-6"));
    await user.selectOptions(picker, "claude-sonnet-5-6");
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("set_selected_model", {
        model: "claude-sonnet-5-6",
      })
    );
  });

  it("restarts the active app via restart_client", async () => {
    const user = userEvent.setup();
    render(<App />);
    await user.click(
      await screen.findByRole("button", { name: /restart claude desktop/i })
    );
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("restart_client")
    );
  });

  it("saves an edited token and regenerates a 32-hex token", async () => {
    const user = userEvent.setup();
    render(<App />);
    const input = await screen.findByLabelText(/proxy token/i, { selector: "input" });
    const tokenCard = screen.getByLabelText(/proxy token/i, { selector: "section" });
    await user.clear(input);
    await user.type(input, "abcdefabcdefabcdefabcdefabcdefab");
    await user.click(within(tokenCard).getByRole("button", { name: /^save$/i }));
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("set_proxy_token", {
        token: "abcdefabcdefabcdefabcdefabcdefab",
      })
    );

    await user.click(within(tokenCard).getByRole("button", { name: /regenerate/i }));
    const generated = (input as HTMLInputElement).value;
    expect(generated).toMatch(/^[0-9a-f]{32}$/);
    expect(generated).not.toBe("abcdefabcdefabcdefabcdefabcdefab");
    await user.click(within(tokenCard).getByRole("button", { name: /^save$/i }));
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("set_proxy_token", { token: generated })
    );
  });

  it("disables token editing while running", async () => {
    state.status = runningStatus();
    render(<App />);
    const input = await screen.findByLabelText(/proxy token/i, { selector: "input" });
    expect(input).toBeDisabled();
    expect(screen.getByText(/Turn OFF to change the token/i)).toBeInTheDocument();
  });
});

describe("Providers", () => {
  it("shows empty state with presets, requires a preset choice, and adds a provider", async () => {
    installMock({ profiles: [], active_profile: "" });
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByText(/No provider yet/i)).toBeInTheDocument();
    const preset = screen.getByLabelText(/provider preset/i);
    expect(preset).toHaveValue("");
    expect(screen.getByRole("button", { name: /add provider/i })).toBeDisabled();
    await user.selectOptions(preset, "groq");
    await user.click(screen.getByRole("button", { name: /add provider/i }));
    expect(screen.getByLabelText(/^name$/i)).toHaveValue("Groq");
    expect(screen.getByLabelText(/base url/i)).toHaveValue(
      "https://api.groq.com/openai/v1"
    );
    expect(screen.queryByLabelText(/api format/i)).not.toBeInTheDocument();
  });

  it("shows API format only for a custom profile", async () => {
    installMock({ profiles: [], active_profile: "" });
    const user = userEvent.setup();
    render(<App />);
    await user.selectOptions(
      await screen.findByLabelText(/provider preset/i),
      "custom"
    );
    await user.click(screen.getByRole("button", { name: /add provider/i }));
    expect(screen.getByLabelText(/api format/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/base url/i)).toHaveAttribute(
      "placeholder",
      "https://api.example.com/v1"
    );
  });

  it("saves a new profile with typed key and unique id, then shows key-saved status", async () => {
    installMock({ profiles: [], active_profile: "" });
    const user = userEvent.setup();
    render(<App />);
    await user.selectOptions(
      await screen.findByLabelText(/provider preset/i),
      "huggingface"
    );
    await user.click(screen.getByRole("button", { name: /add provider/i }));
    expect(screen.getByLabelText(/^api key$/i)).toHaveAttribute(
      "placeholder",
      "Paste your API key"
    );
    await user.type(screen.getByLabelText(/^api key$/i), "hf_secret");
    const form = screen.getByLabelText(/provider form/i);
    await user.click(within(form).getByRole("button", { name: /^save$/i }));
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("save_profile", {
        profile: expect.objectContaining({
          id: "hugging-face",
          name: "Hugging Face",
          base_url: "https://router.huggingface.co",
          dialect: "anthropic",
          models: { main: "", background: null, subagent: null },
        }),
        key: "hf_secret",
      })
    );
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("set_active_profile", {
        id: "hugging-face",
      })
    );
    expect(
      await screen.findByText(/Key saved in Windows Credential Manager/i)
    ).toBeInTheDocument();
    expect(screen.getByLabelText(/^api key$/i)).toHaveAttribute(
      "placeholder",
      "Leave blank to keep saved key"
    );
  });

  it("shows saved-key indicator for an existing profile via has_key", async () => {
    render(<App />);
    await dashboardSwitch();
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("has_key", { profileId: "huggingface" })
    );
    expect(
      await screen.findByText(/Key saved in Windows Credential Manager/i)
    ).toBeInTheDocument();
    expect(screen.getByLabelText(/^api key$/i)).toHaveAttribute(
      "placeholder",
      "Leave blank to keep saved key"
    );
  });

  it("fetches models and lets the user pick one as the main model", async () => {
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /fetch models/i }));
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("fetch_models", {
        profileId: "huggingface",
      })
    );
    const picker = await screen.findByLabelText(/available models/i);
    await user.selectOptions(picker, "meta-llama/Llama-4");
    expect(screen.getByLabelText(/^main model$/i)).toHaveValue("meta-llama/Llama-4");
    expect(picker).toHaveValue("meta-llama/Llama-4");
  });

  it("syncs the available-models picker when the main model is typed manually", async () => {
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /fetch models/i }));
    const picker = await screen.findByLabelText(/available models/i);
    const main = screen.getByLabelText(/^main model$/i);
    await user.clear(main);
    await user.type(main, "meta-llama/Llama-4");
    expect(picker).toHaveValue("meta-llama/Llama-4");
    await user.clear(main);
    await user.type(main, "custom/not-in-list");
    expect(picker).toHaveValue("");
    expect(
      screen.getByText(/Current main model is not in the fetched list/i)
    ).toBeInTheDocument();
  });

  it("filters fetched models with the search box", async () => {
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /fetch models/i }));
    const search = await screen.findByLabelText(/search models/i);
    await user.type(search, "llama");
    const picker = screen.getByLabelText(/available models/i);
    const options = within(picker)
      .getAllByRole("option")
      .map((o) => o.textContent);
    expect(options).toContain("meta-llama/Llama-4");
    expect(options).not.toContain("deepseek-ai/DeepSeek-V4.1-Flash");
  });

  it("verifies the main model via verify_model", async () => {
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (cmd: string, args?: InvokeArgs) => {
      if (cmd === "verify_model") {
        const { model } = args as { profileId: string; model: string };
        return `Model verified: ${model}`;
      }
      return original(cmd, args);
    });
    const user = userEvent.setup();
    render(<App />);
    const main = await screen.findByLabelText(/^main model$/i);
    await user.clear(main);
    await user.type(main, "gemini-3-pro");
    const form = screen.getByLabelText(/provider form/i);
    await user.click(within(form).getByRole("button", { name: /^verify$/i }));
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("verify_model", {
        profileId: "huggingface",
        model: "gemini-3-pro",
      })
    );
    expect(await screen.findByText("Model verified: gemini-3-pro")).toBeInTheDocument();
  });

  it("saves a manually typed main model ID and refreshes status", async () => {
    const user = userEvent.setup();
    render(<App />);
    const main = await screen.findByLabelText(/^main model$/i);
    await user.clear(main);
    await user.type(main, "my-org/custom-model:fast");
    const form = screen.getByLabelText(/provider form/i);
    await user.click(within(form).getByRole("button", { name: /^save$/i }));
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("save_profile", {
        profile: expect.objectContaining({
          id: "huggingface",
          models: { main: "my-org/custom-model:fast", background: null, subagent: null },
        }),
        key: null,
      })
    );
    await waitFor(() =>
      expect(invokeMock.mock.calls.filter(([cmd]) => cmd === "get_status").length).toBeGreaterThan(1)
    );
    expect(await screen.findByText("Provider saved.")).toBeInTheDocument();
  });

  it("shows restart info banner and refreshes status after saving while running", async () => {
    state.status = runningStatus();
    const user = userEvent.setup();
    render(<App />);
    await dashboardSwitch();
    const main = await screen.findByLabelText(/^main model$/i);
    await user.clear(main);
    await user.type(main, "new-model");
    const form = screen.getByLabelText(/provider form/i);
    await user.click(within(form).getByRole("button", { name: /^save$/i }));
    expect(
      await screen.findByText("Provider saved. Proxy restarted with new settings.")
    ).toBeInTheDocument();
    await waitFor(() =>
      expect(invokeMock.mock.calls.filter(([cmd]) => cmd === "get_status").length).toBeGreaterThan(1)
    );
  });

  it("tests the provider with camelCase profileId", async () => {
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /^test$/i }));
    expect(await screen.findByText("connected: 12 models")).toBeInTheDocument();
    expect(invokeMock).toHaveBeenCalledWith("test_provider", {
      profileId: "huggingface",
    });
  });

  it("shows apply hint when proxy is running", async () => {
    state.status = runningStatus();
    render(<App />);
    await dashboardSwitch();
    expect(
      await screen.findByText(/Saving while running restarts the proxy/i)
    ).toBeInTheDocument();
  });

  it("deletes the active profile", async () => {
    installMock({
      profiles: [
        sampleProfile(),
        { ...sampleProfile(), id: "groq", name: "Groq" },
      ],
    });
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /^delete$/i }));
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("delete_profile", { id: "huggingface" })
    );
  });
});

describe("How to configure", () => {
  it("shows Claude Desktop steps with copyable values", async () => {
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /how to configure/i }));
    const claudeSection = screen.getByLabelText(/Claude Desktop setup/i);
    expect(within(claudeSection).getByText(/Configure Third-Party Inference/i)).toBeInTheDocument();
    expect(within(claudeSection).getByText(/Model discovery OFF/i)).toBeInTheDocument();
    expect(
      within(claudeSection).getByText("http://127.0.0.1:15721/claude-desktop")
    ).toBeInTheDocument();
    expect(
      within(claudeSection).getByText("0123456789abcdef0123456789abcdef")
    ).toBeInTheDocument();
    expect(within(claudeSection).getByText("claude-opus-5-6")).toBeInTheDocument();
    expect(screen.queryByText(/AppsFolder/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/config\.toml/i)).not.toBeInTheDocument();
  });
});

describe("Settings", () => {
  it("updates theme, accent, density and toggles options", async () => {
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /^settings$/i }));
    await user.selectOptions(screen.getByLabelText(/theme/i), "dark");
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("set_theme", { theme: "dark" })
    );
    await user.selectOptions(screen.getByLabelText(/accent/i), "blue");
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("set_accent", { accent: "blue" })
    );
    await user.selectOptions(screen.getByLabelText(/density/i), "compact");
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("set_density", { density: "compact" })
    );
    await user.click(screen.getByLabelText(/close to tray/i));
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("set_tray_close_to_tray", {
        enabled: false,
      })
    );
    await user.click(screen.getByLabelText(/start with windows/i));
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("set_autostart", { enabled: true })
    );
    await user.click(screen.getByRole("button", { name: /open logs/i }));
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("open_logs"));
  });
});

describe("Banners and recovery", () => {
  it("shows recovery failure banner from get_recovery_error", async () => {
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (cmd: string, args?: InvokeArgs) => {
      if (cmd === "get_recovery_error") return "backup file missing";
      return original(cmd, args);
    });
    render(<App />);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Recovery failed: backup file missing");
  });

  it("shows error event payload in banner and dismisses it", async () => {
    const { listen } = await import("@tauri-apps/api/event");
    const listeners: Record<string, (e: { payload: unknown }) => void> = {};
    vi.mocked(listen).mockImplementation(async (name, cb) => {
      listeners[name] = cb as (e: { payload: unknown }) => void;
      return () => {};
    });
    const user = userEvent.setup();
    render(<App />);
    await dashboardSwitch();
    await waitFor(() => expect(listeners["error"]).toBeDefined());
    listeners["error"]({ payload: "Restore failed: backup file missing" });
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Restore failed: backup file missing");
    await user.click(screen.getByRole("button", { name: /dismiss/i }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});
