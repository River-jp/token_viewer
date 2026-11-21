use crate::models::{
    CustomProviderConfig, CustomProviderKind, ProviderSnapshot, ProviderStatus, TokenBreakdown,
    WindowKind,
};
use crate::providers::{make_percent_window, make_value_window};
use chrono::{DateTime, Duration, Utc};
use reqwest::{Client, Method};
use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use walkdir::WalkDir;

fn extract_dot_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = root;
    for seg in path.split('.').filter(|s| !s.is_empty()) {
        if let Ok(idx) = seg.parse::<usize>() {
            cur = cur.get(idx)?;
        } else {
            cur = cur.get(seg)?;
        }
    }
    Some(cur)
}

fn scan_generic_jsonl(dir: &PathBuf) -> Option<TokenBreakdown> {
    if !dir.exists() {
        return None;
    }
    let now = Utc::now();
    let cutoff_5h = now - Duration::hours(5);
    let cutoff_7d = now - Duration::days(7);

    let mut breakdown = TokenBreakdown::default();
    let mut found = false;

    for entry in WalkDir::new(dir).max_depth(4).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let ext = entry.path().extension().and_then(|s| s.to_str());
        if ext != Some("jsonl") && ext != Some("json") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let mod_dt: DateTime<Utc> = modified.into();
        if mod_dt < cutoff_7d {
            continue;
        }
        let Ok(file) = fs::File::open(entry.path()) else {
            continue;
        };
        let reader = BufReader::new(file);
        for line in reader.lines().map_while(Result::ok) {
            if !line.contains("token") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let ts = v
                .get("timestamp")
                .or_else(|| v.get("created_at"))
                .and_then(|x| x.as_str())
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or(mod_dt);
            if ts < cutoff_7d {
                continue;
            }
            let u = v
                .get("usage")
                .or_else(|| v.get("tokens"))
                .unwrap_or(&v);
            let inp = u
                .get("input_tokens")
                .or_else(|| u.get("prompt_tokens"))
                .or_else(|| u.get("input"))
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let out = u
                .get("output_tokens")
                .or_else(|| u.get("completion_tokens"))
                .or_else(|| u.get("output"))
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let total = u
                .get("total_tokens")
                .or_else(|| u.get("total"))
                .and_then(|x| x.as_u64())
                .unwrap_or(inp + out);
            if total > 0 {
                found = true;
                breakdown.window_7d_tokens += total;
                breakdown.input_tokens_7d += inp;
                breakdown.output_tokens_7d += out;
                if ts >= cutoff_5h {
                    breakdown.window_5h_tokens += total;
                }
            }
        }
    }

    if found {
        Some(breakdown)
    } else {
        None
    }
}

