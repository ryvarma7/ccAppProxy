import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Theme = "system" | "light" | "dark";
export type Density = "comfortable" | "compact";
export type Accent = "system" | "blue" | "graphite";
export type UpstreamDialect = "anthropic" | "openai_chat";

export interface ModelMapping {
  main: string;
  background: string | null;
  subagent: string | null;
}

export interface Profile {
  id: string;
  name: string;
  base_url: string;
  dialect: UpstreamDialect;
  models: ModelMapping;
}

export interface AppConfig {
  port: number;
  active_profile: string;
  profiles: Profile[];
  proxy_token: string;
  onboarded: boolean;
  selected_model: string;
  connect_claude: boolean;
  autostart: boolean;
  theme: Theme;
  density: Density;
  accent: Accent;
  close_to_tray: boolean;
}

export interface Status {
  running: boolean;
  port: number;
  token: string;
  requests: number;
  errors: number;
  clients: {
    claude: boolean;
  };
}

export interface AppModel {
  id: string;
  label: string;
  tier?: string | null;
}

export function errorMessage(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  return String(err);
}

export const getConfig = () => invoke<AppConfig>("get_config");

export const completeOnboarding = (remember: boolean) =>
  invoke<AppConfig>("complete_onboarding", { remember });

export const setSelectedModel = (model: string) =>
  invoke<AppConfig>("set_selected_model", { model });

export const setProxyToken = (token: string) =>
  invoke<AppConfig>("set_proxy_token", { token });

export const hasKey = (profileId: string) =>
  invoke<boolean>("has_key", { profileId });

export const getAppModels = () => invoke<AppModel[]>("get_app_models");

export const saveProfile = (profile: Profile, key: string | null) =>
  invoke<AppConfig>("save_profile", { profile, key });

export const deleteProfile = (id: string) =>
  invoke<AppConfig>("delete_profile", { id });

export const setActiveProfile = (id: string) =>
  invoke<AppConfig>("set_active_profile", { id });

// Tauri 2 maps Rust snake_case command params to camelCase JS keys.
export const fetchModels = (profile_id: string) =>
  invoke<string[]>("fetch_models", { profileId: profile_id });

export const testProvider = (profile_id: string) =>
  invoke<string>("test_provider", { profileId: profile_id });

export const verifyModel = (profile_id: string, model: string) =>
  invoke<string>("verify_model", { profileId: profile_id, model });

export const toggle = (power: boolean) =>
  invoke<Status>("toggle", { power });

export const getStatus = () => invoke<Status>("get_status");

export const restartClient = () => invoke<void>("restart_client");

export const openLogs = () => invoke<void>("open_logs");

export const setTheme = (theme: Theme) =>
  invoke<AppConfig>("set_theme", { theme });

export const setDensity = (density: Density) =>
  invoke<AppConfig>("set_density", { density });

export const setAccent = (accent: Accent) =>
  invoke<AppConfig>("set_accent", { accent });

export const setTrayCloseToTray = (enabled: boolean) =>
  invoke<AppConfig>("set_tray_close_to_tray", { enabled });

export const setAutostart = (enabled: boolean) =>
  invoke<AppConfig>("set_autostart", { enabled });

export const getVersion = () => invoke<string>("get_version");

export const getRecoveryError = () => invoke<string | null>("get_recovery_error");

export async function listenErrors(cb: (message: string) => void): Promise<() => void> {
  try {
    const unlisten = await listen<string>("error", (event) => cb(String(event.payload)));
    return unlisten;
  } catch {
    return () => {};
  }
}

export async function listenStatusChanged(cb: () => void): Promise<() => void> {
  try {
    const unlisten = await listen("status-changed", () => cb());
    return unlisten;
  } catch {
    return () => {};
  }
}
