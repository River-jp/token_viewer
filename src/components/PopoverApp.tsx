import { useCallback, useEffect, useState } from "react";
import {
  Activity,
  CheckCircle2,
  Eye,
  EyeOff,
  LayoutGrid,
  PanelBottom,
  Pin,
  Power,
  RefreshCw,
  Settings,
  X,
} from "lucide-react";
import type { AppConfig, ProviderSnapshot, UsageDashboardPayload } from "../types";
import { formatTimeShort } from "../lib/format";
import {
  captureProviderLogin,
  getConfig,
  getLoggedInProviders,
  getUsageSnapshot,
  isTauri,
  launchCliLogin,
  listenAuthCompleted,
  listenConfigUpdates,
  listenUsageUpdates,
  logoutProvider,
  openProviderLogin,
  quitApp,
  refreshUsage,
  saveAppConfig,
  toggleMinibar,
  togglePopover,
  toggleProviderPin,
} from "../lib/tauri";
import { ProviderCard } from "./ProviderCard";
import { SettingsView } from "./SettingsView";

interface ActiveLoginState {
  providerId: string;
  name: string;
  mode: "web" | "cli";
  message: string;
}

export function PopoverApp() {
  const [tab, setTab] = useState<"dashboard" | "settings">("dashboard");
  const [payload, setPayload] = useState<UsageDashboardPayload | null>(null);
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [loggedInIds, setLoggedInIds] = useState<string[]>([]);
  const [activeLogin, setActiveLogin] = useState<ActiveLoginState | null>(null);
  const [hideUnconfigured, setHideUnconfigured] = useState(false);
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());

  useEffect(() => {
    const timer = window.setInterval(() => setNowMs(Date.now()), 30_000);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && isTauri()) {
        togglePopover().catch(() => {});
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;

    Promise.all([getUsageSnapshot(), getConfig(), getLoggedInProviders()])
      .then(([snap, cfg, ids]) => {
        if (!active) return;
        setPayload(snap);
        setConfig(cfg);
        setLoggedInIds(ids);
      })
      .catch(() => {});

    let unlistenUsage: (() => void) | null = null;
    let unlistenCfg: (() => void) | null = null;
    let unlistenAuth: (() => void) | null = null;

    listenUsageUpdates((data) => {
      if (active) setPayload(data);
    }).then((fn) => {
      unlistenUsage = fn;
    });

    listenConfigUpdates((cfg) => {
      if (active) setConfig(cfg);
    }).then((fn) => {
      unlistenCfg = fn;
    });

    listenAuthCompleted(() => {
      if (!active) return;
      setActiveLogin(null);
      getLoggedInProviders()
        .then((ids) => {
          if (active) setLoggedInIds(ids);
        })
        .catch(() => {});
    }).then((fn) => {
      unlistenAuth = fn;
    });

    return () => {
      active = false;
      unlistenUsage?.();
      unlistenCfg?.();
      unlistenAuth?.();
    };
  }, []);

  const handleRefresh = useCallback(async () => {
    if (!isTauri() || loading) return;
    setLoading(true);
    try {
      const next = await refreshUsage();
      setPayload(next);
    } finally {
      setLoading(false);
    }
  }, [loading]);

  const handleSaveConfig = useCallback(async (nextConfig: AppConfig) => {
    if (!isTauri()) return;
    setSaving(true);
    try {
      const immediate = await saveAppConfig(nextConfig);
      setConfig(nextConfig);
      if (immediate) {
        setPayload(immediate);
      }
      setTab("dashboard");
    } finally {
      setSaving(false);
    }
  }, []);

  // Zero-latency optimistic pin toggle
  const handleTogglePin = useCallback((providerId: string) => {
    setPayload((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        providers: prev.providers.map((p) =>
          p.id === providerId
            ? { ...p, pinned_in_minibar: !p.pinned_in_minibar }
            : p,
        ),
      };
    });

    setConfig((prev) => {
      if (!prev) return prev;
      const isCustom = prev.custom_providers.some((c) => c.id === providerId);
      if (isCustom) {
        return {
          ...prev,
          custom_providers: prev.custom_providers.map((c) =>
            c.id === providerId
              ? { ...c, pinned_in_minibar: !c.pinned_in_minibar }
              : c,
          ),
        };
      }
      const cur = prev.builtins[providerId] ?? {
        enabled: true,
        pinned_in_minibar: false,
      };
      return {
        ...prev,
        builtins: {
          ...prev.builtins,
          [providerId]: {
            ...cur,
            pinned_in_minibar: !cur.pinned_in_minibar,
          },
        },
      };
    });

    if (isTauri()) {
      toggleProviderPin(providerId).catch(() => {
        getUsageSnapshot()
          .then(setPayload)
          .catch(() => {});
      });
    }
  }, []);

  const handleWebLogin = useCallback(async (providerId: string, name: string) => {
    if (!isTauri()) return;
    try {
      await openProviderLogin(providerId);
      setActiveLogin({
        providerId,
        name,
        mode: "web",
        message: `${name} のログインウィンドウを開きました。ログイン後に自動同期されます。`,
      });
    } catch (e) {
      setActiveLogin({
        providerId,
        name,
        mode: "web",
        message: `ログインウィンドウ起動エラー: ${String(e)}`,
      });
    }
  }, []);

  const handleCliLogin = useCallback(async (providerId: string, name: string) => {
    if (!isTauri()) return;
    try {
      const msg = await launchCliLogin(providerId);
      setActiveLogin({
        providerId,
        name,
        mode: "cli",
        message: msg,
      });
    } catch (e) {
      setActiveLogin({
        providerId,
        name,
        mode: "cli",
        message: `CLIログイン起動エラー: ${String(e)}`,
      });
    }
  }, []);

  const handleCaptureNow = async () => {
    if (!activeLogin || !isTauri()) return;
    if (activeLogin.mode === "web") {
      try {
        const ok = await captureProviderLogin(activeLogin.providerId);
        if (ok) {
          setActiveLogin(null);
          const ids = await getLoggedInProviders();
          setLoggedInIds(ids);
        }
      } catch {
        setActiveLogin(null);
        await handleRefresh();
      }
    } else {
      setActiveLogin(null);
      await handleRefresh();
    }
  };

  const handleLogout = useCallback(async (providerId: string) => {
    if (!isTauri()) return;
    const next = await logoutProvider(providerId);
    setPayload(next);
    const ids = await getLoggedInProviders();
    setLoggedInIds(ids);
  }, []);

  const handleToggleDemo = async () => {
    if (!config) return;
    await handleSaveConfig({ ...config, demo_mode: !config.demo_mode });
  };

  const handleToggleMini = async () => {
    if (!isTauri()) return;
    setConfig((prev) =>
      prev ? { ...prev, show_minibar: !prev.show_minibar } : prev,
    );
    try {
      const visible = await toggleMinibar();
      setConfig((prev) => (prev ? { ...prev, show_minibar: visible } : prev));
    } catch {
      // ignore
    }
  };

  const allProviders = payload?.providers ?? [];
  const connectedCount = allProviders.filter(
    (p) => p.status === "connected" || p.status === "local_only",
  ).length;
  const pinnedCount = allProviders.filter((p) => p.pinned_in_minibar).length;

  const visibleProviders = hideUnconfigured
    ? allProviders.filter(
        (p) =>
          p.category === "core" ||
          p.status !== "not_configured" ||
          p.pinned_in_minibar,
      )
    : allProviders;

  const coreProviders = visibleProviders.filter((p) => p.category === "core");
  const harnessProviders = visibleProviders.filter((p) => p.category === "harness");
  const agentProviders = visibleProviders.filter((p) => p.category === "coding_agent");
  const customProviders = visibleProviders.filter((p) => p.category === "custom");

  const renderSection = (title: string, list: ProviderSnapshot[]) => {
    if (list.length === 0) return null;
    return (
      <section>
        <div className="section-heading">
          <span>{title}</span>
          <span>{list.length}</span>
        </div>
        <div className="cards-stack">
          {list.map((p) => (
            <ProviderCard
              key={p.id}
              provider={p}
              nowMs={nowMs}
              hasStoredSession={loggedInIds.includes(p.id)}
              onTogglePin={handleTogglePin}
              onWebLogin={handleWebLogin}
              onCliLogin={handleCliLogin}
              onLogout={handleLogout}
            />
          ))}
        </div>
      </section>
    );
  };

  return (
    <div className="popover-shell">
      <header className="popover-header">
        <div className="brand-wrap">
          <div className="brand-logo">
            <Activity size={14} strokeWidth={2.5} />
          </div>
          <div>
            <div className="brand-title">TokenBar</div>
            <div className="brand-sub">AI Agent 5時間 / 1週間リミット監視</div>
          </div>
        </div>

        <div className="header-actions">
          <button
            type="button"
            className="icon-btn"
            onClick={handleRefresh}
            title="今すぐ更新"
          >
            <RefreshCw size={14} className={loading ? "spin" : ""} />
          </button>
          <button
            type="button"
            className={`icon-btn ${config?.show_minibar ? "active" : ""}`}
            onClick={handleToggleMini}
            title={
              config?.show_minibar
                ? "ミニバー表示中（クリックで非表示）"
                : "タスクバー ミニバーを表示"
            }
          >
            <PanelBottom size={14} />
          </button>
          <button
            type="button"
            className="icon-btn"
            onClick={() => togglePopover().catch(() => {})}
            title="閉じる (Esc)"
          >
            <X size={14} />
          </button>
        </div>
      </header>

      <nav className="subbar">
        <div className="segmented-tabs">
          <button
            type="button"
            className={`seg-tab ${tab === "dashboard" ? "active" : ""}`}
            onClick={() => setTab("dashboard")}
          >
            <LayoutGrid size={12} /> モニター
          </button>
          <button
            type="button"
            className={`seg-tab ${tab === "settings" ? "active" : ""}`}
            onClick={() => setTab("settings")}
          >
            <Settings size={12} /> 設定・追加
          </button>
        </div>

        {tab === "dashboard" && (
          <div className="summary-pills">
            <span className="mini-stat" title="タスクバー ミニバーに表示中のAI数">
              <Pin size={10} /> {pinnedCount}
            </span>
            <button
              type="button"
              className={`filter-pill ${hideUnconfigured ? "active" : ""}`}
              onClick={() => setHideUnconfigured((v) => !v)}
              title="未接続のサブプロバイダーを隠す / 表示"
            >
              {hideUnconfigured ? <EyeOff size={11} /> : <Eye size={11} />}
              <span>{hideUnconfigured ? "接続中のみ" : "すべて"}</span>
            </button>
          </div>
        )}
      </nav>

      <main className="popover-body">
        {tab === "dashboard" ? (
          <>
            {activeLogin && (
              <div className="login-banner">
                <div className="login-banner-text">{activeLogin.message}</div>
                <div className="login-banner-actions">
                  <button
                    type="button"
                    className="btn-primary"
                    style={{ padding: "4px 9px", fontSize: 10.5 }}
                    onClick={handleCaptureNow}
                  >
                    <CheckCircle2 size={11} /> ログイン完了・今すぐ同期
                  </button>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ padding: "4px 7px", fontSize: 10.5 }}
                    onClick={() => setActiveLogin(null)}
                  >
                    閉じる
                  </button>
                </div>
              </div>
            )}

            {payload?.demo_mode && (
              <div className="demo-banner">
                <span>デモデータ表示中（実際のログイン・CLIデータに切替可能）</span>
                <button
                  type="button"
                  className="btn-ghost"
                  onClick={handleToggleDemo}
                >
                  実データへ
                </button>
              </div>
            )}

            {!payload?.demo_mode &&
              allProviders.length > 0 &&
              connectedCount === 0 && (
                <div className="demo-banner">
                  <span>各カードの「ログイン」からアカウントを接続できます</span>
                  <button
                    type="button"
                    className="btn-ghost"
                    onClick={handleToggleDemo}
                  >
                    デモ表示
                  </button>
                </div>
              )}

            {renderSection("Core AI (5時間 / 1週間制限)", coreProviders)}
            {renderSection("AI ハーネス (OpenCode / Devin)", harnessProviders)}
            {renderSection("コーディングエージェント", agentProviders)}
            {renderSection("カスタムプラグイン", customProviders)}
          </>
        ) : (
          config && (
            <SettingsView
              config={config}
              onSave={handleSaveConfig}
              saving={saving}
            />
          )
        )}
      </main>

      <footer className="popover-footer">
        <span>
          接続 {connectedCount}/{allProviders.length} · 更新{" "}
          {payload?.fetched_at ? formatTimeShort(payload.fetched_at) : "--:--"}
        </span>
        <button
          type="button"
          className="footer-btn"
          onClick={() => quitApp().catch(() => {})}
          title="TokenBarを終了"
        >
          <Power size={12} /> 終了
        </button>
      </footer>
    </div>
  );
}
