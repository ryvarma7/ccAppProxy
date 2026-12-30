import { useCallback, useEffect, useState } from "react";
import * as api from "./api";
import type { AppConfig, AppModel, Status } from "./api";
import { applyAccent, applyDensity, applyTheme } from "./theme";
import Onboarding from "./components/Onboarding";
import Sidebar from "./components/Sidebar";
import type { View } from "./components/Sidebar";
import Dashboard from "./components/Dashboard";
import HowTo from "./components/HowTo";
import Settings from "./components/Settings";

interface Banner {
  kind: "error" | "info";
  text: string;
}

export default function App() {
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [status, setStatus] = useState<Status | null>(null);
  const [appModels, setAppModels] = useState<AppModel[] | null>(null);
  const [version, setVersion] = useState("");
  const [view, setView] = useState<View>("dashboard");
  const [sessionOnboarded, setSessionOnboarded] = useState(false);
  const [busy, setBusy] = useState(false);
  const [banner, setBanner] = useState<Banner | null>(null);

  const refreshStatus = useCallback(async () => {
    try {
      setStatus(await api.getStatus());
    } catch {
      // status refresh is best-effort
    }
  }, []);

  useEffect(() => {
    let unlistenStatus: (() => void) | null = null;
    let unlistenErrors: (() => void) | null = null;
    let cancelled = false;

    (async () => {
      try {
        const [cfg, st, ver, recovery, models] = await Promise.all([
          api.getConfig(),
          api.getStatus(),
          api.getVersion(),
          api.getRecoveryError().catch(() => null),
          api.getAppModels().catch(() => null),
        ]);
        if (cancelled) return;
        setConfig(cfg);
        setStatus(st);
        setVersion(ver);
        setAppModels(models);
        if (recovery) {
          setBanner({ kind: "error", text: `Recovery failed: ${recovery}` });
        }
      } catch (e) {
        if (!cancelled) {
          setBanner({ kind: "error", text: api.errorMessage(e) });
        }
      }
    })();

    api
      .listenStatusChanged(() => {
        void refreshStatus();
      })
      .then((fn) => {
        if (cancelled) {
          fn();
        } else {
          unlistenStatus = fn;
        }
      })
      .catch(() => {});

    api
      .listenErrors((message) => {
        setBanner({ kind: "error", text: message });
      })
      .then((fn) => {
        if (cancelled) {
          fn();
        } else {
          unlistenErrors = fn;
        }
      })
      .catch(() => {});

    return () => {
      cancelled = true;
      if (unlistenStatus) unlistenStatus();
      if (unlistenErrors) unlistenErrors();
    };
  }, [refreshStatus]);

  useEffect(() => {
    if (!config) return;
    applyTheme(config.theme);
    applyDensity(config.density);
    applyAccent(config.accent);
  }, [config]);

  const showError = useCallback((message: string) => {
    setBanner({ kind: "error", text: message });
  }, []);

  const running = status?.running ?? false;

  const handleToggle = async () => {
    if (!config || !status || busy) return;
    setBusy(true);
    setBanner(null);
    try {
      if (running) {
        const next = await api.toggle(false);
        setStatus(next);
        setBanner({
          kind: "info",
          text: "Restart Claude Desktop to return to stock.",
        });
      } else {
        const next = await api.toggle(true);
        setStatus(next);
        setConfig((c) => (c ? { ...c, connect_claude: true } : c));
      }
    } catch (e) {
      showError(api.errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const handleRestart = async () => {
    setBanner(null);
    try {
      await api.restartClient();
    } catch (e) {
      showError(api.errorMessage(e));
    }
  };

  const handleSelectModel = async (model: string) => {
    setBanner(null);
    try {
      setConfig(await api.setSelectedModel(model));
    } catch (e) {
      showError(api.errorMessage(e));
    }
  };

  const handleSaveToken = async (token: string) => {
    setBanner(null);
    try {
      setConfig(await api.setProxyToken(token));
      await refreshStatus();
    } catch (e) {
      showError(api.errorMessage(e));
    }
  };

  const handleProviderSaved = async (message: string) => {
    setBanner({ kind: "info", text: message });
    await refreshStatus();
  };

  const handleOnboardingComplete = (cfg: AppConfig) => {
    setConfig(cfg);
    setSessionOnboarded(true);
    setView("dashboard");
  };

  if (!config || !status) {
    return (
      <div className="loading-screen">
        {banner ? (
          <div className={`banner banner-${banner.kind}`} role="alert">
            <span>{banner.text}</span>
            <button
              type="button"
              className="banner-dismiss"
              aria-label="Dismiss"
              onClick={() => setBanner(null)}
            >
              ×
            </button>
          </div>
        ) : (
          <p className="loading">Loading…</p>
        )}
      </div>
    );
  }

  if (!config.onboarded && !sessionOnboarded) {
    return (
      <div className="onboarding-screen">
        {banner && (
          <div className="banner banner-error banner-floating" role="alert">
            <span>{banner.text}</span>
            <button
              type="button"
              className="banner-dismiss"
              aria-label="Dismiss"
              onClick={() => setBanner(null)}
            >
              ×
            </button>
          </div>
        )}
        <Onboarding
          onComplete={handleOnboardingComplete}
          onError={showError}
        />
      </div>
    );
  }

  return (
    <div className="shell">
      <Sidebar
        view={view}
        onNavigate={setView}
        status={status}
        running={running}
        busy={busy}
        onToggle={() => void handleToggle()}
        version={version}
      />
      <main className="main-pane">
        {banner && (
          <div className={`banner banner-${banner.kind}`} role="alert">
            <span>{banner.text}</span>
            <button
              type="button"
              className="banner-dismiss"
              aria-label="Dismiss"
              onClick={() => setBanner(null)}
            >
              ×
            </button>
          </div>
        )}
        <div className="main-scroll">
          {view === "dashboard" && (
            <Dashboard
              config={config}
              status={status}
              appModels={appModels}
              running={running}
              busy={busy}
              onToggle={() => void handleToggle()}
              onRestart={() => void handleRestart()}
              onSelectModel={(m) => void handleSelectModel(m)}
              onSaveToken={handleSaveToken}
              onConfigChange={setConfig}
              onProviderSaved={handleProviderSaved}
              onError={showError}
            />
          )}
          {view === "howto" && (
            <HowTo
              config={config}
              status={status}
              appModels={appModels}
              onRestart={() => void handleRestart()}
            />
          )}
          {view === "settings" && (
            <Settings
              config={config}
              onConfigChange={setConfig}
              onError={showError}
            />
          )}
        </div>
      </main>
    </div>
  );
}