pub async fn fetch(client: &Client, cfg: &CustomProviderConfig) -> ProviderSnapshot {
    let now = Utc::now().to_rfc3339();
    match cfg.kind {
        CustomProviderKind::HttpJson => {
            let Some(url) = cfg.endpoint_url.as_ref().filter(|s| !s.trim().is_empty()) else {
                return ProviderSnapshot {
                    id: cfg.id.clone(),
                    name: cfg.name.clone(),
                    short_name: cfg.short_name.clone(),
                    category: cfg.category.clone(),
                    accent_color: cfg.accent_color.clone(),
                    status: ProviderStatus::NotConfigured,
                    plan: Some("Custom HTTP Plugin".to_string()),
                    source_label: "エンドポイント未設定".to_string(),
                    five_hour: None,
                    weekly: None,
                    extra_windows: Vec::new(),
                    tokens: None,
                    models: Vec::new(),
                    detected_path: None,
                    error_message: None,
                    updated_at: now,
                    pinned_in_minibar: cfg.pinned_in_minibar,
                };
            };

            let method = cfg
                .http_method
                .as_deref()
                .and_then(|m| Method::from_bytes(m.to_uppercase().as_bytes()).ok())
                .unwrap_or(Method::GET);

            let mut req = client.request(method, url);
            for (k, v) in &cfg.headers {
                req = req.header(k, v);
            }

            match req.send().await {
                Ok(r) if r.status().is_success() => match r.json::<Value>().await {
                    Ok(json) => {
                        let r5 = cfg
                            .five_hour_reset_path
                            .as_deref()
                            .and_then(|p| extract_dot_path(&json, p))
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string());
                        let r7 = cfg
                            .weekly_reset_path
                            .as_deref()
                            .and_then(|p| extract_dot_path(&json, p))
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string());

                        let five_hour = cfg
                            .five_hour_percent_path
                            .as_deref()
                            .and_then(|p| extract_dot_path(&json, p))
                            .and_then(|v| v.as_f64())
                            .map(|pct| {
                                make_percent_window("5時間枠", WindowKind::FiveHour, pct, r5, None)
                            });
                        let weekly = cfg
                            .weekly_percent_path
                            .as_deref()
                            .and_then(|p| extract_dot_path(&json, p))
                            .and_then(|v| v.as_f64())
                            .map(|pct| {
                                make_percent_window("1週間枠", WindowKind::Weekly, pct, r7, None)
                            });

                        ProviderSnapshot {
                            id: cfg.id.clone(),
                            name: cfg.name.clone(),
                            short_name: cfg.short_name.clone(),
                            category: cfg.category.clone(),
                            accent_color: cfg.accent_color.clone(),
                            status: ProviderStatus::Connected,
                            plan: Some("Custom HTTP".to_string()),
                            source_label: url.clone(),
                            five_hour,
                            weekly,
                            extra_windows: Vec::new(),
                            tokens: None,
                            models: Vec::new(),
                            detected_path: Some(url.clone()),
                            error_message: None,
                            updated_at: now,
                            pinned_in_minibar: cfg.pinned_in_minibar,
                        }
                    }
                    Err(e) => ProviderSnapshot {
                        id: cfg.id.clone(),
                        name: cfg.name.clone(),
                        short_name: cfg.short_name.clone(),
                        category: cfg.category.clone(),
                        accent_color: cfg.accent_color.clone(),
                        status: ProviderStatus::Error,
                        plan: Some("Custom HTTP".to_string()),
                        source_label: url.clone(),
                        five_hour: None,
                        weekly: None,
                        extra_windows: Vec::new(),
                        tokens: None,
                        models: Vec::new(),
                        detected_path: Some(url.clone()),
                        error_message: Some(format!("JSON解析失敗: {e}")),
                        updated_at: now,
                        pinned_in_minibar: cfg.pinned_in_minibar,
                    },
                },
                Ok(r) => ProviderSnapshot {
                    id: cfg.id.clone(),
                    name: cfg.name.clone(),
                    short_name: cfg.short_name.clone(),
                    category: cfg.category.clone(),
                    accent_color: cfg.accent_color.clone(),
                    status: ProviderStatus::Error,
                    plan: Some("Custom HTTP".to_string()),
                    source_label: url.clone(),
                    five_hour: None,
                    weekly: None,
                    extra_windows: Vec::new(),
                    tokens: None,
                    models: Vec::new(),
                    detected_path: Some(url.clone()),
                    error_message: Some(format!("HTTP {}", r.status().as_u16())),
                    updated_at: now,
                    pinned_in_minibar: cfg.pinned_in_minibar,
                },
                Err(e) => ProviderSnapshot {
                    id: cfg.id.clone(),
                    name: cfg.name.clone(),
                    short_name: cfg.short_name.clone(),
                    category: cfg.category.clone(),
                    accent_color: cfg.accent_color.clone(),
                    status: ProviderStatus::Error,
                    plan: Some("Custom HTTP".to_string()),
                    source_label: url.clone(),
                    five_hour: None,
                    weekly: None,
                    extra_windows: Vec::new(),
                    tokens: None,
                    models: Vec::new(),
                    detected_path: Some(url.clone()),
                    error_message: Some(format!("通信エラー: {e}")),
                    updated_at: now,
                    pinned_in_minibar: cfg.pinned_in_minibar,
                },
            }
        }
        CustomProviderKind::LocalJsonl => {
            let dir = cfg.log_dir.as_ref().map(PathBuf::from);
            let tokens = match dir.clone() {
                Some(d) => tokio::task::spawn_blocking(move || scan_generic_jsonl(&d))
                    .await
                    .ok()
                    .flatten(),
                None => None,
            };
            let (status, five_hour, weekly) = if let Some(ref t) = tokens {
                (
                    ProviderStatus::LocalOnly,
                    Some(make_value_window(
                        "5時間トークン",
                        WindowKind::FiveHour,
                        t.window_5h_tokens as f64,
                        cfg.budget_5h_tokens.map(|v| v as f64),
                        "tokens",
                        None,
                    )),
                    Some(make_value_window(
                        "1週間トークン",
                        WindowKind::Weekly,
                        t.window_7d_tokens as f64,
                        cfg.budget_7d_tokens.map(|v| v as f64),
                        "tokens",
                        None,
                    )),
                )
            } else {
                (ProviderStatus::NotConfigured, None, None)
            };

            ProviderSnapshot {
                id: cfg.id.clone(),
                name: cfg.name.clone(),
                short_name: cfg.short_name.clone(),
                category: cfg.category.clone(),
                accent_color: cfg.accent_color.clone(),
                status,
                plan: Some("Local JSONL".to_string()),
                source_label: cfg
                    .log_dir
                    .clone()
                    .unwrap_or_else(|| "ログパス未設定".to_string()),
                five_hour,
                weekly,
                extra_windows: Vec::new(),
                tokens,
                models: Vec::new(),
                detected_path: cfg.log_dir.clone(),
                error_message: None,
                updated_at: now,
                pinned_in_minibar: cfg.pinned_in_minibar,
            }
        }
        CustomProviderKind::Manual => {
            let unit = cfg.manual_unit.as_deref().unwrap_or("units");
            let five_hour = cfg.manual_5h_used.map(|u| {
                make_value_window(
                    "5時間枠",
                    WindowKind::FiveHour,
                    u,
                    cfg.manual_5h_limit,
                    unit,
                    None,
                )
            });
            let weekly = cfg.manual_7d_used.map(|u| {
                make_value_window(
                    "1週間枠",
                    WindowKind::Weekly,
                    u,
                    cfg.manual_7d_limit,
                    unit,
                    None,
                )
            });

            ProviderSnapshot {
                id: cfg.id.clone(),
                name: cfg.name.clone(),
                short_name: cfg.short_name.clone(),
                category: cfg.category.clone(),
                accent_color: cfg.accent_color.clone(),
                status: ProviderStatus::LocalOnly,
                plan: Some("Manual Tracker".to_string()),
                source_label: "手動トラッキング".to_string(),
                five_hour,
                weekly,
                extra_windows: Vec::new(),
                tokens: None,
                models: Vec::new(),
                detected_path: None,
                error_message: None,
                updated_at: now,
                pinned_in_minibar: cfg.pinned_in_minibar,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_extract_dot_path() {
        let data = json!({
            "usage": {
                "five_hour": { "utilization": 37.5 },
                "buckets": [{ "percent": 82.0 }]
            }
        });
        assert_eq!(
            extract_dot_path(&data, "usage.five_hour.utilization").and_then(|v| v.as_f64()),
            Some(37.5)
        );
        assert_eq!(
            extract_dot_path(&data, "usage.buckets.0.percent").and_then(|v| v.as_f64()),
            Some(82.0)
        );
        assert!(extract_dot_path(&data, "usage.missing").is_none());
    }
}

