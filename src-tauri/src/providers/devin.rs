use crate::models::{
    BuiltinProviderSettings, ProviderCategory, ProviderSnapshot, ProviderStatus, WindowKind,
};
use crate::providers::make_value_window;
use chrono::{DateTime, Duration, Utc};
use reqwest::Client;
use serde_json::Value;

fn find_devin_api_key(settings: &BuiltinProviderSettings) -> Option<(String, String)> {
    if let Some(key) = settings.api_key.as_ref().filter(|s| !s.trim().is_empty()) {
        return Some((key.trim().to_string(), "設定のDevin APIキー".to_string()));
    }
    if let Ok(env_key) = std::env::var("DEVIN_API_KEY") {
        if !env_key.trim().is_empty() {
            return Some((env_key.trim().to_string(), "env:DEVIN_API_KEY".to_string()));
        }
    }
    None
}

pub async fn fetch(client: &Client, settings: &BuiltinProviderSettings) -> ProviderSnapshot {
    let now = Utc::now();
    let now_iso = now.to_rfc3339();
    let limit_5h = settings.budget_5h_units.unwrap_or(15.0);
    let limit_7d = settings.budget_7d_units.unwrap_or(100.0);

    let Some((api_key, detected)) = find_devin_api_key(settings) else {
        return ProviderSnapshot {
            id: "devin".to_string(),
            name: "Devin".to_string(),
            short_name: "DEV".to_string(),
            category: ProviderCategory::Harness,
            accent_color: "#22D3EE".to_string(),
            status: ProviderStatus::NotConfigured,
            plan: None,
            source_label: "未設定 (DEVIN_API_KEY / 設定から登録)".to_string(),
            five_hour: None,
            weekly: None,
            extra_windows: Vec::new(),
            tokens: None,
            models: Vec::new(),
            detected_path: None,
            error_message: None,
            updated_at: now_iso,
            pinned_in_minibar: settings.pinned_in_minibar,
        };
    };

    // If user_id is configured, query Enterprise Consumption Daily endpoint; otherwise inspect /v1/sessions
    if let Some(user_id) = settings.extra_id.as_ref().filter(|s| !s.trim().is_empty()) {
        let start_date = (now - Duration::days(7)).format("%Y-%m-%d").to_string();
        let end_date = now.format("%Y-%m-%d").to_string();
        let url = format!(
            "https://api.devin.ai/v2/enterprise/consumption/daily/{}?start_date={}&end_date={}",
            user_id.trim(),
            start_date,
            end_date
        );
        match client
            .get(&url)
            .header("Authorization", format!("Bearer {api_key}"))
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => {
                if let Ok(v) = r.json::<Value>().await {
                    let mut acu_7d = 0.0;
                    let mut acu_today = 0.0;
                    let today_str = now.format("%Y-%m-%d").to_string();
                    let items = v
                        .get("consumption")
                        .or_else(|| v.get("items"))
                        .or_else(|| v.get("data"))
                        .and_then(|x| x.as_array())
                        .cloned()
                        .unwrap_or_default();
                    for item in items {
                        let acu = item
                            .get("acu_used")
                            .or_else(|| item.get("acus"))
                            .or_else(|| item.get("total_acus"))
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.0);
                        acu_7d += acu;
                        if item.get("date").and_then(|d| d.as_str()) == Some(today_str.as_str()) {
                            acu_today += acu;
                        }
                    }

                    return ProviderSnapshot {
                        id: "devin".to_string(),
                        name: "Devin".to_string(),
                        short_name: "DEV".to_string(),
                        category: ProviderCategory::Harness,
                        accent_color: "#22D3EE".to_string(),
                        status: ProviderStatus::Connected,
                        plan: Some("Enterprise / Team ACU".to_string()),
                        source_label: "Devin Consumption API v2".to_string(),
                        five_hour: Some(make_value_window(
                            "当日 ACU",
                            WindowKind::Daily,
                            (acu_today * 100.0).round() / 100.0,
                            Some(limit_5h),
                            "ACU",
                            None,
                        )),
                        weekly: Some(make_value_window(
                            "1週間 ACU",
                            WindowKind::Weekly,
                            (acu_7d * 100.0).round() / 100.0,
                            Some(limit_7d),
                            "ACU",
                            None,
                        )),
                        extra_windows: Vec::new(),
                        tokens: None,
                        models: Vec::new(),
                        detected_path: Some(detected),
                        error_message: None,
                        updated_at: now_iso,
                        pinned_in_minibar: settings.pinned_in_minibar,
                    };
                }
            }
            Ok(r) => {
                let code = r.status().as_u16();
                return ProviderSnapshot {
                    id: "devin".to_string(),
                    name: "Devin".to_string(),
                    short_name: "DEV".to_string(),
                    category: ProviderCategory::Harness,
                    accent_color: "#22D3EE".to_string(),
                    status: ProviderStatus::Error,
                    plan: None,
                    source_label: "Devin Consumption API v2".to_string(),
                    five_hour: None,
                    weekly: None,
                    extra_windows: Vec::new(),
                    tokens: None,
                    models: Vec::new(),
                    detected_path: Some(detected),
                    error_message: Some(format!("Devin API HTTP {code}")),
                    updated_at: now_iso,
                    pinned_in_minibar: settings.pinned_in_minibar,
                };
            }
            Err(e) => {
                return ProviderSnapshot {
                    id: "devin".to_string(),
                    name: "Devin".to_string(),
                    short_name: "DEV".to_string(),
                    category: ProviderCategory::Harness,
                    accent_color: "#22D3EE".to_string(),
                    status: ProviderStatus::Error,
                    plan: None,
                    source_label: "Devin API".to_string(),
                    five_hour: None,
                    weekly: None,
                    extra_windows: Vec::new(),
                    tokens: None,
                    models: Vec::new(),
                    detected_path: Some(detected),
                    error_message: Some(format!("通信エラー: {e}")),
                    updated_at: now_iso,
                    pinned_in_minibar: settings.pinned_in_minibar,
                };
            }
        }
    }

    // Fallback: Standard Devin v1 sessions list to count 5h / 7d sessions or ACUs
    let resp = client
        .get("https://api.devin.ai/v1/sessions?limit=100")
        .header("Authorization", format!("Bearer {api_key}"))
        .send()
        .await;

    match resp {
        Ok(r) if r.status().is_success() => {
            if let Ok(v) = r.json::<Value>().await {
                let cutoff_5h = now - Duration::hours(5);
                let cutoff_7d = now - Duration::days(7);
                let sessions = v
                    .get("sessions")
                    .and_then(|x| x.as_array())
                    .or_else(|| v.as_array())
                    .cloned()
                    .unwrap_or_default();

                let mut acu_5h = 0.0;
                let mut acu_7d = 0.0;
                let mut has_acu_field = false;
                let mut count_5h = 0.0;
                let mut count_7d = 0.0;

                for s in sessions {
                    let ts = s
                        .get("created_at")
                        .and_then(|x| x.as_str())
                        .and_then(|st| DateTime::parse_from_rfc3339(st).ok())
                        .map(|d| d.with_timezone(&Utc));
                    let Some(ts) = ts else {
                        continue;
                    };
                    if ts < cutoff_7d {
                        continue;
                    }
                    count_7d += 1.0;
                    if ts >= cutoff_5h {
                        count_5h += 1.0;
                    }
                    if let Some(acu) = s
                        .get("acu_used")
                        .or_else(|| s.get("acus"))
                        .and_then(|x| x.as_f64())
                    {
                        has_acu_field = true;
                        acu_7d += acu;
                        if ts >= cutoff_5h {
                            acu_5h += acu;
                        }
                    }
                }

                let (u5, u7, unit) = if has_acu_field {
                    (
                        (acu_5h * 100.0).round() / 100.0,
                        (acu_7d * 100.0).round() / 100.0,
                        "ACU",
                    )
                } else {
                    (count_5h, count_7d, "sessions")
                };

                return ProviderSnapshot {
                    id: "devin".to_string(),
                    name: "Devin".to_string(),
                    short_name: "DEV".to_string(),
                    category: ProviderCategory::Harness,
                    accent_color: "#22D3EE".to_string(),
                    status: ProviderStatus::Connected,
                    plan: Some("Devin API v1".to_string()),
                    source_label: "Devin Sessions API".to_string(),
                    five_hour: Some(make_value_window(
                        "5時間枠",
                        WindowKind::FiveHour,
                        u5,
                        Some(limit_5h),
                        unit,
                        None,
                    )),
                    weekly: Some(make_value_window(
                        "1週間枠",
                        WindowKind::Weekly,
                        u7,
                        Some(limit_7d),
                        unit,
                        None,
                    )),
                    extra_windows: Vec::new(),
                    tokens: None,
                    models: Vec::new(),
                    detected_path: Some(detected),
                    error_message: None,
                    updated_at: now_iso,
                    pinned_in_minibar: settings.pinned_in_minibar,
                };
            }
            ProviderSnapshot {
                id: "devin".to_string(),
                name: "Devin".to_string(),
                short_name: "DEV".to_string(),
                category: ProviderCategory::Harness,
                accent_color: "#22D3EE".to_string(),
                status: ProviderStatus::Error,
                plan: None,
                source_label: "Devin API".to_string(),
                five_hour: None,
                weekly: None,
                extra_windows: Vec::new(),
                tokens: None,
                models: Vec::new(),
                detected_path: Some(detected),
                error_message: Some("Devin レスポンス解析失敗".to_string()),
                updated_at: now_iso,
                pinned_in_minibar: settings.pinned_in_minibar,
            }
        }
        Ok(r) => ProviderSnapshot {
            id: "devin".to_string(),
            name: "Devin".to_string(),
            short_name: "DEV".to_string(),
            category: ProviderCategory::Harness,
            accent_color: "#22D3EE".to_string(),
            status: ProviderStatus::Error,
            plan: None,
            source_label: "Devin API".to_string(),
            five_hour: None,
            weekly: None,
            extra_windows: Vec::new(),
            tokens: None,
            models: Vec::new(),
            detected_path: Some(detected),
            error_message: Some(format!("Devin API HTTP {}", r.status().as_u16())),
            updated_at: now_iso,
            pinned_in_minibar: settings.pinned_in_minibar,
        },
        Err(e) => ProviderSnapshot {
            id: "devin".to_string(),
            name: "Devin".to_string(),
            short_name: "DEV".to_string(),
            category: ProviderCategory::Harness,
            accent_color: "#22D3EE".to_string(),
            status: ProviderStatus::Error,
            plan: None,
            source_label: "Devin API".to_string(),
            five_hour: None,
            weekly: None,
            extra_windows: Vec::new(),
            tokens: None,
            models: Vec::new(),
            detected_path: Some(detected),
            error_message: Some(format!("通信エラー: {e}")),
            updated_at: now_iso,
            pinned_in_minibar: settings.pinned_in_minibar,
        },
    }
}
