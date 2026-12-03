// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//
// Ядро CSQTT на OpenWRT.
//
// Fallback для dev-сборок без bundle: ~/.la-lune/csqtt-client-aarch64

use anyhow::{anyhow, Context, Result};
use parking_lot::Mutex;
use regex::Regex;
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};

use crate::core_logs::{CoreLogs, CORE_PREFIX, MAX_LINE_BYTES};
use crate::events::{Event, EventBus};

pub const LATEST_URL: &str =
    "https://raw.githubusercontent.com/Endlad2/csqtt-core/refs/heads/main/LATEST";
pub const CORE_URL_TEMPLATE: &str =
    "https://github.com/Endlad2/csqtt-core/releases/download/{VER}/{FILE}";
pub const PROXY_URL: &str = "http://31.77.148.203:8855/?url=";
pub const USER_AGENT_BROWSER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
pub const USER_AGENT_CURL: &str = "curl/7.68.0";

/// Фиксированное имя ядра на OpenWRT.
pub fn core_filename() -> &'static str {
    "csqtt-client-aarch64"
}

/// Имя ассета в GitHub Releases.
pub fn core_asset_name() -> &'static str {
    "client-linux-arm64"
}

/// Release-сборки ARM64 и ramips содержат одинаковые три встроенных ядра.
pub fn supported_protocols() -> Vec<serde_json::Value> {
    use crate::bundled_cores::{available_core, Core};
    Core::ALL.into_iter().filter(|core| Core::supported(core.id()).is_some())
        .map(|core| serde_json::json!({
            "id": core.id(),
            "displayName": core.id(),
            "repo": match core {
                Core::Csqttr => "Endlad2/csqttr-core",
                Core::ToTs => "Endlad2/ToTS",
                _ => "Endlad2/csqtt-core",
            },
            "realtime": true,
            "description": if core == Core::ToTs { "VK, Jazz и ToTS transport" } else { "VK Calls, TURN и WRAP" },
            "coreAsset": if available_core(core) {
                core.filename().to_string()
            } else {
                crate::bundled_cores::release_asset_name(core)
                    .unwrap_or_else(|| core_asset_name().to_string())
            },
            "bundled": available_core(core),
        })).collect()
}

pub async fn fetch_latest(client: &reqwest::Client, events: &EventBus) -> Option<String> {
    let urls = [
        LATEST_URL.to_string(),
        format!("{}{}", PROXY_URL, urlencode(LATEST_URL)),
        format!("{}{}", PROXY_URL, urlencode(LATEST_URL)),
    ];

    for (i, url) in urls.iter().enumerate() {
        let level = i + 1;
        let ua = if level == 3 { USER_AGENT_CURL } else { USER_AGENT_BROWSER };

        events.emit(Event::log(format!("[NET][LEVEL {}] LATEST: {}", level, truncate(url, 100))));

        let resp = match client.get(url).header("User-Agent", ua).send().await {
            Ok(r) => r,
            Err(e) => {
                events.emit(Event::log(format!("[NET][LEVEL {}] error: {}", level, e)));
                continue;
            }
        };

        if resp.status().as_u16() != 200 {
            events.emit(Event::log(format!("[NET][LEVEL {}] HTTP {}", level, resp.status())));
            continue;
        }

        let text = match resp.text().await { Ok(t) => t, Err(_) => continue };
        let version: String = text
            .chars()
            .filter(|c| *c != '\n' && *c != '\r')
            .collect::<String>()
            .trim()
            .to_string();

        if version.is_empty()
            || version.contains("Server error")
            || version.contains("No connection adapters")
            || version.contains("curl error")
        {
            continue;
        }

        events.emit(Event::log(format!("[NET][LEVEL {}] LATEST = {}", level, version)));
        return Some(version);
    }

    None
}

