import * as api from "../api";
import type { Accent, AppConfig, Density, Theme } from "../api";

interface SettingsProps {
  config: AppConfig;
  onConfigChange: (config: AppConfig) => void;
  onError: (message: string) => void;
}

export default function Settings({
  config,
  onConfigChange,
  onError,
}: SettingsProps) {
  const update = async (fn: () => Promise<AppConfig>) => {
    try {
      onConfigChange(await fn());
    } catch (e) {
      onError(api.errorMessage(e));
    }
  };

  return (
    <div className="view-stack">
      <header className="view-header">
        <h1 className="view-title">Settings</h1>
        <p className="view-subtitle">Appearance, startup, and logs.</p>
      </header>

      <section className="card" aria-label="Appearance">
        <h2 className="card-title">Appearance</h2>
        <div className="settings-grid">
          <div className="field">
            <label htmlFor="setting-theme">Theme</label>
            <select
              id="setting-theme"
              value={config.theme}
              onChange={(e) =>
                void update(() => api.setTheme(e.target.value as Theme))
              }
            >
              <option value="system">System</option>
              <option value="light">Light</option>
              <option value="dark">Dark</option>
            </select>
          </div>
          <div className="field">
            <label htmlFor="setting-accent">Accent</label>
            <select
              id="setting-accent"
              value={config.accent}
              onChange={(e) =>
                void update(() => api.setAccent(e.target.value as Accent))
              }
            >
              <option value="system">Follow system</option>
              <option value="blue">Blue</option>
              <option value="graphite">Graphite</option>
            </select>
          </div>
          <div className="field">
            <label htmlFor="setting-density">Density</label>
            <select
              id="setting-density"
              value={config.density}
              onChange={(e) =>
                void update(() => api.setDensity(e.target.value as Density))
              }
            >
              <option value="comfortable">Comfortable</option>
              <option value="compact">Compact</option>
            </select>
          </div>
        </div>
      </section>

      <section className="card" aria-label="Behavior">
        <h2 className="card-title">Behavior</h2>
        <div className="checkbox-stack">
          <label className="checkbox-field">
            <input
              id="setting-tray"
              type="checkbox"
              checked={config.close_to_tray}
              onChange={(e) =>
                void update(() => api.setTrayCloseToTray(e.target.checked))
              }
            />
            <span>Close to tray</span>
          </label>
          <label className="checkbox-field">
            <input
              id="setting-autostart"
              type="checkbox"
              checked={config.autostart}
              onChange={(e) =>
                void update(() => api.setAutostart(e.target.checked))
              }
            />
            <span>Start with Windows</span>
          </label>
        </div>
      </section>

      <section className="card" aria-label="Logs">
        <h2 className="card-title">Logs</h2>
        <div className="button-row">
          <button
            type="button"
            className="btn"
            onClick={() =>
              api.openLogs().catch((e) => onError(api.errorMessage(e)))
            }
          >
            Open logs
          </button>
        </div>
      </section>
    </div>
  );
}
