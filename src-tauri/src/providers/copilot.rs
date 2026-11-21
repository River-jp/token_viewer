use crate::models::{
    BuiltinProviderSettings, ProviderCategory, ProviderSnapshot, ProviderStatus, QuotaWindow,
    WindowKind,
};
use crate::providers::make_percent_window;
use chrono::Utc;
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct CopilotUserResp {
    copilot_plan: Option<String>,
    quota_reset_date_utc: Option<String>,
    quota_snapshots: Option<CopilotQuotaSnapshots>,
}

#[derive(Debug, Deserialize)]
struct CopilotQuotaSnapshots {
    premium_interactions: Option<CopilotQuotaItem>,
    chat: Option<CopilotQuotaItem>,
    completions: Option<CopilotQuotaItem>,
}

#[derive(Debug, Deserialize)]
struct CopilotQuotaItem {
    entitlement: Option<f64>,
    remaining: Option<f64>,
    percent_remaining: Option<f64>,
    unlimited: Option<bool>,
}

fn find_copilot_token(settings: &BuiltinProviderSettings) -> Option<(String, String)> {
    if let Some(key) = settings.api_key.as_ref().filter(|s| !s.trim().is_empty()) {
        return Some((key.trim().to_string(), "設定のCopilotトークン".to_string()));
    }

    for env_name in ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"] {
        if let Ok(tok) = std::env::var(env_name) {
            if !tok.trim().is_empty() {
                return Some((tok.trim().to_string(), format!("env:{env_name}")));
            }
        }
    }

    let mut candidates = Vec::new();
    if let Some(custom) = settings.custom_path.as_ref().filter(|s| !s.trim().is_empty()) {
        candidates.push(PathBuf::from(custom));
    }
    if let Some(local) = dirs::data_local_dir() {
        candidates.push(local.join("github-copilot").join("apps.json"));
        candidates.push(local.join("github-copilot").join("hosts.json"));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".config").join("github-copilot").join("apps.json"));
        candidates.push(home.join(".config").join("github-copilot").join("hosts.json"));
    }

    for path in candidates {
        if !path.exists() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if let Some(obj) = v.as_object() {
            for (_k, entry) in obj {
                if let Some(tok) = entry.get("oauth_token").and_then(|x| x.as_str()) {
                    if !tok.trim().is_empty() {
                        return Some((tok.to_string(), path.display().to_string()));
                    }
                }
            }
        }
    }

    // Fallback: GitHub CLI (`gh auth token`) if installed and authenticated
    if let Ok(out) = std::process::Command::new("gh")
        .args(["auth", "token"])
        .output()
    {
        if out.status.success() {
            let tok = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !tok.is_empty() {
                return Some((tok, "GitHub CLI (gh auth token)".to_string()));
            }
        }
    }

    None
}

fn to_quota_window(
    label: &str,
    item: &CopilotQuotaItem,
    reset: Option<String>,
) -> Option<QuotaWindow> {
    if item.unlimited.unwrap_or(false) {
        return Some(make_percent_window(
            &format!("{label} (無制限)"),
            WindowKind::Monthly,
            0.0,
            reset,
            None,
        ));
    }
    let used_pct = if let Some(rem_pct) = item.percent_remaining {
        (100.0 - rem_pct).clamp(0.0, 100.0)
    } else if let (Some(ent), Some(rem)) = (item.entitlement, item.remaining) {
        if ent > 0.0 {
            ((ent - rem) / ent * 100.0).clamp(0.0, 100.0)
        } else {
            return None;
        }
    } else {
        return None;
    };

    let mut qw = make_percent_window(label, WindowKind::Monthly, used_pct, reset, None);
    if let (Some(ent), Some(rem)) = (item.entitlement, item.remaining) {
        qw.used_value = Some((ent - rem).max(0.0));
        qw.limit_value = Some(ent);
        qw.unit = "req".to_string();
    }
    Some(qw)
}

