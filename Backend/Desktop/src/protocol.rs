// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//
// Protocol registry: CSQTT, CSQTTR и ToTS.
// Device ID передаётся только ядру CSQTT 2.1.9.

use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD}, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::ConfigItem;
use crate::settings::Settings;

pub const CORE_LISTEN_PORT: u16 = 52230;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ProtocolKind {
    Csqtt,
    Csqttr,
    Tots,
}

impl ProtocolKind {
    pub fn from_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_uppercase().as_str() {
            "CSQTT" | "CSQTT 2.1.9" | "CSQTT 2.5.1" => Some(Self::Csqtt),
            "CSQTTR" | "CSQTTR 2.5.2" => Some(Self::Csqttr),
            "TOTS" => Some(Self::Tots),
            _ => None,
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Csqtt => "CSQTT",
            Self::Csqttr => "CSQTTR",
            Self::Tots => "ToTS",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Csqtt => "CSQTT (VK Calls)",
            Self::Csqttr => "CSQTTR",
            Self::Tots => "ToTS",
        }
    }

    pub fn repo(&self) -> &'static str {
        match self {
            Self::Csqtt => "Endlad2/csqtt-core",
            Self::Csqttr => "Endlad2/csqttr-core",
            Self::Tots => "Endlad2/ToTS",
        }
    }

    pub fn description(&self) -> &'static str {
        match self {
            Self::Csqtt => "Оригинальный протокол на базе VK Calls, TURN и WRAP.",
            Self::Csqttr => "CSQTTR 2.5.2.",
            Self::Tots => "ToTS: multi-provider transport (VK, Jazz, Ya Docs, Mail Docs, Cups).",
        }
    }

    pub fn core_asset(&self) -> &'static str {
        match self {
            Self::Csqtt => crate::core_manager::csqtt_asset_name(),
            Self::Csqttr => crate::core_manager::csqttr_asset_name(),
            Self::Tots => crate::core_manager::tots_asset_name(),
        }
    }

    pub fn local_filename(&self) -> &'static str {
        match self {
            Self::Csqtt => crate::core_manager::csqtt_local_filename(),
            Self::Csqttr => crate::core_manager::csqttr_local_filename(),
            Self::Tots => crate::core_manager::tots_local_filename(),
        }
    }
}

pub fn supported_protocols() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "id": "CSQTT 2.1.9",
            "displayName": "CSQTT 2.1.9",
            "repo": "Endlad2/csqtt-core",
            "realtime": true,
            "description": "Plain links; pinned release 2026.09.17.17.36.",
            "coreAsset": crate::core_manager::csqtt_asset_name(),
        }),
        serde_json::json!({
            "id": "CSQTT 2.5.1",
            "displayName": "CSQTT 2.5.1 ⚠",
            "repo": "Endlad2/csqtt-core",
            "realtime": true,
            "description": "Latest CSQTT core; DTLS compatibility warning.",
            "coreAsset": crate::core_manager::csqtt_asset_name(),
        }),
        serde_json::json!({
            "id": "CSQTTR",
            "displayName": "CSQTTR",
            "repo": "Endlad2/csqttr-core",
            "realtime": true,
            "description": "CSQTTR 2.5.2.",
            "coreAsset": crate::core_manager::csqttr_asset_name(),
        }),
        serde_json::json!({
            "id": "ToTS",
            "displayName": "ToTS",
            "repo": "Endlad2/ToTS",
            "realtime": true,
            "description": "Multi-provider ToTS tunnel.",
            "coreAsset": crate::core_manager::tots_asset_name(),
        }),
    ]
}

