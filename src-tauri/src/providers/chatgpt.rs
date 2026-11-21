use crate::auth;
use crate::models::{
    BuiltinProviderSettings, ProviderCategory, ProviderSnapshot, ProviderStatus, QuotaWindow,
    TokenBreakdown, WindowKind,
};
use crate::providers::make_percent_window;
use chrono::{DateTime, Duration, TimeZone, Utc};
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use walkdir::WalkDir;

#[derive(Debug, Deserialize)]
struct WhamUsageResponse {
    plan_type: Option<String>,
    rate_limit: Option<WhamRateLimit>,
}

#[derive(Debug, Deserialize)]
struct WhamRateLimit {
    primary_window: Option<WhamWindow>,
    secondary_window: Option<WhamWindow>,
}

#[derive(Debug, Deserialize)]
struct WhamWindow {
    used_percent: Option<f64>,
    limit_window_seconds: Option<i64>,
    reset_after_seconds: Option<i64>,
    reset_at: Option<i64>,
}

struct CodexAuth {
    access_token: String,
    account_id: Option<String>,
    detected_path: String,
}

fn find_codex_auth(settings: &BuiltinProviderSettings) -> Option<CodexAuth> {
    if let Some(key) = settings.api_key.as_ref().filter(|s| !s.trim().is_empty()) {
        return Some(CodexAuth {
            access_token: key.trim().to_string(),
            account_id: settings.extra_id.clone(),
            detected_path: "設定のアクセストークン".to_string(),
        });
    }

    let mut candidates = Vec::new();
    if let Some(custom) = settings.custom_path.as_ref().filter(|s| !s.trim().is_empty()) {
        candidates.push(PathBuf::from(custom));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".codex").join("auth.json"));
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
        let tokens = v.get("tokens").unwrap_or(&v);
        if let Some(tok) = tokens
            .get("access_token")
            .or_else(|| tokens.get("accessToken"))
            .and_then(|x| x.as_str())
        {
            if !tok.trim().is_empty() {
                let account_id = tokens
                    .get("account_id")
                    .or_else(|| tokens.get("accountId"))
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                return Some(CodexAuth {
                    access_token: tok.to_string(),
                    account_id,
                    detected_path: path.display().to_string(),
                });
            }
        }
    }

    None
}

async fn exchange_chatgpt_cookie_for_token(
    client: &Client,
    cookie_header: &str,
) -> Result<(String, Option<String>), String> {
    let resp = client
        .get("https://chatgpt.com/api/auth/session")
        .header("Cookie", cookie_header)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("chatgpt.com 通信エラー: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "chatgpt.com session HTTP {}（再ログインしてください）",
            resp.status().as_u16()
        ));
    }
    let v = resp
        .json::<Value>()
        .await
        .map_err(|e| format!("Session JSON解析失敗: {e}"))?;
    let tok = v
        .get("accessToken")
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "ChatGPT セッションが期限切れです。再ログインしてください。".to_string())?;
    let acc_id = v
        .get("account")
        .and_then(|a| a.get("id"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());
    Ok((tok.to_string(), acc_id))
}

fn convert_wham_window(w: &WhamWindow) -> (WindowKind, QuotaWindow) {
    let window_secs = w.limit_window_seconds.unwrap_or(18_000);
    let (kind, label) = if window_secs <= 28_800 {
        (WindowKind::FiveHour, "5時間枠")
    } else if window_secs <= 90_000 {
        (WindowKind::Daily, "24時間枠")
    } else {
        (WindowKind::Weekly, "1週間枠")
    };

    let resets_at = w
        .reset_at
        .and_then(|ts| Utc.timestamp_opt(ts, 0).single())
        .map(|dt| dt.to_rfc3339());
    let used = w.used_percent.unwrap_or(0.0);
    (
        kind.clone(),
        make_percent_window(label, kind, used, resets_at, w.reset_after_seconds),
    )
}

struct CodexLocalScan {
    tokens: Option<TokenBreakdown>,
    fallback_five_hour: Option<QuotaWindow>,
    fallback_weekly: Option<QuotaWindow>,
    path: Option<String>,
}

