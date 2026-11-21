use crate::auth;
use crate::models::{
    BuiltinProviderSettings, ProviderCategory, ProviderSnapshot, ProviderStatus, QuotaWindow,
    WindowKind,
};
use crate::providers::{make_percent_window, make_value_window};
use chrono::Utc;
use reqwest::Client;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::path::PathBuf;

struct CursorAuth {
    token: String,
    detected_path: String,
    is_cookie: bool,
}

fn find_cursor_auth(settings: &BuiltinProviderSettings) -> Option<CursorAuth> {
    if let Some(key) = settings.api_key.as_ref().filter(|s| !s.trim().is_empty()) {
        let trimmed = key.trim().to_string();
        let is_cookie = trimmed.contains("WorkosCursorSessionToken=") || trimmed.contains("%3A%3A");
        return Some(CursorAuth {
            token: trimmed,
            detected_path: "設定のCursorトークン".to_string(),
            is_cookie,
        });
    }

    if let Some(sess) = auth::get_session("cursor") {
        if let Some(cookie) = sess.cookie_header.filter(|s| !s.trim().is_empty()) {
            return Some(CursorAuth {
                token: cookie,
                detected_path: "アプリ内ログイン (cursor.com)".to_string(),
                is_cookie: true,
            });
        }
    }

    let mut candidates = Vec::new();
    if let Some(custom) = settings.custom_path.as_ref().filter(|s| !s.trim().is_empty()) {
        candidates.push(PathBuf::from(custom));
    }
    if let Some(config_dir) = dirs::config_dir() {
        candidates.push(
            config_dir
                .join("Cursor")
                .join("User")
                .join("globalStorage")
                .join("state.vscdb"),
        );
    }

    for path in candidates {
        if !path.exists() {
            continue;
        }
        let Ok(conn) = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) else {
            continue;
        };
        let _ = conn.busy_timeout(std::time::Duration::from_millis(400));
        let token_res: Result<String, _> = conn.query_row(
            "SELECT value FROM ItemTable WHERE key = 'cursorAuth/accessToken'",
            [],
            |row| row.get(0),
        );
        if let Ok(tok) = token_res {
            let cleaned = tok.trim().trim_matches('"').to_string();
            if cleaned.len() > 20 && cleaned.starts_with("eyJ") {
                return Some(CursorAuth {
                    token: cleaned,
                    detected_path: path.display().to_string(),
                    is_cookie: false,
                });
            }
        }
    }

    None
}