pub fn settings_keys_for(kind: ProtocolKind) -> Vec<&'static str> {
    match kind {
        ProtocolKind::Csqtt => vec![
            "peer", "vkHashes", "password", "workers", "autoApiWorkers",
            "authMode", "externalHashesUrl", "obfs", "fingerprint", "clientIds",
            "captchaMode", "vkAuthMode", "turnTransport",
            "allowHashRedistribution", "validateVkHashes",
            "shareVpn", "desktopSocks5Mode", "showCoreLogs",
            "ipRoutingMode", "ipRoutingIps",
        ],
        ProtocolKind::Csqttr => vec![
            "peer", "vkHashes", "password", "workers", "autoApiWorkers",
            "authMode", "externalHashesUrl", "obfs", "fingerprint", "clientIds",
            "captchaMode", "vkAuthMode", "turnTransport",
            "allowHashRedistribution", "validateVkHashes",
            "shareVpn", "desktopSocks5Mode", "showCoreLogs",
            "ipRoutingMode", "ipRoutingIps",
        ],
        ProtocolKind::Tots => vec![
            "totsWorkers", "autoApiWorkers", "totsMtu", "totsRelayOnly",
            "totsVkEnabled", "totsJazzEnabled", "totsYaDocsEnabled",
            "totsMailDocsEnabled", "totsCupsEnabled", "totsMaxEnabled", "totsTelemostEnabled",
            "totsVkPercent", "totsJazzPercent", "totsYaDocsPercent",
            "totsMailDocsPercent", "totsCupsPercent", "totsMaxPercent", "totsTelemostPercent",
            "totsVkAuthMode", "totsVkCallLinks",
            "totsJazzRoomName", "totsJazzRandomName",
            "totsJazzData", "totsYaDocsData", "totsMailDocsData", "totsCupsData", "totsMaxData", "totsTelemostData",
            "showCoreLogs", "ipRoutingMode", "ipRoutingIps",
        ],
    }
}

pub fn build_args(
    config: &ConfigItem,
    settings: &Settings,
    listen_port: u16,
) -> Result<Vec<String>> {
    let kind = ProtocolKind::from_id(&config.protocol)
        .unwrap_or(ProtocolKind::Csqtt);

    Ok(match kind {
        ProtocolKind::Csqtt | ProtocolKind::Csqttr => build_csqtt_args(config, settings, listen_port),
        ProtocolKind::Tots => build_tots_args(config, settings)?,
    })
}


#[derive(Debug, Clone, Deserialize)]
pub struct TotsUriConfig {
    #[serde(default)]
    pub version: u32,
    pub peer: String,
    pub webrtc_port: u16,
    pub turn_port: u16,
    pub password: String,
    pub device_id: String,
    pub provider: String,
    #[serde(default)]
    pub provider_data: Value,
    #[serde(default = "default_tots_mtu")]
    pub mtu: u16,
}

fn default_tots_mtu() -> u16 { 1200 }

const TOTS_PROVIDERS: [&str; 7] = ["vk", "jazz", "ya-docs", "mail-docs", "cups", "max", "telemost"];

pub fn parse_tots_uri(link: &str) -> Result<TotsUriConfig> {
    let trimmed = link.trim();
    let (_, payload) = trimmed.split_once("://")
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("tots"))
        .ok_or_else(|| anyhow!("invalid ToTS scheme"))?;
    let encoded = payload.trim();
    let bytes = URL_SAFE_NO_PAD.decode(encoded)
        .or_else(|_| URL_SAFE.decode(encoded))
        .map_err(|e| anyhow!("invalid ToTS base64: {e}"))?;
    let mut cfg: TotsUriConfig = serde_json::from_slice(&bytes)
        .map_err(|e| anyhow!("invalid ToTS JSON: {e}"))?;
    if cfg.version != 1 { return Err(anyhow!("unsupported ToTS version {}", cfg.version)); }
    if cfg.peer.trim().is_empty() || cfg.password.is_empty() || cfg.device_id.trim().is_empty() {
        return Err(anyhow!("incomplete ToTS config"));
    }
    if !(576..=1400).contains(&cfg.mtu) { return Err(anyhow!("invalid ToTS MTU")); }
    if !TOTS_PROVIDERS.contains(&cfg.provider.as_str()) {
        return Err(anyhow!("unsupported ToTS provider"));
    }
    let data = cfg.provider_data.as_object_mut()
        .ok_or_else(|| anyhow!("ToTS provider_data must be an object"))?;
    if !TOTS_PROVIDERS.iter().any(|name| data.contains_key(*name)) {
        let flat = std::mem::take(data);
        data.insert(cfg.provider.clone(), Value::Object(flat));
    }
    if !data.get(&cfg.provider).is_some_and(Value::is_object)
        || data.iter().any(|(name, value)| !TOTS_PROVIDERS.contains(&name.as_str()) || !value.is_object())
    {
        return Err(anyhow!("invalid ToTS provider_data"));
    }
    Ok(cfg)
}

