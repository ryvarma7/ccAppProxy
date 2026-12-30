import { useEffect, useState } from "react";
import type { AppConfig, AppModel, Status } from "../api";
import ProviderPanel from "./ProviderPanel";
import Toggle from "./Toggle";

interface DashboardProps {
  config: AppConfig;
  status: Status;
  appModels: AppModel[] | null;
  running: boolean;
  busy: boolean;
  onToggle: () => void;
  onRestart: () => void;
  onSelectModel: (model: string) => void;
  onSaveToken: (token: string) => Promise<void>;
  onConfigChange: (config: AppConfig) => void;
  onProviderSaved: (message: string) => Promise<void>;
  onError: (message: string) => void;
}

function randomHex32(): string {
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

export default function Dashboard({
  config,
  status,
  appModels,
  running,
  busy,
  onToggle,
  onRestart,
  onSelectModel,
  onSaveToken,
  onConfigChange,
  onProviderSaved,
  onError,
}: DashboardProps) {
  const models = appModels ?? [];
  const selectedModel =
    models.find((m) => m.id === config.selected_model) ?? null;

  const [tokenDraft, setTokenDraft] = useState(config.proxy_token);
  const [tokenBusy, setTokenBusy] = useState(false);

  useEffect(() => {
    setTokenDraft(config.proxy_token);
  }, [config.proxy_token]);

  const copyToken = () => {
    void navigator.clipboard?.writeText(config.proxy_token).catch(() => {});
  };

  const saveToken = async () => {
    const trimmed = tokenDraft.trim();
    if (!trimmed) {
      onError("Proxy token cannot be empty.");
      return;
    }
    setTokenBusy(true);
    try {
      await onSaveToken(trimmed);
    } finally {
      setTokenBusy(false);
    }
  };

  return (
    <div className="view-stack">
      <header className="view-header">
        <h1 className="view-title">Dashboard</h1>
        <p className="view-subtitle">
          Control the proxy, the connected app, the AI provider, and what it displays.
        </p>
      </header>

      <section className="card card-hero" aria-label="Proxy">
        <div className="hero-row">
          <div className="hero-text">
            <span className="hero-label">Local proxy</span>
            <span className="hero-status">
              <span
                className={`status-dot${running ? " status-dot-on" : ""}`}
                aria-hidden="true"
              />
              {running ? "RUNNING" : "STOPPED"}
            </span>
            <span className="hero-meta">
              127.0.0.1:{status.port} · requests: {status.requests} · errors:{" "}
              {status.errors}
            </span>
          </div>
          <Toggle running={running} busy={busy} onToggle={onToggle} />
        </div>
      </section>

      <section className="card" aria-label="Model">
        <h2 className="card-title">Displayed model</h2>
        <div className="field">
          <label htmlFor="dashboard-model">Model</label>
          <select
            id="dashboard-model"
            value={config.selected_model}
            disabled={busy}
            onChange={(e) => onSelectModel(e.target.value)}
          >
            {selectedModel === null && config.selected_model && (
              <option value={config.selected_model}>{config.selected_model}</option>
            )}
            {models.map((m) => (
              <option key={m.id} value={m.id}>
                {m.label}
              </option>
            ))}
          </select>
          <p className="hint hint-inline">
            Claude Desktop shows this model name. Requests go to your provider's Main model.
          </p>
        </div>
        <div className="button-row">
          <button
            type="button"
            className="btn"
            disabled={busy}
            onClick={onRestart}
          >
            Restart Claude Desktop
          </button>
        </div>
      </section>

      <section className="section" aria-label="AI provider">
        <div className="section-head">
          <h2 className="section-title">AI provider</h2>
          <p className="section-subtitle">
            Connect the AI provider that receives your requests.
          </p>
        </div>
        <ProviderPanel
          config={config}
          running={running}
          onConfigChange={onConfigChange}
          onSaved={onProviderSaved}
          onError={onError}
        />
      </section>

      <section className="card" aria-label="Proxy token">
        <h2 className="card-title">Connection token (Gateway API Key)</h2>
        <div className="field">
          <label htmlFor="proxy-token">Proxy token (Gateway API Key)</label>
          <div className="token-row">
            <input
              id="proxy-token"
              type="text"
              className="mono"
              value={tokenDraft}
              disabled={running || tokenBusy}
              autoComplete="off"
              spellCheck={false}
              onChange={(e) => setTokenDraft(e.target.value)}
            />
            <button type="button" className="btn" onClick={copyToken}>
              Copy
            </button>
            <button
              type="button"
              className="btn"
              disabled={running || tokenBusy}
              onClick={() => setTokenDraft(randomHex32())}
            >
              Regenerate
            </button>
            <button
              type="button"
              className="btn btn-primary"
              disabled={
                running ||
                tokenBusy ||
                tokenDraft.trim() === "" ||
                tokenDraft.trim() === config.proxy_token
              }
              onClick={() => void saveToken()}
            >
              Save
            </button>
          </div>
          {running ? (
            <p className="hint hint-inline">Turn OFF to change the token</p>
          ) : (
            <p className="hint hint-inline">
              Paste this token once into Claude Desktop as the Gateway API Key.
              It stays the same across ON/OFF.
            </p>
          )}
        </div>
      </section>

      {appModels && (
        <p className="footnote">Local token port: {status.port}</p>
      )}
    </div>
  );
}
