pub mod chatgpt;
pub mod claude;
pub mod copilot;
pub mod cursor;
pub mod custom;
pub mod devin;
pub mod gemini;
pub mod opencode;

use crate::models::{
    AppConfig, BuiltinProviderSettings, ModelQuota, ProviderCategory, ProviderSnapshot,
    ProviderStatus, QuotaWindow, TokenBreakdown, UsageDashboardPayload, WindowKind,
};
use chrono::{DateTime, Duration, Utc};
use reqwest::Client;
use tokio::task::JoinSet;

pub fn build_http_client() -> Client {
    Client::builder()
        .timeout(std::time::Duration::from_secs(9))
        .user_agent("TokenBar/0.1.0")
        .build()
        .unwrap_or_else(|_| Client::new())
}

pub fn seconds_until_iso(iso: &str) -> Option<i64> {
    let parsed = DateTime::parse_from_rfc3339(iso).ok()?;
    let diff = parsed.with_timezone(&Utc) - Utc::now();
    Some(diff.num_seconds().max(0))
}

pub fn clamp_percent(val: f64) -> f64 {
    if !val.is_finite() {
        return 0.0;
    }
    (val * 10.0).round() / 10.0
}

pub fn make_percent_window(
    label: &str,
    window_kind: WindowKind,
    used_percent: f64,
    resets_at: Option<String>,
    reset_after_seconds: Option<i64>,
) -> QuotaWindow {
    let used = clamp_percent(used_percent.clamp(0.0, 100.0));
    let rem = clamp_percent((100.0 - used).max(0.0));
    let computed_reset_sec = reset_after_seconds.or_else(|| {
        resets_at
            .as_deref()
            .and_then(seconds_until_iso)
    });
    QuotaWindow {
        label: label.to_string(),
        window_kind,
        used_percent: Some(used),
        remaining_percent: Some(rem),
        used_value: None,
        limit_value: None,
        unit: "%".to_string(),
        resets_at,
        reset_after_seconds: computed_reset_sec,
    }
}

pub fn make_value_window(
    label: &str,
    window_kind: WindowKind,
    used_value: f64,
    limit_value: Option<f64>,
    unit: &str,
    resets_at: Option<String>,
) -> QuotaWindow {
    let used_pct = limit_value.and_then(|lim| {
        if lim > 0.0 {
            Some(clamp_percent((used_value / lim * 100.0).clamp(0.0, 100.0)))
        } else {
            None
        }
    });
    let rem_pct = used_pct.map(|u| clamp_percent((100.0 - u).max(0.0)));
    let reset_sec = resets_at.as_deref().and_then(seconds_until_iso);
    QuotaWindow {
        label: label.to_string(),
        window_kind,
        used_percent: used_pct,
        remaining_percent: rem_pct,
        used_value: Some(used_value),
        limit_value,
        unit: unit.to_string(),
        resets_at,
        reset_after_seconds: reset_sec,
    }
}

fn builtin_settings(config: &AppConfig, key: &str) -> BuiltinProviderSettings {
    config
        .builtins
        .get(key)
        .cloned()
        .unwrap_or_else(|| BuiltinProviderSettings {
            enabled: true,
            pinned_in_minibar: matches!(key, "claude" | "chatgpt" | "gemini"),
            ..Default::default()
        })
}