fn parse_json_object(raw: &str) -> Option<Value> {
    if raw.trim().is_empty() { return None; }
    serde_json::from_str::<Value>(raw).ok().filter(Value::is_object)
}

fn tots_vk_call_links(raw: &str) -> Vec<String> {
    raw.split(|c: char| c == ',' || c == '+' || c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| {
            if v.starts_with("https://") || v.starts_with("http://") {
                v.to_owned()
            } else {
                format!("https://vk.ru/call/join/{v}")
            }
        })
        .collect()
}

fn normalize_worker_percentages(primary: &str, entries: &[(&str, bool, i32, bool)]) -> Option<Value> {
    let active: Vec<_> = entries.iter()
        .filter(|(_, enabled, _, has_data)| *enabled && *has_data)
        .collect();
    if active.is_empty() { return None; }

    let sum: i32 = active.iter().map(|(_, _, pct, _)| (*pct).clamp(0, 100)).sum();
    let mut out = Map::new();
    if sum <= 0 {
        for (name, _, _, _) in active {
            out.insert((*name).to_string(), Value::from(if *name == primary { 100 } else { 0 }));
        }
        return Some(Value::Object(out));
    }

    let mut scaled: Vec<_> = active.iter().map(|(name, _, pct, _)| {
        let numerator = (*pct).clamp(0, 100) * 100;
        (*name, numerator / sum, numerator % sum)
    }).collect();
    scaled.sort_by_key(|&(_, _, remainder)| std::cmp::Reverse(remainder));
    let remainder = 100 - scaled.iter().map(|&(_, share, _)| share).sum::<i32>();
    for (index, (name, share, _)) in scaled.into_iter().enumerate() {
        out.insert(name.to_string(), Value::from(share + i32::from(index < remainder as usize)));
    }
    Some(Value::Object(out))
}

fn validate_jazz_worker_capacity(data: &Value, requested_workers: usize) -> Result<()> {
    let jazz = data.as_object().ok_or_else(|| anyhow!("Jazz provider_data must be an object"))?;
    let room_count = if let Some(value) = jazz.get("worker_rooms") {
        let rooms = value.as_array().ok_or_else(|| anyhow!("Jazz worker_rooms must be an array"))?;
        if rooms.is_empty() || rooms.len() > 50 {
            return Err(anyhow!("Jazz worker_rooms must contain 1..=50 server-provisioned rooms"));
        }
        if let Some(count) = jazz.get("worker_count") {
            if count.as_u64() != Some(rooms.len() as u64) {
                return Err(anyhow!("Jazz worker_count does not match worker_rooms ({} rooms)", rooms.len()));
            }
        }
        let mut links = std::collections::HashSet::new();
        for (index, room) in rooms.iter().enumerate() {
            let object = room.as_object().ok_or_else(|| anyhow!("Jazz worker_rooms[{}] is invalid", index))?;
            let join_link = object.get("join_link").and_then(Value::as_str).unwrap_or("").trim();
            let connector = object.get("connector_url").and_then(Value::as_str).unwrap_or("").trim();
            if join_link.is_empty() || connector.is_empty() || !links.insert(join_link) {
                return Err(anyhow!("Jazz worker_rooms[{}] is incomplete or duplicated", index));
            }
        }
        rooms.len()
    } else {
        // A legacy invite provides one slot. worker_count alone is only a
        // provisioning request and cannot manufacture server-side bridges.
        if jazz.get("join_link").and_then(Value::as_str).unwrap_or("").trim().is_empty() {
            return Err(anyhow!("Jazz provider_data has no server-provisioned join_link"));
        }
        1
    };

    if room_count < requested_workers {
        return Err(anyhow!(
            "Jazz has {} provisioned room(s), but ToTS --n {} requires {}. Create a new ToTS config through the server API with provider_data.jazz.worker_count={}; do not change worker_count manually.",
            room_count, requested_workers, requested_workers, requested_workers
        ));
    }
    Ok(())
}

