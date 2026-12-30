import type { Status } from "../api";
import logo from "../assets/ccAppProxyLogo.png";
import Toggle from "./Toggle";

export type View = "dashboard" | "howto" | "settings";

interface SidebarProps {
  view: View;
  onNavigate: (view: View) => void;
  status: Status;
  running: boolean;
  busy: boolean;
  onToggle: () => void;
  version: string;
}

const NAV: { id: View; label: string }[] = [
  { id: "dashboard", label: "Dashboard" },
  { id: "howto", label: "How to configure" },
  { id: "settings", label: "Settings" },
];

export default function Sidebar({
  view,
  onNavigate,
  status,
  running,
  busy,
  onToggle,
  version,
}: SidebarProps) {
  return (
    <aside className="sidebar" aria-label="Navigation">
      <div className="sidebar-brand">
        <img src={logo} alt="CC App" className="brand-logo" />
        <div className="brand-text">
          <span className="brand-name">CC App</span>
          {version && <span className="brand-version">v{version}</span>}
        </div>
      </div>

      <nav className="sidebar-nav">
        {NAV.map((item) => (
          <button
            key={item.id}
            type="button"
            className={`nav-item${view === item.id ? " nav-item-active" : ""}`}
            aria-current={view === item.id ? "page" : undefined}
            onClick={() => onNavigate(item.id)}
          >
            {item.label}
          </button>
        ))}
      </nav>

      <div className="sidebar-footer">
        <div className="sidebar-platform">Claude Desktop</div>
        <Toggle running={running} busy={busy} onToggle={onToggle} variant="sidebar" />
        <div className="sidebar-status" aria-label="Proxy status">
          <span
            className={`status-state${running ? " status-state-on" : ""}`}
          >
            {running ? "RUNNING" : "STOPPED"}
          </span>
          <span className="status-item">127.0.0.1:{status.port}</span>
          <span className="status-item">
            requests: {status.requests} · errors: {status.errors}
          </span>
        </div>
      </div>
    </aside>
  );
}