pub async fn fetch_all_providers(
    client: &Client,
    config: &AppConfig,
) -> UsageDashboardPayload {
    if config.demo_mode {
        return build_demo_payload(config);
    }

    let mut set: JoinSet<(usize, ProviderSnapshot)> = JoinSet::new();

    let claude_cfg = builtin_settings(config, "claude");
    if claude_cfg.enabled {
        let c = client.clone();
        set.spawn(async move { (0, claude::fetch(&c, &claude_cfg).await) });
    }

    let chatgpt_cfg = builtin_settings(config, "chatgpt");
    if chatgpt_cfg.enabled {
        let c = client.clone();
        set.spawn(async move { (1, chatgpt::fetch(&c, &chatgpt_cfg).await) });
    }

    let gemini_cfg = builtin_settings(config, "gemini");
    if gemini_cfg.enabled {
        let c = client.clone();
        set.spawn(async move { (2, gemini::fetch(&c, &gemini_cfg).await) });
    }

    let opencode_cfg = builtin_settings(config, "opencode");
    if opencode_cfg.enabled {
        let c = client.clone();
        set.spawn(async move { (3, opencode::fetch(&c, &opencode_cfg).await) });
    }

    let devin_cfg = builtin_settings(config, "devin");
    if devin_cfg.enabled {
        let c = client.clone();
        set.spawn(async move { (4, devin::fetch(&c, &devin_cfg).await) });
    }

    let cursor_cfg = builtin_settings(config, "cursor");
    if cursor_cfg.enabled {
        let c = client.clone();
        set.spawn(async move { (5, cursor::fetch(&c, &cursor_cfg).await) });
    }

    let copilot_cfg = builtin_settings(config, "copilot");
    if copilot_cfg.enabled {
        let c = client.clone();
        set.spawn(async move { (6, copilot::fetch(&c, &copilot_cfg).await) });
    }

    for (idx, custom_cfg) in config.custom_providers.iter().cloned().enumerate() {
        if custom_cfg.enabled {
            let c = client.clone();
            let order = 100 + idx;
            set.spawn(async move { (order, custom::fetch(&c, &custom_cfg).await) });
        }
    }

    let mut results = Vec::new();
    while let Some(res) = set.join_next().await {
        if let Ok(item) = res {
            results.push(item);
        }
    }
    results.sort_by_key(|(order, _)| *order);

    UsageDashboardPayload {
        providers: results.into_iter().map(|(_, p)| p).collect(),
        fetched_at: Utc::now().to_rfc3339(),
        demo_mode: false,
    }
}