pub async fn fetch(client: &Client, settings: &BuiltinProviderSettings) -> ProviderSnapshot {
    let now = Utc::now().to_rfc3339();
    let settings_clone = settings.clone();
    let auth = tokio::task::spawn_blocking(move || find_cursor_auth(&settings_clone))
        .await
        .ok()
        .flatten();

    let Some(a) = auth else {
        return ProviderSnapshot {
            id: "cursor".to_string(),
            name: "Cursor".to_string(),
            short_name: "CUR".to_string(),
            category: ProviderCategory::CodingAgent,
            accent_color: "#F59E0B".to_string(),
            status: ProviderStatus::NotConfigured,
            plan: None,
            source_label: "未検出 (Cursor state.vscdb)".to_string(),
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

    let mut req = client
        .get("https://cursor.com/api/usage-summary")
        .header("Accept", "application/json");
    if a.is_cookie {
        let cookie_val = if a.token.contains("WorkosCursorSessionToken=") {
            a.token.clone()
        } else {
            format!("WorkosCursorSessionToken={}", a.token)
        };
        req = req.header("Cookie", cookie_val);
    } else {
        req = req.header("Authorization", format!("Bearer {}", a.token));
    }

    match req.send().await {
        Ok(r) if r.status().is_success() => {
            if let Ok(v) = r.json::<Value>().await {
                let plan = v
                    .get("membershipType")
                    .and_then(|x| x.as_str())
                    .map(|s| format!("Cursor {}", s.to_uppercase()));
                let reset_at = v
                    .get("billingCycleEnd")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());

                let mut weekly: Option<QuotaWindow> = None;
                let mut extra_windows: Vec<QuotaWindow> = Vec::new();

                if let Some(plan_obj) = v
                    .get("individualUsage")
                    .and_then(|u| u.get("plan"))
                {
                    if let Some(pct) = plan_obj.get("totalPercentUsed").and_then(|x| x.as_f64()) {
                        weekly = Some(make_percent_window(
                            "サイクル使用率",
                            WindowKind::Monthly,
                            pct,
                            reset_at.clone(),
                            None,
                        ));
                    } else if let (Some(used), Some(limit)) = (
                        plan_obj.get("used").and_then(|x| x.as_f64()),
                        plan_obj.get("limit").and_then(|x| x.as_f64()),
                    ) {
                        weekly = Some(make_value_window(
                            "サイクル使用量",
                            WindowKind::Monthly,
                            used,
                            Some(limit),
                            "credits",
                            reset_at.clone(),
                        ));
                    }
                }

                if let Some(on_demand) = v
                    .get("individualUsage")
                    .and_then(|u| u.get("onDemand"))
                {
                    if let Some(used) = on_demand.get("used").and_then(|x| x.as_f64()) {
                        if used > 0.0 {
                            let limit = on_demand.get("limit").and_then(|x| x.as_f64());
                            extra_windows.push(make_value_window(
                                "On-Demand",
                                WindowKind::Monthly,
                                used / 100.0,
                                limit.map(|l| l / 100.0),
                                "USD",
                                reset_at,
                            ));
                        }
                    }
                }

                return ProviderSnapshot {
                    id: "cursor".to_string(),
                    name: "Cursor".to_string(),
                    short_name: "CUR".to_string(),
                    category: ProviderCategory::CodingAgent,
                    accent_color: "#F59E0B".to_string(),
                    status: ProviderStatus::Connected,
                    plan,
                    source_label: "Cursor usage-summary API".to_string(),
                    five_hour: None,
                    weekly,
                    extra_windows,
                    tokens: None,
                    models: Vec::new(),
                    detected_path: Some(a.detected_path),
                    error_message: None,
                    updated_at: now,
                    pinned_in_minibar: settings.pinned_in_minibar,
                };
            }
            ProviderSnapshot {
                id: "cursor".to_string(),
                name: "Cursor".to_string(),
                short_name: "CUR".to_string(),
                category: ProviderCategory::CodingAgent,
                accent_color: "#F59E0B".to_string(),
                status: ProviderStatus::Error,
                plan: None,
                source_label: "Cursor API".to_string(),
                five_hour: None,
                weekly: None,
                extra_windows: Vec::new(),
                tokens: None,
                models: Vec::new(),
                detected_path: Some(a.detected_path),
                error_message: Some("レスポンス解析に失敗しました".to_string()),
                updated_at: now,
                pinned_in_minibar: settings.pinned_in_minibar,
            }
        }
        Ok(r) => ProviderSnapshot {
            id: "cursor".to_string(),
            name: "Cursor".to_string(),
            short_name: "CUR".to_string(),
            category: ProviderCategory::CodingAgent,
            accent_color: "#F59E0B".to_string(),
            status: ProviderStatus::Error,
            plan: None,
            source_label: "Cursor API".to_string(),
            five_hour: None,
            weekly: None,
            extra_windows: Vec::new(),
            tokens: None,
            models: Vec::new(),
            detected_path: Some(a.detected_path),
            error_message: Some(format!(
                "Cursor API HTTP {}（設定画面から WorkosCursorSessionToken を入力すると取得できます）",
                r.status().as_u16()
            )),
            updated_at: now,
            pinned_in_minibar: settings.pinned_in_minibar,
        },
        Err(e) => ProviderSnapshot {
            id: "cursor".to_string(),
            name: "Cursor".to_string(),
            short_name: "CUR".to_string(),
            category: ProviderCategory::CodingAgent,
            accent_color: "#F59E0B".to_string(),
            status: ProviderStatus::Error,
            plan: None,
            source_label: "Cursor API".to_string(),
            five_hour: None,
            weekly: None,
            extra_windows: Vec::new(),
            tokens: None,
            models: Vec::new(),
            detected_path: Some(a.detected_path),
            error_message: Some(format!("通信エラー: {e}")),
            updated_at: now,
            pinned_in_minibar: settings.pinned_in_minibar,
        },
    }
}
