import { useEffect, useState } from "react";
import { Plus, Save, Trash2 } from "lucide-react";
import type {
  AppConfig,
  BuiltinProviderSettings,
  CustomProviderConfig,
  CustomProviderKind,
} from "../types";
import { getConfigFilePath, isTauri } from "../lib/tauri";

interface SettingsViewProps {
  config: AppConfig;
  onSave: (next: AppConfig) => Promise<void>;
  saving: boolean;
}

const BUILTIN_META: {
  id: string;
  label: string;
  hint: string;
  supportsApiKey: boolean;
  extraIdLabel?: string;
  supportsTokenBudget?: boolean;
  supportsUnitBudget?: boolean;
}[] = [
  {
    id: "claude",
    label: "Claude (Claude Code)",
    hint: "~/.claude/.credentials.json を自動検出",
    supportsApiKey: true,
    supportsTokenBudget: true,
  },
  {
    id: "chatgpt",
    label: "ChatGPT / Codex",
    hint: "~/.codex/auth.json を自動検出",
    supportsApiKey: true,
    extraIdLabel: "Account ID (任意)",
  },
  {
    id: "gemini",
    label: "Gemini (Antigravity / Gemini CLI)",
    hint: "Antigravity CLI (agy /usage) で個人アカウントの5h/7d枠を自動取得",
    supportsApiKey: true,
    extraIdLabel: "GCP Project ID (ビジネスプラン任意)",
    supportsTokenBudget: true,
  },
  {
    id: "opencode",
    label: "OpenCode",
    hint: "opencode.db ローカルSQLiteを自動検出",
    supportsApiKey: false,
    supportsTokenBudget: true,
  },
  {
    id: "devin",
    label: "Devin",
    hint: "DEVIN_API_KEY または APIキーを入力",
    supportsApiKey: true,
    extraIdLabel: "Enterprise User ID (任意)",
    supportsUnitBudget: true,
  },
  {
    id: "cursor",
    label: "Cursor",
    hint: "Cursor state.vscdb または WorkosCursorSessionToken",
    supportsApiKey: true,
  },
  {
    id: "copilot",
    label: "GitHub Copilot",
    hint: "github-copilot/apps.json または GH_TOKEN",
    supportsApiKey: true,
  },
];

function Switch({
  checked,
  onChange,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <button
      type="button"
      className={`toggle-switch ${checked ? "on" : ""}`}
      onClick={() => onChange(!checked)}
    >
      <span className="toggle-thumb" />
    </button>
  );
}