pub async fn download_core(
    client: &reqwest::Client,
    version: &str,
    dest: &Path,
    events: &EventBus,
) -> Result<()> {
    let file = core_asset_name();
    let base_url = CORE_URL_TEMPLATE.replace("{VER}", version).replace("{FILE}", file);

    let urls = [
        base_url.clone(),
        format!("{}{}", PROXY_URL, urlencode(&base_url)),
        format!("{}{}", PROXY_URL, urlencode(&base_url)),
    ];

    for (i, url) in urls.iter().enumerate() {
        let level = i + 1;
        let ua = if level == 3 { USER_AGENT_CURL } else { USER_AGENT_BROWSER };

        events.emit(Event::log(format!("[DOWNLOAD][LEVEL {}] {}", level, truncate(url, 120))));

        let resp = match client.get(url).header("User-Agent", ua).send().await {
            Ok(r) => r, Err(_) => continue,
        };
        if resp.status().as_u16() != 200 { continue; }
        let bytes = match resp.bytes().await { Ok(b) => b, Err(_) => continue };
        if bytes.len() < 1024 { continue; }

        let tmp = dest.with_extension("tmp");
        if let Some(parent) = tmp.parent() { tokio::fs::create_dir_all(parent).await.ok(); }
        let mut f = tokio::fs::File::create(&tmp).await?;
        f.write_all(&bytes).await?;
        f.flush().await?;
        drop(f);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = tokio::fs::metadata(&tmp).await?.permissions();
            perms.set_mode(0o755);
            tokio::fs::set_permissions(&tmp, perms).await?;
        }

        if dest.exists() { let _ = tokio::fs::remove_file(dest).await; }
        tokio::fs::rename(&tmp, dest).await?;

        events.emit(Event::log(format!("[DOWNLOAD][LEVEL {}] OK ({} bytes)", level, bytes.len())));
        return Ok(());
    }

    Err(anyhow!("failed to download core after 3 attempts"))
}

/// Download a pinned runtime from this LaLune release for a lean backend.
/// Stream it to disk so a 64 MB router does not hold the full core in RAM.
pub async fn download_release_asset(
    client: &reqwest::Client,
    asset: &str,
    dest: &Path,
    events: &EventBus,
) -> Result<()> {
    let base_url = format!(
        "https://github.com/mikhail384/LaLune/releases/latest/download/{asset}"
    );
    let urls = [
        base_url.clone(),
        format!("{}{}", PROXY_URL, urlencode(&base_url)),
        format!("{}{}", PROXY_URL, urlencode(&base_url)),
    ];
    let tmp = dest.with_extension("part");

    for (i, url) in urls.iter().enumerate() {
        let level = i + 1;
        let ua = if level == 3 { USER_AGENT_CURL } else { USER_AGENT_BROWSER };
        events.emit(Event::log(format!(
            "[DOWNLOAD][LEVEL {level}] {}",
            truncate(url, 120)
        )));
        let response = match client.get(url).header("User-Agent", ua).send().await {
            Ok(response) if response.status().as_u16() == 200 => response,
            _ => continue,
        };
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let _ = tokio::fs::remove_file(&tmp).await;
        let mut file = tokio::fs::File::create(&tmp).await?;
        let mut response = response;
        let mut size = 0u64;
        let mut failed = false;
        loop {
            let chunk = match response.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(_) => {
                    failed = true;
                    break;
                }
            };
            size += chunk.len() as u64;
            if size > 64 * 1024 * 1024 {
                failed = true;
                break;
            }
            if file.write_all(&chunk).await.is_err() {
                failed = true;
                break;
            }
        }
        if failed || size < 1024 {
            drop(file);
            let _ = tokio::fs::remove_file(&tmp).await;
            continue;
        }
        file.flush().await?;
        drop(file);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = tokio::fs::metadata(&tmp).await?.permissions();
            perms.set_mode(0o755);
            tokio::fs::set_permissions(&tmp, perms).await?;
        }
        tokio::fs::rename(&tmp, dest).await?;
        events.emit(Event::log(format!(
            "[DOWNLOAD][LEVEL {level}] OK ({size} bytes, {asset})"
        )));
        return Ok(());
    }

    let _ = tokio::fs::remove_file(&tmp).await;
    Err(anyhow!("failed to download runtime asset {asset} after 3 attempts"))
}