fn build_tots_args(config: &ConfigItem, settings: &Settings) -> Result<Vec<String>> {
    Ok(build_tots_launch(parse_tots_uri(&config.raw_link)?, settings)?.0)
}

pub fn tots_auto_vk_workers(config: &ConfigItem, settings: &Settings) -> Result<Option<i32>> {
    if !settings.tots_vk_enabled || settings.tots_vk_auth_mode != "autoVk" {
        return Ok(None);
    }
    let parsed = parse_tots_uri(&config.raw_link)?;
    if parsed.provider_data.get("vk").is_none() {
        return Ok(None);
    }
    Ok(Some(build_tots_launch(parsed, settings)?.1))
}

fn build_tots_launch(parsed: TotsUriConfig, settings: &Settings) -> Result<(Vec<String>, i32)> {
    // Always decode the URI and pass explicit flags. Intentionally never use --config.
    let mut provider_data = parsed.provider_data.as_object().cloned().unwrap_or_default();

    let enabled = [
        ("vk", settings.tots_vk_enabled),
        ("jazz", settings.tots_jazz_enabled),
        ("ya-docs", settings.tots_ya_docs_enabled),
        ("mail-docs", settings.tots_mail_docs_enabled),
        ("cups", settings.tots_cups_enabled),
        ("max", settings.tots_max_enabled),
        ("telemost", settings.tots_telemost_enabled),
    ];
    for (name, is_enabled) in enabled {
        if !is_enabled { provider_data.remove(name); }
    }

    if settings.tots_vk_enabled && !settings.tots_vk_call_links.trim().is_empty() {
        let links = tots_vk_call_links(&settings.tots_vk_call_links);
        if !links.is_empty() {
            let mut vk = provider_data.get("vk")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            vk.insert("vk_call_links".into(), serde_json::json!(links));
            provider_data.insert("vk".into(), Value::Object(vk));
        }
    }
    for (name, raw, is_enabled) in [
        ("jazz", settings.tots_jazz_data.as_str(), settings.tots_jazz_enabled),
        ("ya-docs", settings.tots_ya_docs_data.as_str(), settings.tots_ya_docs_enabled),
        ("mail-docs", settings.tots_mail_docs_data.as_str(), settings.tots_mail_docs_enabled),
        ("cups", settings.tots_cups_data.as_str(), settings.tots_cups_enabled),
        ("max", settings.tots_max_data.as_str(), settings.tots_max_enabled),
        ("telemost", settings.tots_telemost_data.as_str(), settings.tots_telemost_enabled),
    ] {
        if is_enabled {
            if let Some(value) = parse_json_object(raw) { provider_data.insert(name.into(), value); }
        }
    }
    if settings.tots_jazz_enabled {
        if let Some(jazz) = provider_data.get_mut("jazz") {
            validate_jazz_worker_capacity(jazz, settings.tots_workers.clamp(1, 256) as usize)?;
            if let Some(object) = jazz.as_object_mut() {
                if !settings.tots_jazz_room_name.trim().is_empty() {
                    object.insert("name".into(), Value::String(settings.tots_jazz_room_name.trim().to_string()));
                }
            }
        }
    }

    if provider_data.is_empty() { return Err(anyhow!("ToTS provider_data is empty after applying enabled providers")); }
    let provider = if provider_data.contains_key(&parsed.provider) {
        parsed.provider.clone()
    } else {
        TOTS_PROVIDERS.into_iter()
            .find(|name| provider_data.contains_key(*name)).unwrap_or("vk").to_string()
    };

    let has = |name: &str| provider_data.contains_key(name);
    let percentages = normalize_worker_percentages(&provider, &[
        ("vk", settings.tots_vk_enabled, settings.tots_vk_percent, has("vk")),
        ("jazz", settings.tots_jazz_enabled, settings.tots_jazz_percent, has("jazz")),
        ("ya-docs", settings.tots_ya_docs_enabled, settings.tots_ya_docs_percent, has("ya-docs")),
        ("mail-docs", settings.tots_mail_docs_enabled, settings.tots_mail_docs_percent, has("mail-docs")),
        ("cups", settings.tots_cups_enabled, settings.tots_cups_percent, has("cups")),
        ("max", settings.tots_max_enabled, settings.tots_max_percent, has("max")),
        ("telemost", settings.tots_telemost_enabled, settings.tots_telemost_percent, has("telemost")),
    ]);
    let vk_share = percentages.as_ref().and_then(|pct| pct.get("vk"))
        .and_then(Value::as_i64).unwrap_or_default() as i32;
    let worker_count = settings.tots_workers.clamp(1, 256);
    // A configured VK provider can still carry fallback workers at zero share.
    let vk_workers = ((worker_count * vk_share + 99) / 100).max(1);

    let mut args = vec![
        "--peer".into(), parsed.peer,
        "--webrtc-port".into(), parsed.webrtc_port.to_string(),
        "--turn-port".into(), parsed.turn_port.to_string(),
        "--password".into(), parsed.password,
        "--device-id".into(), parsed.device_id,
        "--provider".into(), provider,
        "--provider-data".into(), Value::Object(provider_data).to_string(),
        "--n".into(), worker_count.to_string(),
        "--mtu".into(), settings.tots_mtu.clamp(576, 1400).to_string(),
    ];
    if let Some(pct) = percentages {
        args.push("--workers_percent".into());
        args.push(pct.to_string());
    }
    if settings.tots_relay_only { args.push("--relay-only".into()); }
    args.push("--tun-name".into());
    args.push("tots0".into());
    args.push("--tun-default-route".into());
    Ok((args, vk_workers))
}

