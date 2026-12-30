import { useEffect, useState } from "react";
import * as api from "../api";
import type { AppConfig, ModelMapping, Profile, UpstreamDialect } from "../api";

interface ProviderPanelProps {
  config: AppConfig;
  running: boolean;
  onConfigChange: (config: AppConfig) => void;
  onSaved: (message: string) => Promise<void>;
  onError: (message: string) => void;
}

interface Preset {
  id: string;
  name: string;
  base_url: string;
  dialect: UpstreamDialect;
}

export const PRESETS: Preset[] = [
  {
    id: "huggingface",
    name: "Hugging Face",
    base_url: "https://router.huggingface.co",
    dialect: "anthropic",
  },
  {
    id: "gemini",
    name: "Google Gemini",
    base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
    dialect: "openai_chat",
  },
  {
    id: "openrouter",
    name: "OpenRouter",
    base_url: "https://openrouter.ai/api/v1",
    dialect: "openai_chat",
  },
  {
    id: "groq",
    name: "Groq",
    base_url: "https://api.groq.com/openai/v1",
    dialect: "openai_chat",
  },
  {
    id: "mistral",
    name: "Mistral",
    base_url: "https://api.mistral.ai/v1",
    dialect: "openai_chat",
  },
  {
    id: "deepseek",
    name: "DeepSeek",
    base_url: "https://api.deepseek.com/v1",
    dialect: "openai_chat",
  },
  {
    id: "together",
    name: "Together",
    base_url: "https://api.together.xyz/v1",
    dialect: "openai_chat",
  },
  {
    id: "cerebras",
    name: "Cerebras",
    base_url: "https://api.cerebras.ai/v1",
    dialect: "openai_chat",
  },
  {
    id: "custom",
    name: "Custom",
    base_url: "",
    dialect: "openai_chat",
  },
];

const DIALECT_OPTIONS: { value: UpstreamDialect; label: string }[] = [
  { value: "anthropic", label: "Anthropic Messages" },
  { value: "openai_chat", label: "OpenAI Chat Completions" },
];

const NEW_PROFILE_ID = "__new__";

/** Unique profile id for a new profile whose slug collides with an existing id. */
export function uniqueProfileId(base: string, existing: string[]): string {
  if (!existing.includes(base)) return base;
  let n = 2;
  while (existing.includes(`${base}-${n}`)) n += 1;
  return `${base}-${n}`;
}

export function slugify(name: string): string {
  const slug = name
    .toLowerCase()
    .trim()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return slug || `profile-${Date.now()}`;
}

function presetById(id: string): Preset {
  return PRESETS.find((p) => p.id === id) ?? PRESETS[PRESETS.length - 1];
}

function draftFromPreset(preset: Preset): Profile {
  return {
    id: NEW_PROFILE_ID,
    name: preset.id === "custom" ? "" : preset.name,
    base_url: preset.base_url,
    dialect: preset.dialect,
    models: { main: "", background: null, subagent: null },
  };
}

function isCustomPreset(profile: Profile): boolean {
  return !PRESETS.some(
    (p) =>
      p.id !== "custom" &&
      p.base_url === profile.base_url &&
      p.dialect === profile.dialect
  );
}