export function SettingsView({ config, onSave, saving }: SettingsViewProps) {
  const [draft, setDraft] = useState<AppConfig>(config);
  const [configPath, setConfigPath] = useState<string>("");
  const [addingCustom, setAddingCustom] = useState(false);

  const [newName, setNewName] = useState("");
  const [newShort, setNewShort] = useState("");
  const [newColor, setNewColor] = useState("#14B8A6");
  const [newKind, setNewKind] = useState<CustomProviderKind>("http_json");
  const [newUrl, setNewUrl] = useState("");
  const [newAuthHeader, setNewAuthHeader] = useState("");
  const [new5hPath, setNew5hPath] = useState("five_hour.utilization");
  const [new7dPath, setNew7dPath] = useState("seven_day.utilization");
  const [newLogDir, setNewLogDir] = useState("");
  const [newBudget5h, setNewBudget5h] = useState("5000000");
  const [newBudget7d, setNewBudget7d] = useState("50000000");
  const [newUnit, setNewUnit] = useState("credits");

  useEffect(() => {
    setDraft(config);
  }, [config]);

  useEffect(() => {
    if (isTauri()) {
      getConfigFilePath()
        .then(setConfigPath)
        .catch(() => {});
    }
  }, []);

  const updateBuiltin = (
    id: string,
    patch: Partial<BuiltinProviderSettings>,
  ) => {
    const cur = draft.builtins[id] ?? {
      enabled: true,
      pinned_in_minibar: false,
    };
    setDraft({
      ...draft,
      builtins: {
        ...draft.builtins,
        [id]: { ...cur, ...patch },
      },
    });
  };

  const handleAddCustom = () => {
    if (!newName.trim()) return;
    const id = `custom_${Date.now()}`;
    const shortName = (newShort.trim() || newName.trim().slice(0, 3)).toUpperCase();
    const headers: Record<string, string> = {};
    if (newAuthHeader.trim()) {
      headers["Authorization"] = newAuthHeader.trim();
    }

    const item: CustomProviderConfig = {
      id,
      name: newName.trim(),
      short_name: shortName,
      category: "custom",
      accent_color: newColor,
      enabled: true,
      pinned_in_minibar: false,
      kind: newKind,
      endpoint_url: newKind === "http_json" ? newUrl.trim() : null,
      http_method: "GET",
      headers,
      five_hour_percent_path: newKind === "http_json" ? new5hPath.trim() : null,
      weekly_percent_path: newKind === "http_json" ? new7dPath.trim() : null,
      log_dir: newKind === "local_jsonl" ? newLogDir.trim() : null,
      budget_5h_tokens:
        newKind === "local_jsonl" ? Number(newBudget5h) || null : null,
      budget_7d_tokens:
        newKind === "local_jsonl" ? Number(newBudget7d) || null : null,
      manual_5h_used: newKind === "manual" ? 0 : null,
      manual_5h_limit: newKind === "manual" ? 100 : null,
      manual_7d_used: newKind === "manual" ? 0 : null,
      manual_7d_limit: newKind === "manual" ? 500 : null,
      manual_unit: newKind === "manual" ? newUnit.trim() || "units" : null,
    };

    setDraft({
      ...draft,
      custom_providers: [...draft.custom_providers, item],
    });
    setAddingCustom(false);
    setNewName("");
    setNewShort("");
    setNewUrl("");
    setNewAuthHeader("");
    setNewLogDir("");
  };

  const removeCustom = (id: string) => {
    setDraft({
      ...draft,
      custom_providers: draft.custom_providers.filter((c) => c.id !== id),
    });
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
      <div className="settings-group">
        <div className="settings-title">一般設定</div>
        <div className="field-row">
          <span className="field-label">タスクバー ミニバーを常時表示</span>
          <Switch
            checked={draft.show_minibar}
            onChange={(v) => setDraft({ ...draft, show_minibar: v })}
          />
        </div>
        <div className="field-row">
          <span className="field-label">フォーカス外れでポップアップを閉じる</span>
          <Switch
            checked={draft.auto_hide_popover}
            onChange={(v) => setDraft({ ...draft, auto_hide_popover: v })}
          />
        </div>
        <div className="field-row">
          <span className="field-label">デモデータ表示（プレビュー用）</span>
          <Switch
            checked={draft.demo_mode}
            onChange={(v) => setDraft({ ...draft, demo_mode: v })}
          />
        </div>
        <div className="field-row">
          <span className="field-label">自動更新間隔（秒）</span>
          <input
            type="number"
            min={15}
            max={600}
            className="text-input"
            style={{ width: 84, textAlign: "right" }}
            value={draft.poll_interval_seconds}
            onChange={(e) =>
              setDraft({
                ...draft,
                poll_interval_seconds: Math.max(15, Number(e.target.value) || 60),
              })
            }
          />
        </div>
      </div>

      <div className="settings-group">
        <div className="settings-title">標準プロバイダー設定</div>
        {BUILTIN_META.map((meta) => {
          const item = draft.builtins[meta.id] ?? {
            enabled: true,
            pinned_in_minibar: false,
          };
          return (
            <div key={meta.id} className="provider-setting-item">
              <div className="field-row">
                <div>
                  <div style={{ fontWeight: 700, fontSize: 12 }}>{meta.label}</div>
                  <div style={{ fontSize: 10, color: "var(--text-muted)" }}>
                    {meta.hint}
                  </div>
                </div>
                <Switch
                  checked={item.enabled}
                  onChange={(v) => updateBuiltin(meta.id, { enabled: v })}
                />
              </div>

              {item.enabled && (
                <>
                  <div className="field-row">
                    <span className="field-label" style={{ fontSize: 11 }}>
                      ミニバーにピン留め
                    </span>
                    <Switch
                      checked={item.pinned_in_minibar}
                      onChange={(v) =>
                        updateBuiltin(meta.id, { pinned_in_minibar: v })
                      }
                    />
                  </div>
                  {meta.supportsApiKey && (
                    <input
                      type="password"
                      className="text-input"
                      placeholder="トークン / APIキーを上書き (空欄なら自動検出)"
                      value={item.api_key ?? ""}
                      onChange={(e) =>
                        updateBuiltin(meta.id, {
                          api_key: e.target.value || null,
                        })
                      }
                    />
                  )}
                  {meta.extraIdLabel && (
                    <input
                      type="text"
                      className="text-input"
                      placeholder={meta.extraIdLabel}
                      value={item.extra_id ?? ""}
                      onChange={(e) =>
                        updateBuiltin(meta.id, {
                          extra_id: e.target.value || null,
                        })
                      }
                    />
                  )}
                  {meta.supportsTokenBudget && (
                    <div className="grid-2">
                      <input
                        type="number"
                        className="text-input"
                        placeholder="5hトークン上限目安"
                        value={item.budget_5h_tokens ?? ""}
                        onChange={(e) =>
                          updateBuiltin(meta.id, {
                            budget_5h_tokens: e.target.value
                              ? Number(e.target.value)
                              : null,
                          })
                        }
                      />
                      <input
                        type="number"
                        className="text-input"
                        placeholder="7dトークン上限目安"
                        value={item.budget_7d_tokens ?? ""}
                        onChange={(e) =>
                          updateBuiltin(meta.id, {
                            budget_7d_tokens: e.target.value
                              ? Number(e.target.value)
                              : null,
                          })
                        }
                      />
                    </div>
                  )}
                  {meta.supportsUnitBudget && (
                    <div className="grid-2">
                      <input
                        type="number"
                        className="text-input"
                        placeholder="5h/日次 ACU上限"
                        value={item.budget_5h_units ?? ""}
                        onChange={(e) =>
                          updateBuiltin(meta.id, {
                            budget_5h_units: e.target.value
                              ? Number(e.target.value)
                              : null,
                          })
                        }
                      />
                      <input
                        type="number"
                        className="text-input"
                        placeholder="週間 ACU上限"
                        value={item.budget_7d_units ?? ""}
                        onChange={(e) =>
                          updateBuiltin(meta.id, {
                            budget_7d_units: e.target.value
                              ? Number(e.target.value)
                              : null,
                          })
                        }
                      />
                    </div>
                  )}
                </>
              )}
            </div>
          );
        })}
      </div>

      <div className="settings-group">
        <div className="field-row">
          <div className="settings-title">カスタムハーネス / プラグイン</div>
          <button
            type="button"
            className="btn-ghost"
            onClick={() => setAddingCustom((v) => !v)}
          >
            <Plus size={12} /> 追加
          </button>
        </div>

        {draft.custom_providers.map((cp) => (
          <div key={cp.id} className="provider-setting-item">
            <div className="field-row">
              <div>
                <div style={{ fontWeight: 700, fontSize: 12 }}>
                  {cp.name} ({cp.short_name})
                </div>
                <div style={{ fontSize: 10, color: "var(--text-muted)" }}>
                  種別: {cp.kind}
                </div>
              </div>
              <button
                type="button"
                className="btn-ghost btn-danger"
                onClick={() => removeCustom(cp.id)}
              >
                <Trash2 size={12} />
              </button>
            </div>
          </div>
        ))}

        {addingCustom && (
          <div className="provider-setting-item">
            <div className="grid-2">
              <input
                className="text-input"
                placeholder="表示名 (例: Windsurf)"
                value={newName}
                onChange={(e) => setNewName(e.target.value)}
              />
              <input
                className="text-input"
                placeholder="短縮名3文字 (例: WND)"
                maxLength={4}
                value={newShort}
                onChange={(e) => setNewShort(e.target.value)}
              />
            </div>
            <div className="grid-2">
              <select
                className="select-input"
                value={newKind}
                onChange={(e) =>
                  setNewKind(e.target.value as CustomProviderKind)
                }
              >
                <option value="http_json">HTTP JSON API</option>
                <option value="local_jsonl">ローカル JSONL ログ</option>
                <option value="manual">手動トラッカー</option>
              </select>
              <input
                type="color"
                className="text-input"
                style={{ height: 28, padding: 2 }}
                value={newColor}
                onChange={(e) => setNewColor(e.target.value)}
              />
            </div>

            {newKind === "http_json" && (
              <>
                <input
                  className="text-input"
                  placeholder="GET API URL (https://...)"
                  value={newUrl}
                  onChange={(e) => setNewUrl(e.target.value)}
                />
                <input
                  className="text-input"
                  placeholder="Authorization ヘッダー値 (例: Bearer xxx)"
                  value={newAuthHeader}
                  onChange={(e) => setNewAuthHeader(e.target.value)}
                />
                <div className="grid-2">
                  <input
                    className="text-input"
                    placeholder="5h % JSONパス"
                    value={new5hPath}
                    onChange={(e) => setNew5hPath(e.target.value)}
                  />
                  <input
                    className="text-input"
                    placeholder="7d % JSONパス"
                    value={new7dPath}
                    onChange={(e) => setNew7dPath(e.target.value)}
                  />
                </div>
              </>
            )}

            {newKind === "local_jsonl" && (
              <>
                <input
                  className="text-input"
                  placeholder="ログディレクトリパス (例: C:\Users\...\.agent\logs)"
                  value={newLogDir}
                  onChange={(e) => setNewLogDir(e.target.value)}
                />
                <div className="grid-2">
                  <input
                    type="number"
                    className="text-input"
                    placeholder="5hトークン上限"
                    value={newBudget5h}
                    onChange={(e) => setNewBudget5h(e.target.value)}
                  />
                  <input
                    type="number"
                    className="text-input"
                    placeholder="7dトークン上限"
                    value={newBudget7d}
                    onChange={(e) => setNewBudget7d(e.target.value)}
                  />
                </div>
              </>
            )}

            {newKind === "manual" && (
              <input
                className="text-input"
                placeholder="単位 (例: credits, ACU, tokens)"
                value={newUnit}
                onChange={(e) => setNewUnit(e.target.value)}
              />
            )}

            <button
              type="button"
              className="btn-primary"
              onClick={handleAddCustom}
            >
              プロバイダーを追加（下の保存で反映）
            </button>
          </div>
        )}
      </div>

      {configPath && (
        <div className="path-note">設定ファイル: {configPath}</div>
      )}

      <button
        type="button"
        className="btn-primary"
        disabled={saving}
        onClick={() => onSave(draft)}
      >
        <Save size={13} /> {saving ? "保存して再取得中..." : "設定を保存して更新"}
      </button>
    </div>
  );
}