fn urlencode(s: &str) -> String {
    s.replace('%', "%25")
        .replace(':', "%3A")
        .replace('/', "%2F")
        .replace('?', "%3F")
        .replace('&', "%26")
        .replace('=', "%3D")
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max { s.to_string() } else { format!("{}...", &s[..max]) }
}

pub struct CoreProcess {
    pub child: Child,
    log_tasks: Vec<tokio::task::JoinHandle<()>>,
    readiness: Arc<Mutex<CoreReadiness>>,
    pub user: crate::linux_core::CoreUser,
    tots_status_path: Option<std::path::PathBuf>,
}

#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToTsRuntimeStatus {
    pub connected: bool,
    pub interface: String,
    pub virtual_ip: String,
    pub mtu: u16,
    pub workers_healthy: usize,
    #[serde(default)]
    pub workers_target: usize,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Default)]
pub struct CoreReadiness {
    params: Option<(String, String)>,
    active_ticks: u8,
}

impl CoreReadiness {
    fn observe(&mut self, line: &str) {
        if let Some(params) = crate::vpn::parse_tunconf(line) {
            self.params = Some(params);
        }
        if let Some((active, _)) = crate::vpn::parse_stats(line) {
            self.active_ticks = if active > 0 {
                self.active_ticks.saturating_add(1)
            } else {
                0
            };
        }
    }

    pub fn ready_params(&self) -> Option<(String, String)> {
        if self.active_ticks < 3 {
            return None;
        }
        Some(self.params.clone().unwrap_or_else(|| {
            (crate::vpn::DEFAULT_TUN_IP.into(), crate::vpn::DEFAULT_DNS.into())
        }))
    }
}

#[derive(Clone)]
struct CoreOutput {
    logs: Arc<Mutex<CoreLogs>>,
    events: EventBus,
    readiness: Arc<Mutex<CoreReadiness>>,
    secrets: Option<Regex>,
}

impl CoreOutput {
    async fn capture(self, pipe: impl AsyncRead + Unpin) {
        let mut reader = BufReader::new(pipe);
        let mut bytes = Vec::new();
        loop {
            let line = match read_core_line(&mut reader, &mut bytes).await {
                Ok(Some(false)) => String::from_utf8_lossy(&bytes),
                Ok(Some(true)) => "[oversized output omitted]".into(),
                Ok(None) => break,
                Err(err) => {
                    log::warn!("cannot read core output: {err}");
                    break;
                }
            };
            self.readiness.lock().observe(&line);
            let line = line.trim_end_matches('\r');
            let line = match &self.secrets {
                Some(secrets) => secrets.replace_all(line, "[redacted]"),
                None => line.into(),
            };
            let line = format!("{CORE_PREFIX}{}", hide_control_payloads(&line));
            self.logs.lock().record(line.clone());
            self.events.emit(Event::log(line));
        }
    }
}

fn hide_control_payloads(line: &str) -> &str {
    if line.contains("CAPTCHA_SOLVE|") {
        "[CAPTCHA] Ядро запросило решение капчи"
    } else if line.contains("Запрос (хеш:") {
        "[VK] Запрос по хешу звонка"
    } else {
        line
    }
}

fn core_secrets<'a>(args: &'a [String], extra: impl IntoIterator<Item = &'a str>) -> Result<Option<Regex>> {
    let mut secrets: Vec<_> = extra.into_iter().collect();
    for pair in args.windows(2) {
        match pair[0].as_str() {
            "--password" | "--token" => secrets.push(pair[1].as_str()),
            "--vk" => secrets.extend(pair[1].split(',')),
            _ => {}
        }
    }
    secrets.retain(|secret| !secret.is_empty() && secret.len() <= MAX_LINE_BYTES);
    if secrets.is_empty() {
        return Ok(None);
    }
    secrets.sort_unstable_by_key(|secret| std::cmp::Reverse(secret.len()));
    let pattern = secrets.into_iter().map(regex::escape).collect::<Vec<_>>().join("|");
    Regex::new(&pattern)
        .map(Some)
        .map_err(|_| anyhow!("cannot prepare core log redaction"))
}