fn scan_codex_sessions() -> CodexLocalScan {
    let Some(home) = dirs::home_dir() else {
        return CodexLocalScan {
            tokens: None,
            fallback_five_hour: None,
            fallback_weekly: None,
            path: None,
        };
    };
    let sessions_dir = home.join(".codex").join("sessions");
    if !sessions_dir.exists() {
        return CodexLocalScan {
            tokens: None,
            fallback_five_hour: None,
            fallback_weekly: None,
            path: None,
        };
    }

    let now = Utc::now();
    let cutoff_5h = now - Duration::hours(5);
    let cutoff_7d = now - Duration::days(7);

    let mut breakdown = TokenBreakdown::default();
    let mut found_tokens = false;
    let mut latest_rl_ts: Option<DateTime<Utc>> = None;
    let mut latest_5h: Option<QuotaWindow> = None;
    let mut latest_7d: Option<QuotaWindow> = None;

    for entry in WalkDir::new(&sessions_dir)
        .max_depth(5)
        .into_iter()
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        if entry.path().extension().and_then(|s| s.to_str()) != Some("jsonl") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                let mod_dt: DateTime<Utc> = modified.into();
                if mod_dt < now - Duration::days(8) {
                    continue;
                }
            }
        }

        let Ok(file) = fs::File::open(entry.path()) else {
            continue;
        };
        let reader = BufReader::new(file);
        for line in reader.lines().map_while(Result::ok) {
            if !line.contains("token_count") && !line.contains("rate_limits") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let ts = v
                .get("timestamp")
                .and_then(|t| t.as_str())
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or(now);

            let payload = v.get("payload").unwrap_or(&v);

            if let Some(rl) = payload.get("rate_limits") {
                let is_newer = latest_rl_ts.map(|prev| ts > prev).unwrap_or(true);
                if is_newer {
                    latest_rl_ts = Some(ts);
                    for key in ["primary", "secondary"] {
                        if let Some(win) = rl.get(key) {
                            if let Some(used_pct) = win.get("used_percent").and_then(|x| x.as_f64()) {
                                let w_mins = win
                                    .get("window_minutes")
                                    .and_then(|x| x.as_i64())
                                    .unwrap_or(if key == "primary" { 300 } else { 10080 });
                                let resets_at = win
                                    .get("resets_at")
                                    .and_then(|x| x.as_i64())
                                    .and_then(|sec| Utc.timestamp_opt(sec, 0).single())
                                    .map(|dt| dt.to_rfc3339());
                                if w_mins <= 480 {
                                    latest_5h = Some(make_percent_window(
                                        "5時間枠",
                                        WindowKind::FiveHour,
                                        used_pct,
                                        resets_at,
                                        None,
                                    ));
                                } else {
                                    latest_7d = Some(make_percent_window(
                                        "1週間枠",
                                        WindowKind::Weekly,
                                        used_pct,
                                        resets_at,
                                        None,
                                    ));
                                }
                            }
                        }
                    }
                }
            }

            if ts < cutoff_7d {
                continue;
            }

            if let Some(info) = payload.get("info").and_then(|i| i.get("last_token_usage")) {
                let inp = info
                    .get("input_tokens")
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0);
                let out = info
                    .get("output_tokens")
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0);
                let cached = info
                    .get("cached_input_tokens")
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0);
                let total = info
                    .get("total_tokens")
                    .and_then(|x| x.as_u64())
                    .unwrap_or(inp + out);
                if total > 0 {
                    found_tokens = true;
                    breakdown.window_7d_tokens += total;
                    breakdown.input_tokens_7d += inp;
                    breakdown.output_tokens_7d += out;
                    breakdown.cache_tokens_7d += cached;
                    if ts >= cutoff_5h {
                        breakdown.window_5h_tokens += total;
                    }
                }
            }
        }
    }

    let has_data = found_tokens || latest_5h.is_some() || latest_7d.is_some();
    CodexLocalScan {
        tokens: if found_tokens { Some(breakdown) } else { None },
        fallback_five_hour: latest_5h,
        fallback_weekly: latest_7d,
        path: if has_data {
            Some(sessions_dir.display().to_string())
        } else {
            None
        },
    }
}

