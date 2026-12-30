import { useState } from "react";
import * as api from "../api";
import type { AppConfig } from "../api";
import logo from "../assets/ccAppProxyLogo.png";

interface OnboardingProps {
  onComplete: (config: AppConfig) => void;
  onError: (message: string) => void;
}

export default function Onboarding({ onComplete, onError }: OnboardingProps) {
  const [remember, setRemember] = useState(true);
  const [busy, setBusy] = useState(false);

  const handleContinue = async () => {
    if (busy) return;
    setBusy(true);
    try {
      const cfg = await api.completeOnboarding(remember);
      onComplete(cfg);
    } catch (e) {
      onError(api.errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="onboarding">
      <div className="onboarding-panel">
        <img
          src={logo}
          alt="CC App"
          className="onboarding-brand"
        />
        <h1 className="onboarding-title">CC App</h1>
        <p className="onboarding-subtitle">
          Use Claude Desktop with your own AI provider.
        </p>

        <section className="disclaimer" aria-label="Important information">
          <h2 className="disclaimer-title">Before you start</h2>
          <ul className="disclaimer-list">
            <li>
              CC App runs a local proxy on this computer only (127.0.0.1). There is
              no account and no telemetry.
            </li>
            <li>
              Your data leaves this machine only to the AI provider you choose.
            </li>
            <li>
              Claude Desktop's configuration is modified while the proxy is ON,
              and restored when you turn it OFF.
            </li>
            <li>
              CC App is not affiliated with Anthropic. Claude and Claude Desktop
              are trademarks of Anthropic.
            </li>
          </ul>
        </section>

        <p className="onboarding-license">
          Open source under the MIT License.
        </p>

        <label className="checkbox-field onboarding-remember">
          <input
            type="checkbox"
            checked={remember}
            onChange={(e) => setRemember(e.target.checked)}
          />
          <span>Remember my choice</span>
        </label>

        <div className="onboarding-actions">
          <button
            type="button"
            className="btn btn-primary btn-lg"
            disabled={busy}
            onClick={() => void handleContinue()}
          >
            Get started
          </button>
        </div>
      </div>
    </div>
  );
}