async fn read_core_line(
    reader: &mut (impl tokio::io::AsyncBufRead + Unpin),
    output: &mut Vec<u8>,
) -> io::Result<Option<bool>> {
    output.clear();
    let mut oversized = false;
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok((oversized || !output.is_empty()).then_some(oversized));
        }
        let newline = available.iter().position(|&b| b == b'\n');
        let end = newline.unwrap_or(available.len());
        oversized |= output.len() + end > MAX_LINE_BYTES - CORE_PREFIX.len();
        if !oversized {
            output.extend_from_slice(&available[..end]);
        }
        reader.consume(end + usize::from(newline.is_some()));
        if newline.is_some() {
            return Ok(Some(oversized));
        }
    }
}

impl CoreProcess {
    pub async fn spawn(
        core_path: &Path,
        args: &[String],
        logs: Arc<Mutex<CoreLogs>>,
        events: EventBus,
        password_env: Option<&str>,
        vk_token: Option<&str>,
    ) -> Result<Self> {
        let bootstrap = vk_token.map(vk_bootstrap);
        let secrets = core_secrets(args, password_env.into_iter().chain(vk_token)
            .chain(bootstrap.as_deref().map(str::trim_end)))?;
        let user = crate::linux_core::CoreUser::prepare(core_path)?;
        let mut cmd = Command::new(user.executable());
        user.configure(&mut cmd, args)?;
        if let Some(password) = password_env {
            cmd.env("CSQTT_PASSWORD", password);
        }
        cmd.stdin(if bootstrap.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn()?;
        if let Some(line) = bootstrap {
            let stdin = child.stdin.as_mut().ok_or_else(|| anyhow!("Нет stdin ядра"))?;
            tokio::time::timeout(std::time::Duration::from_secs(5), stdin.write_all(line.as_bytes()))
                .await??;
            // Newer cores cancel AutoVK when the control pipe is closed.
        }
        let mut log_tasks = Vec::new();
        let readiness = Arc::new(Mutex::new(CoreReadiness::default()));
        let output = CoreOutput { logs, events, readiness: readiness.clone(), secrets };

        let line = format!("{CORE_PREFIX}spawned pid={:?}", child.id());
        output.logs.lock().record(line.clone());
        output.events.emit(Event::log(line));

        if let Some(stdout) = child.stdout.take() {
            log_tasks.push(tokio::spawn(output.clone().capture(stdout)));
        }

        if let Some(stderr) = child.stderr.take() {
            log_tasks.push(tokio::spawn(output.capture(stderr)));
        }

        Ok(Self { child, log_tasks, readiness, user, tots_status_path: None })
    }

    pub async fn spawn_tots(
        core_path: &Path,
        raw_link: &str,
        workers: usize,
        logs: Arc<Mutex<CoreLogs>>,
        events: EventBus,
    ) -> Result<Self> {
        use std::os::unix::fs::{chown, PermissionsExt};

        let mut user = crate::linux_core::CoreUser::prepare(core_path)?;
        user.grant_tun_device_access()?;
        let config_path = user.workdir().join("tots-config.uri");
        std::fs::write(&config_path, raw_link)?;
        std::fs::set_permissions(&config_path, std::fs::Permissions::from_mode(0o600))?;
        chown(&config_path, Some(user.uid), Some(user.uid))?;
        let status_path = user.workdir().join("tots-status.json");
        let args = vec![
            "--config-file".into(), config_path.to_string_lossy().into_owned(),
            "--status-file".into(), status_path.to_string_lossy().into_owned(),
            "--tun-name".into(), crate::vpn::TUN_NAME.into(),
            "--n".into(), workers.clamp(1, 127).to_string(),
            "--no-tun-default-route".into(),
        ];
        let mut command = Command::new(user.executable());
        user.configure_with_net_admin(&mut command, &args, true)?;
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let child = command.spawn().context("Запуск ToTS OpenWRT runtime")?;

        let secrets = core_secrets(&[], [raw_link])?;
        let readiness = Arc::new(Mutex::new(CoreReadiness::default()));
        let output = CoreOutput { logs: logs.clone(), events: events.clone(), readiness: readiness.clone(), secrets };
        let line = format!("{CORE_PREFIX}ToTS spawned pid={:?}", child.id());
        output.logs.lock().record(line.clone());
        output.events.emit(Event::log(line));
        let mut child = child;
        let mut log_tasks = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            log_tasks.push(tokio::spawn(output.clone().capture(stdout)));
        }
        if let Some(stderr) = child.stderr.take() {
            log_tasks.push(tokio::spawn(output.capture(stderr)));
        }
        Ok(Self { child, log_tasks, readiness, user, tots_status_path: Some(status_path) })
    }