pub async fn fetch(client: &Client, settings: &BuiltinProviderSettings) -> ProviderSnapshot {
    let now = Utc::now().to_rfc3339();
    let Some((token, detected_path)) = find_copilot_token(settings) else {
        return ProviderSnapshot {
            id: "copilot".to_string(),
            name: "GitHub Copilot".to_string(),
            short_name: "COP".to_string(),
            category: ProviderCategory::CodingAgent,
            accent_color: "#6366F1".to_string(),
            status: ProviderStatus::NotConfigured,
            plan: None,
            source_label: "未検出 (github-copilot/apps.json)".to_string(),
            five_hour: None,
            weekly: None,
            extra_windows: Vec::new(),
            tokens: None,
            models: Vec::new(),
            detected_path: None,
            error_message: None,
            updated_at: now,
            pinned_in_minibar: settings.pinned_in_minibar,
        };
    };

    let resp = client
        .get("https://api.github.com/copilot_internal/user")
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "application/json")
        .header("Editor-Version", "vscode/1.107.0")
        .header("Editor-Plugin-Version", "copilot-chat/0.35.0")
        .header("User-Agent", "GitHubCopilotChat/0.35.0")
        .send()
        .await;

    match resp {
        Ok(r) if r.status().is_success() => match r.json::<CopilotUserResp>().await {
            Ok(data) => {
                let reset = data.quota_reset_date_utc;
                let mut weekly: Option<QuotaWindow> = None;
                let mut extra: Vec<QuotaWindow> = Vec::new();

                if let Some(snaps) = data.quota_snapshots {
                    if let Some(prem) = snaps.premium_interactions {
                        weekly = to_quota_window("Premium Requests", &prem, reset.clone());
                    }
                    if let Some(chat) = snaps.chat {
                        if let Some(w) = to_quota_window("Chat", &chat, reset.clone()) {
                            if weekly.is_none() {
                                weekly = Some(w);
                            } else {
                                extra.push(w);
                            }
                        }
                    }
                    if let Some(comp) = snaps.completions {
                        if let Some(w) = to_quota_window("Completions", &comp, reset) {
                            extra.push(w);
                        }
                    }
                }

                ProviderSnapshot {
                    id: "copilot".to_string(),
                    name: "GitHub Copilot".to_string(),
                    short_name: "COP".to_string(),
                    category: ProviderCategory::CodingAgent,
                    accent_color: "#6366F1".to_string(),
                    status: ProviderStatus::Connected,
                    plan: data.copilot_plan.map(|p| format!("Copilot {p}")),
                    source_label: "GitHub copilot_internal/user".to_string(),
                    five_hour: None,
                    weekly,
                    extra_windows: extra,
                    tokens: None,
                    models: Vec::new(),
                    detected_path: Some(detected_path),
                    error_message: None,
                    updated_at: now,
                    pinned_in_minibar: settings.pinned_in_minibar,
                }
            }
            Err(e) => ProviderSnapshot {
                id: "copilot".to_string(),
                name: "GitHub Copilot".to_string(),
                short_name: "COP".to_string(),
                category: ProviderCategory::CodingAgent,
                accent_color: "#6366F1".to_string(),
                status: ProviderStatus::Error,
                plan: None,
                source_label: "GitHub Copilot API".to_string(),
                five_hour: None,
                weekly: None,
                extra_windows: Vec::new(),
                tokens: None,
                models: Vec::new(),
                detected_path: Some(detected_path),
                error_message: Some(format!("レスポンス解析失敗: {e}")),
                updated_at: now,
                pinned_in_minibar: settings.pinned_in_minibar,
            },
        },
        Ok(r) => ProviderSnapshot {
            id: "copilot".to_string(),
            name: "GitHub Copilot".to_string(),
            short_name: "COP".to_string(),
            category: ProviderCategory::CodingAgent,
            accent_color: "#6366F1".to_string(),
            status: ProviderStatus::Error,
            plan: None,
            source_label: "GitHub Copilot API".to_string(),
            five_hour: None,
            weekly: None,
            extra_windows: Vec::new(),
            tokens: None,
            models: Vec::new(),
            detected_path: Some(detected_path),
            error_message: Some(format!("Copilot API HTTP {}", r.status().as_u16())),
            updated_at: now,
            pinned_in_minibar: settings.pinned_in_minibar,
        },
        Err(e) => ProviderSnapshot {
            id: "copilot".to_string(),
            name: "GitHub Copilot".to_string(),
            short_name: "COP".to_string(),
            category: ProviderCategory::CodingAgent,
            accent_color: "#6366F1".to_string(),
            status: ProviderStatus::Error,
            plan: None,
            source_label: "GitHub Copilot API".to_string(),
            five_hour: None,
            weekly: None,
            extra_windows: Vec::new(),
            tokens: None,
            models: Vec::new(),
            detected_path: Some(detected_path),
            error_message: Some(format!("通信エラー: {e}")),
            updated_at: now,
            pinned_in_minibar: settings.pinned_in_minibar,
        },
    }
}