fn build_demo_payload(config: &AppConfig) -> UsageDashboardPayload {
    let now = Utc::now();
    let r5_a = (now + Duration::minutes(134)).to_rfc3339();
    let r7_a = (now + Duration::hours(74)).to_rfc3339();
    let r5_b = (now + Duration::minutes(215)).to_rfc3339();
    let r7_b = (now + Duration::hours(112)).to_rfc3339();
    let r5_c = (now + Duration::minutes(88)).to_rfc3339();
    let r7_c = (now + Duration::hours(140)).to_rfc3339();

    let pin = |k: &str, default: bool| {
        config
            .builtins
            .get(k)
            .map(|b| b.pinned_in_minibar)
            .unwrap_or(default)
    };

    let providers = vec![
        ProviderSnapshot {
            id: "claude".into(),
            name: "Claude".into(),
            short_name: "CLD".into(),
            category: ProviderCategory::Core,
            accent_color: "#D97757".into(),
            status: ProviderStatus::Connected,
            plan: Some("Max 5x".into()),
            source_label: "Claude Code OAuth + ローカルログ (Demo)".into(),
            five_hour: Some(make_percent_window("5時間枠", WindowKind::FiveHour, 42.0, Some(r5_a.clone()), None)),
            weekly: Some(make_percent_window("1週間枠", WindowKind::Weekly, 28.5, Some(r7_a.clone()), None)),
            extra_windows: vec![],
            tokens: Some(TokenBreakdown {
                window_5h_tokens: 1_840_200,
                window_7d_tokens: 14_250_900,
                input_tokens_7d: 3_120_000,
                output_tokens_7d: 980_400,
                cache_tokens_7d: 10_150_500,
                estimated_cost_usd_7d: None,
            }),
            models: vec![
                ModelQuota {
                    model: "Claude Opus (7d)".into(),
                    used_percent: Some(34.0),
                    remaining_percent: Some(66.0),
                    tokens_7d: Some(6_420_000),
                    resets_at: Some(r7_a.clone()),
                },
                ModelQuota {
                    model: "Claude Sonnet (7d)".into(),
                    used_percent: Some(19.0),
                    remaining_percent: Some(81.0),
                    tokens_7d: Some(7_830_900),
                    resets_at: Some(r7_a),
                },
            ],
            detected_path: Some("~/.claude/.credentials.json".into()),
            error_message: None,
            updated_at: now.to_rfc3339(),
            pinned_in_minibar: pin("claude", true),
        },
        ProviderSnapshot {
            id: "chatgpt".into(),
            name: "ChatGPT / Codex".into(),
            short_name: "GPT".into(),
            category: ProviderCategory::Core,
            accent_color: "#10A37F".into(),
            status: ProviderStatus::Connected,
            plan: Some("Plus".into()),
            source_label: "Codex CLI OAuth + Sessions (Demo)".into(),
            five_hour: Some(make_percent_window("5時間枠", WindowKind::FiveHour, 68.0, Some(r5_b), None)),
            weekly: Some(make_percent_window("1週間枠", WindowKind::Weekly, 51.0, Some(r7_b), None)),
            extra_windows: vec![],
            tokens: Some(TokenBreakdown {
                window_5h_tokens: 2_610_400,
                window_7d_tokens: 22_910_000,
                input_tokens_7d: 18_400_000,
                output_tokens_7d: 4_510_000,
                cache_tokens_7d: 0,
                estimated_cost_usd_7d: None,
            }),
            models: vec![],
            detected_path: Some("~/.codex/auth.json".into()),
            error_message: None,
            updated_at: now.to_rfc3339(),
            pinned_in_minibar: pin("chatgpt", true),
        },
        ProviderSnapshot {
            id: "gemini".into(),
            name: "Gemini".into(),
            short_name: "GEM".into(),
            category: ProviderCategory::Core,
            accent_color: "#4E8CFF".into(),
            status: ProviderStatus::Connected,
            plan: Some("Google AI Pro".into()),
            source_label: "Gemini CLI OAuth Quota (Demo)".into(),
            five_hour: Some(make_percent_window("5時間枠", WindowKind::FiveHour, 24.0, Some(r5_c.clone()), None)),
            weekly: Some(make_percent_window("1週間枠", WindowKind::Weekly, 17.5, Some(r7_c.clone()), None)),
            extra_windows: vec![],
            tokens: Some(TokenBreakdown {
                window_5h_tokens: 920_000,
                window_7d_tokens: 8_450_000,
                input_tokens_7d: 6_900_000,
                output_tokens_7d: 1_550_000,
                cache_tokens_7d: 0,
                estimated_cost_usd_7d: None,
            }),
            models: vec![
                ModelQuota {
                    model: "gemini-2.5-pro".into(),
                    used_percent: Some(24.0),
                    remaining_percent: Some(76.0),
                    tokens_7d: None,
                    resets_at: Some(r5_c.clone()),
                },
                ModelQuota {
                    model: "gemini-2.5-flash".into(),
                    used_percent: Some(9.0),
                    remaining_percent: Some(91.0),
                    tokens_7d: None,
                    resets_at: Some(r5_c),
                },
            ],
            detected_path: Some("~/.gemini/oauth_creds.json".into()),
            error_message: None,
            updated_at: now.to_rfc3339(),
            pinned_in_minibar: pin("gemini", true),
        },
        ProviderSnapshot {
            id: "opencode".into(),
            name: "OpenCode".into(),
            short_name: "OPC".into(),
            category: ProviderCategory::Harness,
            accent_color: "#A855F7".into(),
            status: ProviderStatus::LocalOnly,
            plan: Some("Local SQLite".into()),
            source_label: "opencode.db ローカル集計 (Demo)".into(),
            five_hour: Some(make_value_window("5時間枠", WindowKind::FiveHour, 1_450_000.0, Some(5_000_000.0), "tokens", None)),
            weekly: Some(make_value_window("1週間枠", WindowKind::Weekly, 18_200_000.0, Some(50_000_000.0), "tokens", None)),
            extra_windows: vec![],
            tokens: Some(TokenBreakdown {
                window_5h_tokens: 1_450_000,
                window_7d_tokens: 18_200_000,
                input_tokens_7d: 12_100_000,
                output_tokens_7d: 2_300_000,
                cache_tokens_7d: 3_800_000,
                estimated_cost_usd_7d: Some(14.82),
            }),
            models: vec![],
            detected_path: Some("%APPDATA%/opencode/opencode.db".into()),
            error_message: None,
            updated_at: now.to_rfc3339(),
            pinned_in_minibar: pin("opencode", false),
        },
        ProviderSnapshot {
            id: "devin".into(),
            name: "Devin".into(),
            short_name: "DEV".into(),
            category: ProviderCategory::Harness,
            accent_color: "#22D3EE".into(),
            status: ProviderStatus::Connected,
            plan: Some("Team ACU".into()),
            source_label: "Devin Consumption API (Demo)".into(),
            five_hour: Some(make_value_window("5時間 ACU", WindowKind::FiveHour, 4.2, Some(15.0), "ACU", None)),
            weekly: Some(make_value_window("1週間 ACU", WindowKind::Weekly, 36.5, Some(100.0), "ACU", None)),
            extra_windows: vec![],
            tokens: None,
            models: vec![],
            detected_path: None,
            error_message: None,
            updated_at: now.to_rfc3339(),
            pinned_in_minibar: pin("devin", false),
        },
        ProviderSnapshot {
            id: "cursor".into(),
            name: "Cursor".into(),
            short_name: "CUR".into(),
            category: ProviderCategory::CodingAgent,
            accent_color: "#F59E0B".into(),
            status: ProviderStatus::Connected,
            plan: Some("Pro".into()),
            source_label: "Cursor state.vscdb (Demo)".into(),
            five_hour: None,
            weekly: Some(make_percent_window("月間/サイクル枠", WindowKind::Monthly, 44.0, Some((now + Duration::days(11)).to_rfc3339()), None)),
            extra_windows: vec![],
            tokens: None,
            models: vec![],
            detected_path: Some("%APPDATA%/Cursor/User/globalStorage/state.vscdb".into()),
            error_message: None,
            updated_at: now.to_rfc3339(),
            pinned_in_minibar: pin("cursor", false),
        },
        ProviderSnapshot {
            id: "copilot".into(),
            name: "GitHub Copilot".into(),
            short_name: "COP".into(),
            category: ProviderCategory::CodingAgent,
            accent_color: "#6366F1".into(),
            status: ProviderStatus::Connected,
            plan: Some("Pro".into()),
            source_label: "copilot_internal/user (Demo)".into(),
            five_hour: None,
            weekly: Some(make_percent_window("Premium Requests", WindowKind::Monthly, 31.0, Some((now + Duration::days(10)).to_rfc3339()), None)),
            extra_windows: vec![],
            tokens: None,
            models: vec![],
            detected_path: Some("%LOCALAPPDATA%/github-copilot/apps.json".into()),
            error_message: None,
            updated_at: now.to_rfc3339(),
            pinned_in_minibar: pin("copilot", false),
        },
    ];

    UsageDashboardPayload {
        providers,
        fetched_at: now.to_rfc3339(),
        demo_mode: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_make_percent_window_clamps_values() {
        let w = make_percent_window("5時間枠", WindowKind::FiveHour, 112.46, None, Some(3600));
        assert_eq!(w.used_percent, Some(100.0));
        assert_eq!(w.remaining_percent, Some(0.0));
        assert_eq!(w.reset_after_seconds, Some(3600));

        let w2 = make_percent_window("1週間枠", WindowKind::Weekly, 42.34, None, None);
        assert_eq!(w2.used_percent, Some(42.3));
        assert_eq!(w2.remaining_percent, Some(57.7));
    }

    #[test]
    fn test_make_value_window_computes_ratio() {
        let w = make_value_window(
            "5時間トークン",
            WindowKind::FiveHour,
            2_500_000.0,
            Some(5_000_000.0),
            "tokens",
            None,
        );
        assert_eq!(w.used_percent, Some(50.0));
        assert_eq!(w.remaining_percent, Some(50.0));
        assert_eq!(w.unit, "tokens");
    }

    #[test]
    fn test_demo_payload_contains_core_and_harness_providers() {
        let cfg = AppConfig {
            demo_mode: true,
            ..AppConfig::default()
        };
        let payload = build_demo_payload(&cfg);
        let ids: Vec<&str> = payload.providers.iter().map(|p| p.id.as_str()).collect();
        assert!(ids.contains(&"claude"));
        assert!(ids.contains(&"chatgpt"));
        assert!(ids.contains(&"gemini"));
        assert!(ids.contains(&"opencode"));
        assert!(ids.contains(&"devin"));
        assert!(ids.contains(&"cursor"));
        assert!(ids.contains(&"copilot"));
    }
}