fn build_csqtt_args(
    config: &ConfigItem,
    settings: &Settings,
    listen_port: u16,
) -> Vec<String> {
    // Fallback: если в конфиге хешей нет — берём из settings.vk_hashes.
    // Это позволяет UI сохранять хеши в settings.vkHashes и не привязывать
    // их к конкретному ConfigItem.
    let source_hashes = if config.hashes.trim().is_empty() {
        settings.vk_hashes.as_str()
    } else {
        config.hashes.as_str()
    };

    let normalized = source_hashes.replace([' ', '\t', '\n', '\r'], ",");
    let clean: Vec<String> = normalized
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(6)
        .collect();

    let hashes = if clean.is_empty() { String::new() } else { clean.join(",") };

    let auth_mode = if settings.auth_mode.is_empty() {
        "manual".to_string()
    } else {
        settings.auth_mode.clone()
    };
    let is_auto_vk = auth_mode == "autoVk";

    let hash_mode = if is_auto_vk { "auto_js" } else { "manual" };
    let vk_auth_mode = if is_auto_vk {
        "auto_js"
    } else if settings.vk_auth_mode.is_empty() {
        "vkcalls"
    } else {
        settings.vk_auth_mode.as_str()
    };

    let workers = settings.workers.clamp(
        crate::settings::MIN_WORKERS,
        crate::settings::MAX_WORKERS,
    );

    let mut args: Vec<String> = vec![
        "--peer".into(), config.peer.clone(),
        "--password".into(), config.password.clone(),
        "--vk-hash-mode".into(), hash_mode.into(),
        "--vk-auth-mode".into(), vk_auth_mode.into(),
        "--listen".into(), format!("127.0.0.1:{}", listen_port),
        "-n".into(), workers.to_string(),
        "--obfs".into(), settings.obfs.clone(),
        "--fingerprint".into(), settings.fingerprint.clone(),
        "--client-ids".into(), settings.client_ids.clone(),
        "--captcha-mode".into(), settings.captcha_mode.clone(),
        "--turn-transport".into(), settings.turn_transport.clone(),
    ];

    if !is_auto_vk {
        args.push("--vk".into());
        args.push(hashes);
    }

    if is_auto_vk {
        if let Some(token) = read_vk_token_for_core() {
            args.push("--token".into());
            args.push(token);
        }
    }

    if config.protocol.trim().eq_ignore_ascii_case("CSQTT 2.1.9")
        && !settings.device_id.trim().is_empty()
    {
        args.push("--device-id".into());
        args.push(settings.device_id.trim().to_string());
    }

    if !settings.turn_host.is_empty() {
        args.push("--turn".into());
        args.push(settings.turn_host.clone());
    }
    if !settings.turn_port.is_empty() {
        args.push("--port".into());
        args.push(settings.turn_port.clone());
    }
    if settings.allow_hash_redistribution {
        args.push("--allow-hash-redistribution".into());
    }
    if settings.validate_vk_hashes {
        args.push("--validate-vk-hashes".into());
    }

    args
}

