import type { AppConfig, AppModel, Status } from "../api";

interface HowToProps {
  config: AppConfig;
  status: Status;
  appModels: AppModel[] | null;
  onRestart: () => void;
}

function CopyValue({ value, label }: { value: string; label: string }) {
  return (
    <span className="copy-value">
      <code>{value}</code>
      <button
        type="button"
        className="btn btn-small"
        aria-label={`Copy ${label}`}
        onClick={() => {
          void navigator.clipboard?.writeText(value).catch(() => {});
        }}
      >
        Copy
      </button>
    </span>
  );
}

function CredentialBox({
  baseUrl,
  apiKey,
  apiKeyLabel,
}: {
  baseUrl: string;
  apiKey: string;
  apiKeyLabel: string;
}) {
  return (
    <div className="credential-box" aria-label="Connection details">
      <div className="credential-row">
        <span className="credential-label">Base URL</span>
        <CopyValue value={baseUrl} label="base URL" />
      </div>
      <div className="credential-row">
        <span className="credential-label">{apiKeyLabel}</span>
        <CopyValue value={apiKey} label="API key" />
      </div>
    </div>
  );
}

export default function HowTo({ config, status, appModels, onRestart }: HowToProps) {
  const modelId = config.selected_model || "claude-opus-5-6";
  const selected =
    appModels?.find((m) => m.id === config.selected_model) ?? null;
  const modelLabel = selected?.label ?? modelId;
  const modelTier = selected?.tier ?? null;

  const token = status.token || config.proxy_token || "";
  const gatewayUrl = `http://127.0.0.1:${status.port}/claude-desktop`;

  return (
    <div className="view-stack">
      <header className="view-header">
        <h1 className="view-title">How to configure</h1>
        <p className="view-subtitle">
          Follow these steps once. CC App applies the rest automatically.
        </p>
      </header>

      <section className="card" aria-label="Claude Desktop setup">
        <h2 className="card-title">Claude Desktop</h2>
        <ol className="steps">
          <li>
            Turn the proxy <strong>ON</strong> on the Dashboard.
          </li>
          <li>
            <button type="button" className="btn btn-small" onClick={onRestart}>
              Restart Claude Desktop
            </button>
          </li>
          <li>
            In Claude Desktop open <strong>Help &gt; Troubleshooting &gt; Enable
            Developer Mode</strong>, then <strong>Developer &gt; Configure
            Third-Party Inference</strong>.
          </li>
          <li>
            <strong>Gateway credentials</strong>: Credential kind{" "}
            <code>Static API key</code>, Auth scheme <code>bearer</code>. Copy the
            Base URL and the Gateway API Key (your Connection token) from the box
            below.
            <CredentialBox
              baseUrl={gatewayUrl}
              apiKey={token}
              apiKeyLabel="Gateway API Key"
            />
          </li>
          <li>
            <strong>Models</strong>: turn <strong>Model discovery OFF</strong>. Add
            one model: Model ID{" "}
            <CopyValue value={modelId} label="model ID" />, display name{" "}
            <code>{modelLabel}</code>
            {modelTier ? (
              <>
                , tier alias <code>{modelTier}</code>
              </>
            ) : null}
            .
          </li>
          <li>
            Save, then restart Claude Desktop again and open the Code tab.
          </li>
        </ol>
        <p className="hint hint-inline">
          Turning the proxy OFF restores Claude Desktop's original settings.
        </p>
      </section>
    </div>
  );
}