    pub fn readiness(&self) -> Arc<Mutex<CoreReadiness>> {
        self.readiness.clone()
    }

    pub fn tots_status(&self) -> Option<ToTsRuntimeStatus> {
        let path = self.tots_status_path.as_ref()?;
        let bytes = std::fs::read(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub async fn kill(&mut self) -> Result<()> {
        let result = self.child.kill().await;
        for task in self.log_tasks.drain(..) { task.abort(); let _ = task.await; }
        result?;
        Ok(())
    }
}

fn vk_bootstrap(token: &str) -> String {
    use base64::Engine;
    let json = serde_json::json!({"token": token});
    format!("VK_JS_BOOTSTRAP:{}\n", base64::engine::general_purpose::STANDARD.encode(json.to_string()))
}

/// Сборка аргументов ядра CSQTT для OpenWRT.
pub fn build_args(
    config: &crate::config::ConfigItem,
    settings: &crate::settings::Settings,
    listen_port: u16,
) -> Vec<String> {
    use crate::bundled_cores::{available_core, Core};
    let kind = Core::parse(&config.protocol).unwrap_or(Core::Csqtt);
    // Fallback: если в конфиге хешей нет — берём из settings.vk_hashes.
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

    let mut workers = settings.workers.clamp(
        crate::settings::MIN_WORKERS,
        crate::settings::MAX_WORKERS,
    );
    // Роутеры с малой памятью (напр. 64 МБ): много воркеров приводят к OOM и гибели netifd.
    if low_memory() && workers > LOW_MEMORY_MAX_WORKERS {
        log::warn!("[CORE] мало ОЗУ: воркеры {workers} -> {LOW_MEMORY_MAX_WORKERS}");
        workers = LOW_MEMORY_MAX_WORKERS;
    }

    let mut args: Vec<String> = vec![
        "--peer".into(), config.peer.clone(),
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

    if !kind.password_env() {
        args.push("--password".into());
        args.push(config.password.clone());
    }

    if !is_auto_vk {
        args.push("--vk".into());
        args.push(hashes);
    }

    if kind == Core::Legacy
        && !settings.device_id.trim().is_empty()
    {
        args.push("--device-id".into());
        args.push(settings.device_id.trim().into());
    }

    if !settings.turn_host.is_empty() {
        args.push("--turn".into());
        args.push(settings.turn_host.clone());
    }
    if !settings.turn_port.is_empty() {
        args.push("--port".into());
        args.push(settings.turn_port.clone());
    }
    if settings.allow_hash_redistribution
        && (kind == Core::Legacy || (!available_core(kind) && kind == Core::Csqtt))
    {
        args.push("--allow-hash-redistribution".into());
    }
    args
}

#[cfg(test)]
mod log_tests {
    use super::*;

    #[test]
    fn redacts_exact_core_secrets_in_one_pass() {
        let args = ["--password", "secret.key", "--vk", "r,another", "--token", "token-value"]
            .map(str::to_owned);
        let pattern = core_secrets(&args, []).unwrap().unwrap();
        assert_eq!(
            pattern.replace_all("secret.key token-value another", "[redacted]"),
            "[redacted] [redacted] [redacted]"
        );
    }

    #[test]
    fn readiness_uses_only_this_process_and_consecutive_ticks() {
        let mut previous = CoreReadiness::default();
        previous.observe("TUNCONF:10.1.0.2:1.1.1.1");
        for _ in 0..3 {
            previous.observe("Активных: 1");
        }
        assert_eq!(previous.ready_params(), Some(("10.1.0.2".into(), "1.1.1.1".into())));

        let mut current = CoreReadiness::default();
        assert!(current.ready_params().is_none());
        current.observe("Активных: 1");
        current.observe("Активных: 1");
        current.observe("Активных: 0");
        current.observe("Активных: 1");
        current.observe("Активных: 1");
        assert!(current.ready_params().is_none());
        current.observe("Активных: 1");
        assert_eq!(
            current.ready_params(),
            Some((crate::vpn::DEFAULT_TUN_IP.into(), crate::vpn::DEFAULT_DNS.into()))
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captcha_bootstrap_and_partial_hash_do_not_reach_history() {
        assert_eq!(hide_control_payloads("CAPTCHA_SOLVE|rjs|https://example.test|credential"),
            "[CAPTCHA] Ядро запросило решение капчи");
        assert_eq!(hide_control_payloads("[VK] Запрос (хеш: prefix123...)"),
            "[VK] Запрос по хешу звонка");
        assert_eq!(hide_control_payloads("regular core output"), "regular core output");
    }

    #[test]
    fn csqttr_uses_environment_password_and_only_supported_cli_flags() {
        let config = crate::config::ConfigItem {
            protocol: "CSQTTR".into(),
            password: "fixture-password".into(),
            ..Default::default()
        };
        let settings = crate::settings::Settings {
            auth_mode: "autoVk".into(),
            allow_hash_redistribution: true,
            validate_vk_hashes: true,
            ..Default::default()
        };
        let args = build_args(&config, &settings, 52230);
        for omitted in ["--password", "fixture-password", "--token", "--allow-hash-redistribution", "--validate-vk-hashes"] {
            assert!(!args.iter().any(|arg| arg == omitted));
        }
        assert!(args.windows(2).any(|pair| pair[0] == "--vk-hash-mode" && pair[1] == "auto_js"));
        assert!(crate::bundled_cores::Core::Csqttr.password_env());
    }

    #[test]
    fn auto_vk_bootstrap_is_one_json_record_on_stdin() {
        use base64::Engine;
        let line = vk_bootstrap("fixture-token");
        let payload = line.strip_prefix("VK_JS_BOOTSTRAP:").unwrap().strip_suffix('\n').unwrap();
        let bytes = base64::engine::general_purpose::STANDARD.decode(payload).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json, serde_json::json!({"token":"fixture-token"}));
    }

    #[test]
    fn device_id_is_only_sent_to_legacy_core() {
        let settings = crate::settings::Settings {
            device_id: "fixture-device".into(),
            ..Default::default()
        };
        for protocol in ["CSQTT", "CSQTTR", "CSQTT 2.1.9"] {
            let config = crate::config::ConfigItem {
                protocol: protocol.into(),
                ..Default::default()
            };
            let args = build_args(&config, &settings, 52230);
            let device = args.windows(2).find(|pair| pair[0] == "--device-id");
            assert_eq!(device.map(|pair| pair[1].as_str()),
                (protocol == "CSQTT 2.1.9").then_some("fixture-device"));
        }
    }
}

/// Максимум воркеров на роутере с малой памятью.
pub const LOW_MEMORY_MAX_WORKERS: i32 = 6;

/// true, если на роутере меньше 192 МБ ОЗУ (по /proc/meminfo).
pub fn low_memory() -> bool {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("MemTotal:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|kb| kb.parse::<u64>().ok())
        })
        .is_some_and(|kb| kb < 192 * 1024)
}