fn read_vk_token_for_core() -> Option<String> {
    let dir = crate::state::app_dir().ok()?;
    crate::vk::read_token(&dir)
}

pub fn link_placeholder(kind: ProtocolKind) -> &'static str {
    match kind {
        ProtocolKind::Csqtt | ProtocolKind::Csqttr => {
            "csqtt://connect?v=2&host=...&peer=...&password=...&hashes=h1+h2"
        }
        ProtocolKind::Tots => "tots://<base64url-json>",
    }
}


#[cfg(test)]
mod jazz_pool_validation_tests {
    use super::validate_jazz_worker_capacity;
    use serde_json::json;

    #[test]
    fn rejects_a_single_room_for_a_multi_worker_pool() {
        let data = json!({"join_link":"invite"});
        let error = validate_jazz_worker_capacity(&data, 30).unwrap_err().to_string();
        assert!(error.contains("has 1 provisioned room"));
        assert!(error.contains("--n 30"));
    }

    #[test]
    fn accepts_a_server_provisioned_pool_with_matching_count() {
        let data = json!({
            "worker_count": 2,
            "worker_rooms": [
                {"join_link":"room-1", "connector_url":"connector-1"},
                {"join_link":"room-2", "connector_url":"connector-2"}
            ]
        });
        assert!(validate_jazz_worker_capacity(&data, 2).is_ok());
    }

    #[test]
    fn rejects_mismatched_worker_count_and_room_array() {
        let data = json!({
            "worker_count": 30,
            "worker_rooms": [{"join_link":"room-1", "connector_url":"connector-1"}]
        });
        let error = validate_jazz_worker_capacity(&data, 1).unwrap_err().to_string();
        assert!(error.contains("does not match worker_rooms"));
    }
}

#[cfg(test)]
mod tots_profile_tests {
    use super::*;

    #[test]
    fn auto_vk_uses_only_the_profile_vk_share() {
        let mut config = ConfigItem::default();
        let settings = Settings {
            tots_workers: 20,
            tots_vk_auth_mode: "autoVk".into(),
            tots_vk_percent: 30,
            tots_telemost_percent: 70,
            ..Settings::default()
        };
        let mut payload = serde_json::json!({
            "version": 1, "peer": "192.0.2.1", "webrtc_port": 7800, "turn_port": 7801,
            "password": "test-password", "device_id": "0f0e0d0c-0b0a-4908-8706-050403020100",
            "provider": "telemost", "provider_data": {"telemost": {}}
        });
        let link = |profile: &Value| format!("tots://{}", URL_SAFE_NO_PAD.encode(profile.to_string()));
        config.raw_link = link(&payload);
        assert_eq!(tots_auto_vk_workers(&config, &settings).unwrap(), None);
        payload["provider_data"]["vk"] = serde_json::json!({});
        config.raw_link = link(&payload);
        assert_eq!(tots_auto_vk_workers(&config, &settings).unwrap(), Some(6));
    }

    #[test]
    fn loads_flat_and_keyed_telemost_profiles() {
        let telemost = serde_json::json!({"join_link":"https://telemost.yandex.ru/j/123"});
        for provider_data in [telemost.clone(), serde_json::json!({"telemost": telemost})] {
            let payload = serde_json::json!({
                "version": 1,
                "peer": "192.0.2.1",
                "webrtc_port": 7800,
                "turn_port": 7801,
                "password": "test-password",
                "device_id": "0f0e0d0c-0b0a-4908-8706-050403020100",
                "provider": "telemost",
                "provider_data": provider_data,
            });
            let raw_link = format!("TOTS://{}", URL_SAFE_NO_PAD.encode(payload.to_string()));
            let config = ConfigItem { raw_link, ..ConfigItem::default() };
            let args = build_tots_args(&config, &Settings::default()).unwrap();
            assert!(args.windows(2).any(|pair| pair == ["--provider", "telemost"]));
            assert!(args.windows(2).any(|pair| pair == ["--workers_percent", "{\"telemost\":100}"]));
        }
    }
}