async fn query_wham(
    client: &Client,
    access_token: &str,
    account_id: Option<&str>,
    cookie_header: Option<&str>,
) -> Result<WhamUsageResponse, String> {
    let mut req = client
        .get("https://chatgpt.com/backend-api/wham/usage")
        .header("Authorization", format!("Bearer {access_token}"))
        .header("Accept", "application/json");
    if let Some(acc) = account_id {
        req = req.header("ChatGPT-Account-ID", acc);
    }
    if let Some(cookie) = cookie_header {
        req = req.header("Cookie", cookie);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("通信エラー: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("ChatGPT Usage API HTTP {}", resp.status().as_u16()));
    }
    resp.json::<WhamUsageResponse>()
        .await
        .map_err(|e| format!("レスポンス解析失敗: {e}"))
}

pub async fn fetch(client: &Client, settings: &BuiltinProviderSettings) -> ProviderSnapshot {
    let now = Utc::now().to_rfc3339();
    let local = tokio::task::spawn_blocking(scan_codex_sessions)
        .await
        .unwrap_or(CodexLocalScan {
            tokens: None,
            fallback_five_hour: None,
            fallback_weekly: None,
            path: None,
        });

    let auth_local = find_codex_auth(settings);
    let mut five_hour: Option<QuotaWindow> = None;
    let mut weekly: Option<QuotaWindow> = None;
    let mut extra_windows: Vec<QuotaWindow> = Vec::new();
    let mut plan: Option<String> = None;
    let mut error_message: Option<String> = None;
    let mut status = ProviderStatus::NotConfigured;
    let mut source_label = "未接続（ログインまたはCodex CLI認証で取得）".to_string();
    let mut detected_path = auth_local
        .as_ref()
        .map(|a| a.detected_path.clone())
        .or(local.path);

    // 1. Try Codex CLI auth.json
    if let Some(a) = auth_local {
        match query_wham(client, &a.access_token, a.account_id.as_deref(), None).await {
            Ok(data) => {
                status = ProviderStatus::Connected;
                source_label = "Codex CLI / ChatGPT OAuth".to_string();
                plan = data.plan_type.map(|p| format!("ChatGPT {}", p.to_uppercase()));
                if let Some(rl) = data.rate_limit {
                    for win in [rl.primary_window, rl.secondary_window].into_iter().flatten() {
                        let (kind, qw) = convert_wham_window(&win);
                        match kind {
                            WindowKind::FiveHour if five_hour.is_none() => five_hour = Some(qw),
                            WindowKind::Weekly if weekly.is_none() => weekly = Some(qw),
                            _ => extra_windows.push(qw),
                        }
                    }
                }
            }
            Err(e) => {
                error_message = Some(e);
            }
        }
    }

    // 2. Try logged-in chatgpt.com WebView session cookie
    if status != ProviderStatus::Connected {
        if let Some(sess) = auth::get_session("chatgpt") {
            if let Some(cookie) = sess.cookie_header {
                match exchange_chatgpt_cookie_for_token(client, &cookie).await {
                    Ok((tok, acc_id)) => {
                        match query_wham(client, &tok, acc_id.as_deref(), Some(&cookie)).await {
                            Ok(data) => {
                                status = ProviderStatus::Connected;
                                source_label = "chatgpt.com ログインセッション".to_string();
                                detected_path = Some("アプリ内ログイン (chatgpt.com)".to_string());
                                error_message = None;
                                plan = data
                                    .plan_type
                                    .map(|p| format!("ChatGPT {}", p.to_uppercase()));
                                if let Some(rl) = data.rate_limit {
                                    for win in [rl.primary_window, rl.secondary_window]
                                        .into_iter()
                                        .flatten()
                                    {
                                        let (kind, qw) = convert_wham_window(&win);
                                        match kind {
                                            WindowKind::FiveHour if five_hour.is_none() => {
                                                five_hour = Some(qw)
                                            }
                                            WindowKind::Weekly if weekly.is_none() => {
                                                weekly = Some(qw)
                                            }
                                            _ => extra_windows.push(qw),
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                error_message = Some(e);
                            }
                        }
                    }
                    Err(e) => {
                        error_message = Some(e);
                    }
                }
            }
        }
    }

    // 3. Fallback to local session logs
    if status != ProviderStatus::Connected {
        if local.fallback_five_hour.is_some()
            || local.fallback_weekly.is_some()
            || local.tokens.is_some()
        {
            status = ProviderStatus::LocalOnly;
            source_label = "Codex ローカルセッションログ".to_string();
            five_hour = local.fallback_five_hour;
            weekly = local.fallback_weekly;
        } else if error_message.is_some() {
            status = ProviderStatus::Error;
        }
    }

    ProviderSnapshot {
        id: "chatgpt".to_string(),
        name: "ChatGPT / Codex".to_string(),
        short_name: "GPT".to_string(),
        category: ProviderCategory::Core,
        accent_color: "#10A37F".to_string(),
        status,
        plan,
        source_label,
        five_hour,
        weekly,
        extra_windows,
        tokens: local.tokens,
        models: Vec::new(),
        detected_path,
        error_message,
        updated_at: now,
        pinned_in_minibar: settings.pinned_in_minibar,
    }
}