export default function ProviderPanel({
  config,
  running,
  onConfigChange,
  onSaved,
  onError,
}: ProviderPanelProps) {
  const active =
    config.profiles.find((p) => p.id === config.active_profile) ??
    config.profiles[0] ??
    null;

  const [draft, setDraft] = useState<Profile | null>(() =>
    active ? { ...active, models: { ...active.models } } : null
  );
  const [presetId, setPresetId] = useState("");
  const [keyValue, setKeyValue] = useState("");
  const [keySaved, setKeySaved] = useState(false);
  const [busy, setBusy] = useState(false);
  const [testResult, setTestResult] = useState<string | null>(null);
  const [verifyResult, setVerifyResult] = useState<{ ok: boolean; text: string } | null>(null);
  const [fetchedModels, setFetchedModels] = useState<string[]>([]);
  const [modelSearch, setModelSearch] = useState("");

  const isNew = draft?.id === NEW_PROFILE_ID;

  const refreshHasKey = async (id: string) => {
    if (id === NEW_PROFILE_ID) {
      setKeySaved(false);
      return;
    }
    try {
      setKeySaved(await api.hasKey(id));
    } catch {
      setKeySaved(false);
    }
  };

  useEffect(() => {
    const id = draft?.id ?? active?.id;
    if (id) void refreshHasKey(id);
  }, [draft?.id, config.profiles.length]);

  // Follow config changes from outside (e.g. profile list replaced) when
  // the user is not editing a brand-new profile.
  useEffect(() => {
    if (draft?.id === NEW_PROFILE_ID) return;
    const current =
      config.profiles.find((p) => p.id === (draft?.id ?? config.active_profile)) ??
      config.profiles.find((p) => p.id === config.active_profile) ??
      config.profiles[0] ??
      null;
    if (!current) {
      if (config.profiles.length === 0) setDraft(null);
      return;
    }
    if (draft && draft.id === current.id) return;
    setDraft({ ...current, models: { ...current.models } });
  }, [config.profiles, config.active_profile]);

  const selectProfile = async (id: string) => {
    const target = config.profiles.find((p) => p.id === id);
    setTestResult(null);
    setVerifyResult(null);
    setFetchedModels([]);
    setModelSearch("");
    setKeyValue("");
    setPresetId("");
    if (!target) {
      setDraft(null);
      return;
    }
    setDraft({ ...target, models: { ...target.models } });
    try {
      const cfg = await api.setActiveProfile(id);
      onConfigChange(cfg);
    } catch (e) {
      onError(api.errorMessage(e));
    }
  };

  const addFromPreset = () => {
    if (!presetId) return;
    const preset = presetById(presetId);
    setDraft(draftFromPreset(preset));
    setTestResult(null);
    setVerifyResult(null);
    setFetchedModels([]);
    setModelSearch("");
    setKeyValue("");
    setKeySaved(false);
  };

  const updateModels = (models: ModelMapping) =>
    setDraft((d) => (d ? { ...d, models } : d));

  const handleSave = async () => {
    if (!draft) return;
    const baseId = isNew ? slugify(draft.name || draft.base_url) : draft.id;
    const id = isNew
      ? uniqueProfileId(
          baseId,
          config.profiles.map((p) => p.id)
        )
      : baseId;
    const profile: Profile = {
      id,
      name: draft.name.trim() || "Untitled",
      base_url: draft.base_url.trim(),
      dialect: draft.dialect,
      models: {
        main: draft.models.main.trim(),
        background: draft.models.background?.trim() || null,
        subagent: draft.models.subagent?.trim() || null,
      },
    };
    setBusy(true);
    try {
      let cfg = await api.saveProfile(profile, keyValue || null);
      if (isNew) {
        cfg = await api.setActiveProfile(id);
      }
      onConfigChange(cfg);
      const saved =
        cfg.profiles.find((p) => p.id === id) ??
        cfg.profiles.find((p) => p.id === cfg.active_profile) ??
        profile;
      setDraft({ ...saved, models: { ...saved.models } });
      setKeyValue("");
      if (keyValue) setKeySaved(true);
      else void refreshHasKey(id);
      await onSaved(
        running
          ? "Provider saved. Proxy restarted with new settings."
          : "Provider saved."
      );
    } catch (e) {
      onError(api.errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const handleTest = async () => {
    if (!draft) return;
    if (isNew) {
      setTestResult("Save the profile before testing");
      return;
    }
    setTestResult(null);
    setBusy(true);
    try {
      const result = await api.testProvider(draft.id);
      setTestResult(result);
    } catch (e) {
      onError(api.errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const handleFetchModels = async () => {
    if (!draft) return;
    if (isNew) {
      setTestResult("Save first to fetch models");
      return;
    }
    setBusy(true);
    try {
      const ids = await api.fetchModels(draft.id);
      setFetchedModels(ids);
      if (ids.length === 0) {
        setTestResult("No models returned; type a model ID manually");
      }
    } catch (e) {
      onError(`${api.errorMessage(e)}. You can type a model ID manually.`);
    } finally {
      setBusy(false);
    }
  };

  const handleVerify = async () => {
    if (!draft) return;
    if (isNew) {
      setVerifyResult({ ok: false, text: "Save the profile before verifying a model" });
      return;
    }
    const model = draft.models.main.trim();
    if (!model) {
      setVerifyResult({ ok: false, text: "Enter a main model first" });
      return;
    }
    setVerifyResult(null);
    setBusy(true);
    try {
      const result = await api.verifyModel(draft.id, model);
      setVerifyResult({ ok: true, text: result });
    } catch (e) {
      setVerifyResult({ ok: false, text: api.errorMessage(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async () => {
    if (!draft || isNew) return;
    setBusy(true);
    try {
      const cfg = await api.deleteProfile(draft.id);
      onConfigChange(cfg);
      const next =
        cfg.profiles.find((p) => p.id === cfg.active_profile) ??
        cfg.profiles[0] ??
        null;
      setDraft(next ? { ...next, models: { ...next.models } } : null);
      setKeyValue("");
      setTestResult(null);
      setVerifyResult(null);
      setFetchedModels([]);
      setModelSearch("");
      await onSaved("Provider deleted.");
    } catch (e) {
      onError(api.errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const showDialect = draft !== null && isCustomPreset(draft);

  // Available models stay in sync with the Main model field: the picker
  // always reflects what the proxy will actually route to.
  const mainModel = draft?.models.main.trim() ?? "";
  const query = modelSearch.trim().toLowerCase();
  const filteredModels = query
    ? fetchedModels.filter((id) => id.toLowerCase().includes(query))
    : fetchedModels;
  const mainInFetched = mainModel !== "" && fetchedModels.includes(mainModel);
  const mainMatchesFilter =
    mainInFetched && (!query || mainModel.toLowerCase().includes(query));

  return (
    <div className="provider-panel">
      {config.profiles.length > 0 && (
        <section className="card" aria-label="Provider profile">
          <div className="field">
            <label htmlFor="provider-profile">Provider</label>
            <select
              id="provider-profile"
              value={draft && !isNew ? draft.id : NEW_PROFILE_ID}
              disabled={busy}
              onChange={(e) => void selectProfile(e.target.value)}
            >
              {config.profiles.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name || p.id}
                </option>
              ))}
              <option value={NEW_PROFILE_ID}>New provider</option>
            </select>
          </div>
        </section>
      )}

      {!draft && (
        <section className="card empty-state" aria-label="Add provider">
          <h2 className="card-title">No provider yet</h2>
          <p className="empty-text">
            Pick a provider preset to get started. You can change any field later.
          </p>
          <div className="picker-row">
            <select
              aria-label="Provider preset"
              value={presetId}
              disabled={busy}
              onChange={(e) => setPresetId(e.target.value)}
            >
              <option value="">Choose a provider…</option>
              {PRESETS.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
            <button
              type="button"
              className="btn btn-primary"
              disabled={busy || !presetId}
              onClick={addFromPreset}
            >
              Add provider
            </button>
          </div>
        </section>
      )}

      {draft && (
        <section className="card" aria-label="Provider form">
          {isNew && (
            <div className="field">
              <label htmlFor="provider-preset">Preset</label>
              <div className="picker-row">
                <select
                  id="provider-preset"
                  value={presetId}
                  disabled={busy}
                  onChange={(e) => {
                    const next = e.target.value;
                    setPresetId(next);
                    if (next) setDraft(draftFromPreset(presetById(next)));
                  }}
                >
                  <option value="">Choose a provider…</option>
                  {PRESETS.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </select>
              </div>
            </div>
          )}

          <div className="form-grid">
            <div className="field">
              <label htmlFor="provider-name">Name</label>
              <input
                id="provider-name"
                type="text"
                value={draft.name}
                disabled={busy}
                onChange={(e) =>
                  setDraft((d) => (d ? { ...d, name: e.target.value } : d))
                }
              />
            </div>

            <div className="field">
              <label htmlFor="provider-base-url">Base URL</label>
              <input
                id="provider-base-url"
                type="url"
                value={draft.base_url}
                disabled={busy}
                placeholder="https://api.example.com/v1"
                spellCheck={false}
                onChange={(e) =>
                  setDraft((d) => (d ? { ...d, base_url: e.target.value } : d))
                }
              />
            </div>

            {showDialect && (
              <div className="field">
                <label htmlFor="provider-dialect">API format</label>
                <select
                  id="provider-dialect"
                  value={draft.dialect}
                  disabled={busy}
                  onChange={(e) =>
                    setDraft((d) =>
                      d
                        ? { ...d, dialect: e.target.value as UpstreamDialect }
                        : d
                    )
                  }
                >
                  {DIALECT_OPTIONS.map((opt) => (
                    <option key={opt.value} value={opt.value}>
                      {opt.label}
                    </option>
                  ))}
                </select>
              </div>
            )}

            <div className="field field-wide">
              <label htmlFor="provider-api-key">API key</label>
              <input
                id="provider-api-key"
                type="password"
                autoComplete="off"
                value={keyValue}
                disabled={busy}
                placeholder={
                  keySaved
                    ? "Leave blank to keep saved key"
                    : "Paste your API key"
                }
                onChange={(e) => setKeyValue(e.target.value)}
              />
              <p
                className={`key-status${keySaved ? " key-status-saved" : ""}`}
              >
                {keySaved
                  ? "Key saved in Windows Credential Manager"
                  : "Key is stored in Windows Credential Manager after you save."}
              </p>
            </div>
          </div>

          <div className="divider" />

          <div className="field">
            <label htmlFor="model-main">Main model</label>
            <div className="picker-row">
              <input
                id="model-main"
                type="text"
                value={draft.models.main}
                disabled={busy}
                placeholder="e.g. provider/model-id"
                spellCheck={false}
                onChange={(e) =>
                  updateModels({ ...draft.models, main: e.target.value })
                }
              />
              <button
                type="button"
                className="btn"
                disabled={busy || !mainModel}
                onClick={() => void handleVerify()}
              >
                Verify
              </button>
            </div>
            {verifyResult && (
              <p
                className={verifyResult.ok ? "info-text" : "error-text"}
                role={verifyResult.ok ? undefined : "alert"}
              >
                {verifyResult.text}
              </p>
            )}
            <p className="hint hint-inline">
              Type any model ID, or pick one from the list below.
            </p>
          </div>

          <div className="field">
            <label htmlFor="provider-model-picker">Available models</label>
            <div className="picker-row">
              <input
                id="provider-model-search"
                type="search"
                className="model-search"
                aria-label="Search models"
                value={modelSearch}
                disabled={busy || fetchedModels.length === 0}
                placeholder="Search fetched models"
                spellCheck={false}
                onChange={(e) => setModelSearch(e.target.value)}
              />
              <button
                type="button"
                className="btn"
                disabled={busy}
                onClick={() => void handleFetchModels()}
              >
                Fetch models
              </button>
            </div>
            <select
              id="provider-model-picker"
              value={mainMatchesFilter ? mainModel : ""}
              disabled={busy || fetchedModels.length === 0}
              onChange={(e) => {
                if (e.target.value) {
                  updateModels({ ...draft.models, main: e.target.value });
                }
              }}
            >
              <option value="">
                {mainModel ? "No match for current main model" : "Select a fetched model"}
              </option>
              {mainMatchesFilter && (
                <option value={mainModel}>{mainModel}</option>
              )}
              {filteredModels
                .filter((id) => id !== mainModel)
                .map((id) => (
                  <option key={id} value={id}>
                    {id}
                  </option>
                ))}
            </select>
            {isNew && (
              <p className="hint hint-inline">Save first to fetch models</p>
            )}
            {fetchedModels.length > 0 && mainModel && !mainInFetched && (
              <p className="hint hint-inline">
                Current main model is not in the fetched list. Type it in Main
                model or pick another below.
              </p>
            )}
          </div>

          <div className="form-grid">
            <div className="field">
              <label htmlFor="model-background">Background model</label>
              <input
                id="model-background"
                type="text"
                value={draft.models.background ?? ""}
                disabled={busy}
                placeholder="Same as main"
                spellCheck={false}
                onChange={(e) =>
                  updateModels({
                    ...draft.models,
                    background: e.target.value || null,
                  })
                }
              />
            </div>
            <div className="field">
              <label htmlFor="model-subagent">Subagent model</label>
              <input
                id="model-subagent"
                type="text"
                value={draft.models.subagent ?? ""}
                disabled={busy}
                placeholder="Same as main"
                spellCheck={false}
                onChange={(e) =>
                  updateModels({
                    ...draft.models,
                    subagent: e.target.value || null,
                  })
                }
              />
            </div>
          </div>

          {running && (
            <p className="hint hint-inline">
              Saving while running restarts the proxy with the new settings.
            </p>
          )}

          <div className="button-row">
            <button
              type="button"
              className="btn btn-primary"
              disabled={busy}
              onClick={() => void handleSave()}
            >
              Save
            </button>
            <button
              type="button"
              className="btn"
              disabled={busy}
              onClick={() => void handleTest()}
            >
              Test
            </button>
            {!isNew && config.profiles.length > 0 && (
              <button
                type="button"
                className="btn btn-danger"
                disabled={busy}
                onClick={() => void handleDelete()}
              >
                Delete
              </button>
            )}
          </div>

          {testResult && <p className="info-text">{testResult}</p>}
        </section>
      )}
    </div>
  );
}
