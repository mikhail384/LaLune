// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//
// VPN: TUN-интерфейс, UDP-мост к ядру, маршруты, DNS, bypass.
// отправляют трафик на локальный SOCKS-прокси через tun2socks-подобный мост.
// Здесь упрощённый вариант — используется тот же UDP-мост, что и для CSQTT
//
// а TUN-мост сам подключается к SOCKS5 127.0.0.1:{CORE_LISTEN_PORT}.

use anyhow::Result;
#[cfg(target_os = "windows")]
use anyhow::{anyhow, Context};
use parking_lot::{Mutex, RwLock};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(target_os = "linux")]
use std::sync::atomic::AtomicU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::events::{Event, EventBus};

pub const CORE_LISTEN_PORT: u16 = 1080;
pub const TUN_MTU: u16 = 1400;
pub const DEFAULT_TUN_IP: &str = "10.66.67.12";
pub const DEFAULT_DNS: &str = "8.8.8.8,8.8.4.4";

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VpnStatus {
    pub state: String,
    pub connected: bool,
    pub uptime_sec: u64,
    pub config_id: i64,
    pub message: String,
    pub since: String,
}

impl Default for VpnStatus {
    fn default() -> Self {
        Self {
            state: "disconnected".into(),
            connected: false,
            uptime_sec: 0,
            config_id: 0,
            message: String::new(),
            since: String::new(),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VpnStats {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_rate: u64,
    pub tx_rate: u64,
    pub active_sessions: i32,
    pub traffic_available: bool,
    pub traffic_rates_available: bool,
    pub workers_available: bool,
    #[serde(flatten)]
    pub tots: TotsMetrics,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TotsMetrics {
    #[serde(skip)]
    traffic: Option<(u64, u64)>,
    pub workers: u64,
    pub workers_target: u64,
    pub workers_vk: u64,
    pub workers_jazz: u64,
    pub workers_ya_docs: u64,
    pub workers_mail_docs: u64,
    pub workers_cups: u64,
    pub workers_max: u64,
    pub workers_telemost: u64,
    pub worker_providers_available: bool,
    pub worker_targets: std::collections::BTreeMap<&'static str, u64>,
    pub tunnel_rtt_ms: u64,
}

struct TotsSample {
    metrics: TotsMetrics,
    measured_at: Instant,
    rates: Option<(u64, u64)>,
}

struct RateSample {
    sampled_at: Instant,
    rx_bytes: u64,
    tx_bytes: u64,
    rx_rate: u64,
    tx_rate: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunConf {
    pub ip: String,
    pub dns: String,
    pub mtu: u16,
}

pub struct VpnRuntime {
    pub running: Arc<AtomicBool>,
    pub rx_bytes: Arc<AtomicU64>,
    pub tx_bytes: Arc<AtomicU64>,
    tots_sample: Mutex<Option<TotsSample>>,
    rate_sample: Mutex<RateSample>,
    pub session_id: Mutex<String>,
    pub active_config_id: Mutex<i64>,
    pub started_at: Arc<Mutex<Option<Instant>>>,
    pub tun_conf: Arc<Mutex<Option<TunConf>>>,
    pub bypass_routes: Arc<Mutex<Vec<String>>>,
    #[cfg(target_os = "windows")]
    windows_owned_bypass_routes: Arc<Mutex<Vec<String>>>,
    #[cfg(target_os = "windows")]
    pub windows_isolated_proxy: AtomicBool,
    #[cfg(target_os = "windows")]
    windows_isolated_route: AtomicBool,
    #[cfg(target_os = "windows")]
    pub split_router: Mutex<Option<crate::split_routing::RouterChild>>,
    pub proxy_routes: Arc<Mutex<Vec<String>>>,
    pub physical_gateway: Arc<Mutex<String>>,
    pub phase: Arc<RwLock<String>>,
    pub phase_message: Arc<RwLock<String>>,

    #[cfg(target_os = "windows")]
    pub wintun: crate::wintun::SharedWintunSession,
    #[cfg(target_os = "windows")]
    pub tun_generation: Arc<AtomicU64>,

    #[cfg(target_os = "linux")]
    pub handle: Mutex<Option<crate::linux_tun::Session>>,
    #[cfg(target_os = "linux")]
    pub core_uid: AtomicU32,

    #[cfg(target_os = "macos")]
    pub handle: Mutex<Option<crate::macos_tun::Session>>,
    /// PID и адрес сервера ядра: нужны macOS, чтобы трафик самого ядра шёл мимо TUN.
    pub core_pid: std::sync::atomic::AtomicU32,
    pub core_peer: Mutex<String>,
    pub operation: tokio::sync::Mutex<()>,
    pub watchdog: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl VpnRuntime {
    pub fn new() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            rx_bytes: Arc::new(AtomicU64::new(0)),
            tx_bytes: Arc::new(AtomicU64::new(0)),
            tots_sample: Mutex::new(None),
            rate_sample: Mutex::new(RateSample {
                sampled_at: Instant::now(),
                rx_bytes: 0,
                tx_bytes: 0,
                rx_rate: 0,
                tx_rate: 0,
            }),
            session_id: Mutex::new(String::new()),
            active_config_id: Mutex::new(0),
            started_at: Arc::new(Mutex::new(None)),
            tun_conf: Arc::new(Mutex::new(None)),
            bypass_routes: Arc::new(Mutex::new(Vec::new())),
            #[cfg(target_os = "windows")]
            windows_owned_bypass_routes: Arc::new(Mutex::new(Vec::new())),
            #[cfg(target_os = "windows")]
            windows_isolated_proxy: AtomicBool::new(false),
            #[cfg(target_os = "windows")]
            windows_isolated_route: AtomicBool::new(false),
            #[cfg(target_os = "windows")]
            split_router: Mutex::new(None),
            proxy_routes: Arc::new(Mutex::new(Vec::new())),
            physical_gateway: Arc::new(Mutex::new(String::new())),
            phase: Arc::new(RwLock::new("disconnected".into())),
            phase_message: Arc::new(RwLock::new(String::new())),

            #[cfg(target_os = "windows")]
            wintun: crate::wintun::new_shared_session(),
            #[cfg(target_os = "windows")]
            tun_generation: Arc::new(AtomicU64::new(0)),

            #[cfg(target_os = "linux")]
            handle: Mutex::new(None),
            #[cfg(target_os = "linux")]
            core_uid: AtomicU32::new(0),

            #[cfg(target_os = "macos")]
            handle: Mutex::new(None),
            core_pid: std::sync::atomic::AtomicU32::new(0),
            core_peer: Mutex::new(String::new()),
            operation: tokio::sync::Mutex::new(()),
            watchdog: Mutex::new(None),
        }
    }

    pub fn status(&self, config_id: i64) -> VpnStatus {
        let running = self.running.load(Ordering::Relaxed);
        let started_at = *self.started_at.lock();
        let uptime = started_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let since = started_at
            .map(|_| chrono::Utc::now().to_rfc3339())
            .unwrap_or_default();

        let phase = self.phase.read().clone();
        let message = self.phase_message.read().clone();
        VpnStatus {
            connected: running && phase == "connected",
            state: phase,
            uptime_sec: uptime,
            config_id,
            message,
            since,
        }
    }

    pub fn set_phase(&self, state: &str, message: &str) {
        *self.phase.write() = state.to_string();
        *self.phase_message.write() = message.to_string();
    }

    pub fn reset_stats(&self) {
        self.rx_bytes.store(0, Ordering::Relaxed);
        self.tx_bytes.store(0, Ordering::Relaxed);
        *self.tots_sample.lock() = None;
        *self.rate_sample.lock() = RateSample {
            sampled_at: Instant::now(),
            rx_bytes: 0,
            tx_bytes: 0,
            rx_rate: 0,
            tx_rate: 0,
        };
    }

    pub fn update_tots_worker_counts(&self, workers: u64, workers_target: u64) {
        let mut sample = self.tots_sample.lock();
        if sample.as_ref().is_none_or(|sample| sample.metrics.traffic.is_none()) {
            *sample = Some(TotsSample {
                metrics: TotsMetrics { workers, workers_target, ..TotsMetrics::default() },
                measured_at: Instant::now(),
                rates: None,
            });
        }
    }

    pub fn update_tots_metrics(&self, metrics: TotsMetrics) {
        let now = Instant::now();
        let mut sample = self.tots_sample.lock();
        let rates = sample.as_ref().and_then(|previous| {
            let elapsed = now.duration_since(previous.measured_at).as_secs_f64();
            let (rx, tx) = metrics.traffic?;
            let (last_rx, last_tx) = previous.metrics.traffic?;
            if elapsed < 0.25 {
                return previous.rates;
            }
            Some((
                (rx.checked_sub(last_rx)? as f64 / elapsed) as u64,
                (tx.checked_sub(last_tx)? as f64 / elapsed) as u64,
            ))
        });
        *sample = Some(TotsSample { metrics, measured_at: now, rates });
    }

    pub fn stats(&self) -> VpnStats {
        let running = self.running.load(Ordering::Relaxed);
        if let Some(sample) = self.tots_sample.lock().as_ref() {
            let fresh = sample.measured_at.elapsed() <= Duration::from_secs(15);
            let (rx_bytes, tx_bytes) = sample.metrics.traffic.unwrap_or_default();
            let (rx_rate, tx_rate) = sample.rates.filter(|_| fresh).unwrap_or_default();
            return VpnStats {
                rx_bytes,
                tx_bytes,
                rx_rate,
                tx_rate,
                active_sessions: if running && fresh { sample.metrics.workers as i32 } else { 0 },
                traffic_available: sample.metrics.traffic.is_some(),
                traffic_rates_available: fresh && sample.rates.is_some(),
                workers_available: fresh,
                tots: if fresh { sample.metrics.clone() } else { TotsMetrics::default() },
            };
        }
        let rx_bytes = self.rx_bytes.load(Ordering::Relaxed);
        let tx_bytes = self.tx_bytes.load(Ordering::Relaxed);
        let mut sample = self.rate_sample.lock();
        let elapsed = sample.sampled_at.elapsed().as_secs_f64();
        if elapsed >= 0.25 && (rx_bytes != sample.rx_bytes || tx_bytes != sample.tx_bytes) {
            sample.rx_rate = (rx_bytes.saturating_sub(sample.rx_bytes) as f64 / elapsed) as u64;
            sample.tx_rate = (tx_bytes.saturating_sub(sample.tx_bytes) as f64 / elapsed) as u64;
            sample.rx_bytes = rx_bytes;
            sample.tx_bytes = tx_bytes;
            sample.sampled_at = Instant::now();
        } else if elapsed >= 10.0 {
            sample.rx_rate = 0;
            sample.tx_rate = 0;
        }
        VpnStats {
            rx_bytes,
            tx_bytes,
            rx_rate: sample.rx_rate,
            tx_rate: sample.tx_rate,
            active_sessions: i32::from(running),
            traffic_available: true,
            traffic_rates_available: true,
            workers_available: false,
            tots: TotsMetrics::default(),
        }
    }

    pub async fn stop(&self) {
        let watchdog = { self.watchdog.lock().take() };
        if let Some(task) = watchdog { task.abort(); let _ = task.await; }
        self.stop_tun().await;
    }

    pub async fn stop_tun(&self) {
        self.running.store(false, Ordering::Release);
        self.session_id.lock().clear();
        *self.active_config_id.lock() = 0;
        #[cfg(target_os = "windows")]
        {
            // Invalidate both bridge threads before dropping the Wintun session.
            // A new TUN may set `running=true` almost immediately, so a separate
            // generation guard is required to prevent old threads from reviving.
            self.tun_generation.fetch_add(1, Ordering::AcqRel);
            *self.wintun.lock() = None;
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let session = { self.handle.lock().take() };
            if let Some(session) = session { session.stop().await; }
        }
        *self.started_at.lock() = None;
        *self.tun_conf.lock() = None;
        self.set_phase("disconnected", "");
    }
}

// ============================================================
//  Desktop routing helpers
// ============================================================

fn parse_ipv4_prefix(input: &str) -> Option<(Ipv4Addr, u8, Ipv4Addr)> {
    let trimmed = input.trim();
    if trimmed.is_empty() { return None; }
    let (ip_text, prefix) = match trimmed.split_once('/') {
        Some((ip, prefix)) => (ip, prefix.parse::<u8>().ok()?),
        None => (trimmed, 32),
    };
    if prefix > 32 { return None; }
    let ip = ip_text.parse::<Ipv4Addr>().ok()?;
    let mask_u32 = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
    let network = Ipv4Addr::from(u32::from(ip) & mask_u32);
    let mask = Ipv4Addr::from(mask_u32);
    Some((network, prefix, mask))
}

pub fn configure_bypass_routes(
    runtime: &VpnRuntime,
    mode: &str,
    raw: &str,
    events: &EventBus,
) {
    runtime.bypass_routes.lock().clear();
    if mode == "whitelist" {
        events.emit(Event::log(
            "[ROUTE] desktop whitelist mode is not applied yet; use blacklist for direct-IP exclusions",
        ));
        return;
    }

    let mut routes = runtime.bypass_routes.lock();
    for value in raw.lines().flat_map(|line| line.split(',')) {
        let value = value.trim();
        if value.is_empty() { continue; }
        if let Some((network, prefix, _)) = parse_ipv4_prefix(value) {
            let normalized = format!("{}/{}", network, prefix);
            if !routes.iter().any(|existing| existing == &normalized) {
                routes.push(normalized);
            }
        } else if value.parse::<std::net::Ipv6Addr>().is_ok() || value.contains(':') {
            // Current desktop tunnel is IPv4-only, therefore IPv6 traffic already
            // stays on the physical network and does not need a bypass route.
            events.emit(Event::log(format!(
                "[ROUTE] IPv6 exclusion {} is already direct (desktop tunnel is IPv4-only)",
                value
            )));
        } else {
            events.emit(Event::log(format!("[ROUTE] ignored invalid IP/CIDR: {}", value)));
        }
    }
}

#[cfg(target_os = "windows")]
fn get_physical_gateway() -> String {
    use std::process::Command;
    let out = match Command::new("cmd").args(["/c", "route", "print", "0.0.0.0"]).output() {
        Ok(o) => o,
        Err(_) => return String::new(),
    };
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if !line.contains("0.0.0.0") { continue; }
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() >= 3 && fields[0] == "0.0.0.0" {
            return fields[2].to_string();
        }
    }
    String::new()
}

#[cfg(any(target_os = "windows", test))]
fn partition_bypass_routes<F>(prefixes: &[String], mut add: F) -> (Vec<String>, Vec<String>)
where F: FnMut(&str) -> bool {
    let mut installed = Vec::new();
    let mut failed = Vec::new();
    for prefix in prefixes {
        if add(prefix) { installed.push(prefix.clone()); }
        else { failed.push(prefix.clone()); }
    }
    (installed, failed)
}

#[cfg(target_os = "windows")]
fn add_windows_bypass(prefix: &str, gateway: &str) -> bool {
    use std::process::Command;
    let Some((network, _plen, mask)) = parse_ipv4_prefix(prefix) else { return false; };
    if gateway.is_empty() { return false; }
    let destination = network.to_string();
    Command::new("route")
        .args([
            "ADD",
            &destination,
            "MASK",
            &mask.to_string(),
            gateway,
            "METRIC",
            "1",
        ])
        .output().is_ok_and(|output| output.status.success())
}

#[cfg(target_os = "windows")]
fn remove_windows_bypass(prefix: &str, gateway: &str) {
    use std::process::Command;
    let Some((network, _plen, mask)) = parse_ipv4_prefix(prefix) else { return; };
    if gateway.is_empty() { return; }
    let _ = Command::new("route")
        .args(["DELETE", &network.to_string(), "MASK", &mask.to_string(), gateway])
        .output();
}

pub fn tunnel_ipv4(runtime: &VpnRuntime) -> Result<Ipv4Addr> {
    let conf = runtime.tun_conf.lock().clone()
        .ok_or_else(|| anyhow::anyhow!("tunnel parameters are not ready"))?;
    conf.ip.parse::<Ipv4Addr>()
        .map_err(|e| anyhow::anyhow!("invalid tunnel IPv4 {}: {}", conf.ip, e))
}

pub fn tunnel_dns_ipv4(runtime: &VpnRuntime) -> Option<Ipv4Addr> {
    runtime.tun_conf.lock().as_ref().and_then(|conf| {
        conf.dns.split(',').map(str::trim).find_map(|v| v.parse::<Ipv4Addr>().ok())
    })
}

pub fn ensure_proxy_route(runtime: &VpnRuntime, target: IpAddr, events: &EventBus) -> Result<()> {
    #[cfg(target_os = "windows")]
    if runtime.windows_isolated_proxy.load(Ordering::Acquire) {
        return Ok(());
    }
    let IpAddr::V4(ip) = target else {
        anyhow::bail!("desktop SOCKS5 tunnel currently supports IPv4 destinations only");
    };
    let prefix = format!("{}/32", ip);
    {
        let routes = runtime.proxy_routes.lock();
        if routes.iter().any(|existing| existing == &prefix) {
            return Ok(());
        }
    }

    #[cfg(target_os = "windows")]
    {
        use std::process::Command;
        let output = Command::new("netsh")
            .args([
                "interface", "ipv4", "add", "route",
                &format!("prefix={}", prefix),
                "interface=\"CSQTT\"",
                "nexthop=0.0.0.0",
                "metric=1",
                "store=active",
            ])
            .output()
            .map_err(|e| anyhow::anyhow!("netsh route {}: {}", prefix, e))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            anyhow::bail!("netsh route {} failed: {}{}", prefix, stdout.trim(), stderr.trim());
        }
    }

    #[cfg(target_os = "linux")]
    {
        use std::process::Command;
        let source = tunnel_ipv4(runtime)?;
        let output = Command::new("ip")
            .args([
                "-4", "route", "replace", &prefix,
                "dev", "csqtt0",
                "src", &source.to_string(),
            ])
            .output()
            .map_err(|e| anyhow::anyhow!("ip route {}: {}", prefix, e))?;
        if !output.status.success() {
            anyhow::bail!(
                "ip route {} failed: {}",
                prefix,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
    }

    runtime.proxy_routes.lock().push(prefix.clone());
    events.emit(Event::log(format!("[PROXY] tunnel route ready: {}", prefix)));
    Ok(())
}

// ============================================================
//  Маршруты и DNS
// ============================================================

#[cfg(target_os = "windows")]
pub fn setup_routes(runtime: &VpnRuntime, tun_ip: &str, tun_dns: &str, events: &EventBus) {
    #[cfg(target_os = "windows")]
    setup_routes_windows(runtime, tun_ip, tun_dns, events);
}

#[cfg(target_os = "windows")]
pub fn cleanup_routes(runtime: &VpnRuntime, events: &EventBus) {
    #[cfg(target_os = "windows")]
    cleanup_routes_windows(runtime, events);
}

#[cfg(target_os = "windows")]
fn setup_routes_windows(runtime: &VpnRuntime, tun_ip: &str, tun_dns: &str, events: &EventBus) {
    use std::process::Command;

    let gateway = get_physical_gateway();
    if !gateway.is_empty() {
        events.emit(Event::log(format!("[TUN] physical gateway: {}", gateway)));
    }
    *runtime.physical_gateway.lock() = gateway.clone();

    let bypass_list = runtime.bypass_routes.lock().clone();
    let (installed, failed) = partition_bypass_routes(&bypass_list, |prefix| add_windows_bypass(prefix, &gateway));
    runtime.windows_owned_bypass_routes.lock().extend(installed);
    for prefix in failed {
        events.emit(Event::log(format!("[ROUTE] Не удалось добавить исключение {prefix}; существующий маршрут не будет удалён")));
    }

    let _ = Command::new("netsh")
        .args(["interface", "ipv4", "set", "address",
               "name=\"CSQTT\"", "source=static",
               &format!("address={}", tun_ip), "mask=255.255.255.255"])
        .output();

    let _ = Command::new("netsh")
        .args(["interface", "ipv4", "set", "subinterface",
               "\"CSQTT\"", &format!("mtu={}", TUN_MTU), "store=active"])
        .output();

    let mut dns_index = 1;
    for dns in tun_dns.split(',') {
        let dns = dns.trim();
        if dns.is_empty() || dns_index > 2 { continue; }
        let _ = Command::new("netsh")
            .args(["interface", "ipv4", "add", "dnsservers",
                   "name=\"CSQTT\"",
                   &format!("address={}", dns),
                   &format!("index={}", dns_index),
                   "validate=no"])
            .output();
        dns_index += 1;
    }

    let _ = Command::new("netsh")
        .args(["interface", "ipv4", "add", "route",
               "prefix=0.0.0.0/0", "interface=\"CSQTT\"",
               "nexthop=0.0.0.0", "metric=5", "store=active"])
        .output();

    events.emit(Event::log("[TUN] Windows routes + DNS configured"));
}

#[cfg(target_os = "windows")]
fn cleanup_routes_windows(runtime: &VpnRuntime, events: &EventBus) {
    use std::process::Command;

    let _ = Command::new("netsh")
        .args(["interface", "ipv4", "delete", "route",
               "prefix=0.0.0.0/0", "interface=\"CSQTT\"", "store=active"])
        .output();
    runtime.windows_isolated_route.store(false, Ordering::Release);
    runtime.windows_isolated_proxy.store(false, Ordering::Release);

    let bypass_list = std::mem::take(&mut *runtime.windows_owned_bypass_routes.lock());
    let gateway = runtime.physical_gateway.lock().clone();
    for prefix in &bypass_list {
        remove_windows_bypass(prefix, &gateway);
    }
    runtime.bypass_routes.lock().clear();

    let proxy_routes = runtime.proxy_routes.lock().clone();
    for prefix in &proxy_routes {
        let _ = Command::new("netsh")
            .args([
                "interface", "ipv4", "delete", "route",
                &format!("prefix={}", prefix),
                "interface=\"CSQTT\"",
                "store=active",
            ])
            .output();
    }
    runtime.proxy_routes.lock().clear();
    *runtime.physical_gateway.lock() = String::new();

    events.emit(Event::log("[TUN] Windows routes cleaned"));
}

// ============================================================
//  Windows: Wintun + UDP-мост
// ============================================================

#[cfg(target_os = "windows")]
pub fn start_tun(
    runtime: Arc<VpnRuntime>,
    tun_ip: String,
    tun_dns: String,
    events: EventBus,
) -> Result<()> {
    start_tun_windows(runtime, tun_ip, tun_dns, events, true)
}

#[cfg(target_os = "windows")]
pub fn start_proxy_tun(
    runtime: Arc<VpnRuntime>,
    tun_ip: String,
    tun_dns: String,
    events: EventBus,
) -> Result<()> {
    start_tun_windows(runtime, tun_ip, tun_dns, events, false)
}

#[cfg(target_os = "windows")]
fn configure_proxy_adapter_windows(tun_ip: &str, events: &EventBus) {
    use std::process::Command;

    let _ = Command::new("netsh")
        .args([
            "interface", "ipv4", "set", "address",
            "name=\"CSQTT\"", "source=static",
            &format!("address={}", tun_ip), "mask=255.255.255.255",
        ])
        .output();

    let _ = Command::new("netsh")
        .args([
            "interface", "ipv4", "set", "subinterface",
            "\"CSQTT\"", &format!("mtu={}", TUN_MTU), "store=active",
        ])
        .output();

    // Proxy mode deliberately has no default route and does not replace system DNS.
    let _ = Command::new("netsh")
        .args([
            "interface", "ipv4", "delete", "route",
            "prefix=0.0.0.0/0", "interface=\"CSQTT\"", "store=active",
        ])
        .output();

    events.emit(Event::log("[TUN] Windows proxy adapter configured without default route"));
}

#[cfg(target_os = "windows")]
fn start_tun_windows(
    runtime: Arc<VpnRuntime>,
    tun_ip: String,
    tun_dns: String,
    events: EventBus,
    full_tunnel: bool,
) -> Result<()> {
    use std::net::UdpSocket;
    use std::path::PathBuf;

    let app_dir = crate::state::app_dir()?;
    let dll_path: PathBuf = app_dir.join("wintun.dll");
    events.emit(Event::log(format!("[WINTUN] загружаю DLL: {}", dll_path.display())));

    let session = crate::wintun::WintunSession::open_or_create(&dll_path)?;
    events.emit(Event::log(format!(
        "[WINTUN] адаптер {} готов, ring={} bytes",
        session.adapter_name(),
        crate::wintun::WINTUN_RING_CAPACITY
    )));

    let sock = UdpSocket::bind("127.0.0.1:0")?;
    sock.connect(format!("127.0.0.1:{}", CORE_LISTEN_PORT))?;
    // The receive side must wake periodically so a retry can retire this bridge
    // even if the core is not currently sending any packets.
    sock.set_read_timeout(Some(Duration::from_millis(250)))?;

    use std::os::windows::io::AsRawSocket;
    const SOL_SOCKET: i32 = 0xFFFF;
    const SO_RCVBUF: i32 = 0x1002;
    const SO_SNDBUF: i32 = 0x1001;
    const BUFSIZE: i32 = 8 * 1024 * 1024;

    extern "system" {
        fn setsockopt(s: usize, level: i32, optname: i32, optval: *const i8, optlen: i32) -> i32;
    }

    let raw = sock.as_raw_socket();
    unsafe {
        let v = BUFSIZE;
        setsockopt(raw as usize, SOL_SOCKET, SO_RCVBUF, &v as *const i32 as *const i8, std::mem::size_of::<i32>() as i32);
        setsockopt(raw as usize, SOL_SOCKET, SO_SNDBUF, &v as *const i32 as *const i8, std::mem::size_of::<i32>() as i32);
    }

    let sock = Arc::new(sock);

    *runtime.tun_conf.lock() = Some(TunConf {
        ip: tun_ip.clone(),
        dns: tun_dns.clone(),
        mtu: TUN_MTU,
    });

    {
        let mut guard = runtime.wintun.lock();
        *guard = Some(session);
    }

    runtime.rx_bytes.store(0, Ordering::Relaxed);
    runtime.tx_bytes.store(0, Ordering::Relaxed);
    let generation = runtime.tun_generation.fetch_add(1, Ordering::AcqRel) + 1;
    runtime.running.store(true, Ordering::Release);
    *runtime.started_at.lock() = Some(Instant::now());
    *runtime.session_id.lock() = uuid::Uuid::new_v4().to_string();

    if full_tunnel {
        setup_routes(&runtime, &tun_ip, &tun_dns, &events);
    } else {
        configure_proxy_adapter_windows(&tun_ip, &events);
        if runtime.windows_isolated_proxy.load(Ordering::Acquire) {
            // Windows may keep the freshly configured address tentative while
            // duplicate-address detection runs. A successful netsh call does
            // not mean sockets can bind yet (WSAEADDRNOTAVAIL / 10049).
            let mut ready = false;
            for _ in 0..75 {
                if std::net::UdpSocket::bind((tun_ip.as_str(), 0)).is_ok() {
                    ready = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            if !ready { anyhow::bail!("Windows не завершила назначение адреса туннеля"); }
            let result = std::process::Command::new("netsh")
                .args(["interface", "ipv4", "add", "route", "prefix=0.0.0.0/0", "interface=CSQTT", "nexthop=0.0.0.0", "metric=9000", "store=active"])
                .output().context("Не удалось запустить netsh для изолированного туннеля")?;
            if !result.status.success() {
                anyhow::bail!("Не удалось настроить маршрут изолированного туннеля: {}", String::from_utf8_lossy(&result.stderr));
            }
            runtime.windows_isolated_route.store(true, Ordering::Release);
        }
    }

    let running_a = runtime.running.clone();
    let generation_a = runtime.tun_generation.clone();
    let tx_bytes = runtime.tx_bytes.clone();
    let events_a = events.clone();
    let wintun_a = runtime.wintun.clone();
    let sock_a = sock.clone();

    let wintun_b = runtime.wintun.clone();
    let sock_b = sock.clone();
    let running_b = runtime.running.clone();
    let generation_b = runtime.tun_generation.clone();
    let rx_bytes = runtime.rx_bytes.clone();

    std::thread::Builder::new()
        .name("wintun->udp".into())
        .spawn(move || {
            let mut buf = vec![0u8; 65535];
            while running_a.load(Ordering::Relaxed)
                && generation_a.load(Ordering::Acquire) == generation
            {
                let n = {
                    let guard = wintun_a.lock();
                    match guard.as_ref() {
                        Some(sess) => sess.recv_into(&mut buf),
                        None => 0,
                    }
                };
                if n == 0 {
                    std::thread::sleep(Duration::from_micros(200));
                    continue;
                }
                match sock_a.send(&buf[..n]) {
                    Ok(sent) => { tx_bytes.fetch_add(sent as u64, Ordering::Relaxed); }
                    Err(e) => { events_a.emit(Event::log(format!("[TUN] udp send: {}", e))); }
                }
            }
            log::info!("[TUN] wintun->udp stop");
        })
        .map_err(|e| anyhow!("spawn wintun->udp: {}", e))?;

    std::thread::Builder::new()
        .name("udp->wintun".into())
        .spawn(move || {
            let mut buf = vec![0u8; 65535];
            while running_b.load(Ordering::Relaxed)
                && generation_b.load(Ordering::Acquire) == generation
            {
                let n = match sock_b.recv(&mut buf) {
                    Ok(n) if n > 0 => n,
                    Ok(_) => continue,
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                    Err(_) => break,
                };
                let guard = wintun_b.lock();
                if let Some(sess) = guard.as_ref() {
                    if let Err(_e) = sess.send_packet(&buf[..n]) {
                        std::thread::sleep(Duration::from_micros(200));
                    } else {
                        rx_bytes.fetch_add(n as u64, Ordering::Relaxed);
                    }
                }
            }
            log::info!("[TUN] udp->wintun stop");
        })
        .map_err(|e| anyhow!("spawn udp->wintun: {}", e))?;

    events.emit(Event::log(if full_tunnel {
        "[TUN] Wintun bridge started (full tunnel)"
    } else {
        "[TUN] Wintun bridge started (SOCKS5 proxy mode)"
    }));
    Ok(())
}

// ============================================================
//  Linux: TUN через крейт tun
// ============================================================

#[cfg(target_os = "linux")]
pub fn start_tun(
    runtime: Arc<VpnRuntime>,
    tun_ip: String,
    tun_dns: String,
    events: EventBus,
) -> Result<()> {
    start_tun_linux(runtime, tun_ip, tun_dns, events, true)
}

#[cfg(target_os = "linux")]
pub fn start_proxy_tun(
    runtime: Arc<VpnRuntime>,
    tun_ip: String,
    tun_dns: String,
    events: EventBus,
) -> Result<()> {
    start_tun_linux(runtime, tun_ip, tun_dns, events, false)
}

#[cfg(target_os = "linux")]
fn start_tun_linux(
    runtime: Arc<VpnRuntime>,
    tun_ip: String,
    tun_dns: String,
    events: EventBus,
    full_tunnel: bool,
) -> Result<()> {
    let bypass = runtime.bypass_routes.lock().clone();
    let session = crate::linux_tun::Session::start(
        "csqtt0",
        &tun_ip,
        &tun_dns,
        TUN_MTU,
        CORE_LISTEN_PORT,
        runtime.core_uid.load(Ordering::Acquire),
        runtime.running.clone(),
        runtime.rx_bytes.clone(),
        runtime.tx_bytes.clone(),
        events.clone(),
        full_tunnel,
        bypass,
    )?;
    *runtime.handle.lock() = Some(session);
    *runtime.started_at.lock() = Some(Instant::now());
    *runtime.session_id.lock() = uuid::Uuid::new_v4().to_string();
    *runtime.tun_conf.lock() = Some(TunConf { ip: tun_ip, dns: tun_dns, mtu: TUN_MTU });
    events.emit(Event::log(if full_tunnel {
        "[TUN] bridge started (Linux full tunnel)"
    } else {
        "[TUN] bridge started (Linux SOCKS5 proxy mode)"
    }));
    Ok(())
}

// ============================================================
//  macOS: utun через крейт tun
// ============================================================

#[cfg(target_os = "macos")]
pub fn start_tun(
    runtime: Arc<VpnRuntime>,
    tun_ip: String,
    tun_dns: String,
    events: EventBus,
) -> Result<()> {
    start_tun_macos(runtime, tun_ip, tun_dns, events, true)
}

#[cfg(target_os = "macos")]
pub fn start_proxy_tun(
    runtime: Arc<VpnRuntime>,
    tun_ip: String,
    tun_dns: String,
    events: EventBus,
) -> Result<()> {
    start_tun_macos(runtime, tun_ip, tun_dns, events, false)
}

#[cfg(target_os = "macos")]
fn start_tun_macos(
    runtime: Arc<VpnRuntime>,
    tun_ip: String,
    tun_dns: String,
    events: EventBus,
    full_tunnel: bool,
) -> Result<()> {
    let bypass = runtime.bypass_routes.lock().clone();
    let peer = runtime.core_peer.lock().clone();
    let session = crate::macos_tun::Session::start(
        &tun_ip,
        &tun_dns,
        TUN_MTU,
        CORE_LISTEN_PORT,
        runtime.core_pid.load(Ordering::Acquire),
        &peer,
        runtime.running.clone(),
        runtime.rx_bytes.clone(),
        runtime.tx_bytes.clone(),
        events.clone(),
        full_tunnel,
        bypass,
    )?;
    *runtime.handle.lock() = Some(session);
    *runtime.started_at.lock() = Some(Instant::now());
    *runtime.session_id.lock() = uuid::Uuid::new_v4().to_string();
    *runtime.tun_conf.lock() = Some(TunConf { ip: tun_ip, dns: tun_dns, mtu: TUN_MTU });
    events.emit(Event::log(if full_tunnel {
        "[TUN] bridge started (macOS full tunnel)"
    } else {
        "[TUN] bridge started (macOS SOCKS5 proxy mode)"
    }));
    Ok(())
}

// ============================================================
//  Парсинг логов ядра
// ============================================================

pub fn parse_tunconf(line: &str) -> Option<(String, String)> {
    if let Some(rest) = line.strip_prefix("TUNCONF:") {
        let parts: Vec<&str> = rest.splitn(2, ':').collect();
        if parts.len() == 2 {
            return Some((parts[0].trim().to_string(), parts[1].trim().to_string()));
        }
    }

    if line.contains("Tunnel IP:") && line.contains("DNS:") {
        let ip_idx = line.find("Tunnel IP:")?;
        let dns_idx = line.find("DNS:")?;
        if dns_idx > ip_idx {
            let ip_part = line[ip_idx + 10..dns_idx].trim().trim_end_matches('|').trim();
            let ip_clean = ip_part.split('/').next()?.trim().to_string();
            let dns_part = line[dns_idx + 4..].split('|').next()?.trim().to_string();
            if !ip_clean.is_empty() && !dns_part.is_empty() {
                return Some((ip_clean, dns_part));
            }
        }
    }
    None
}

pub fn parse_stats(line: &str) -> Option<(i32, f64)> {
    if !line.contains("Активных:") {
        return None;
    }
    let idx = line.find("Активных:")?;
    let after = &line[idx + "Активных:".len()..];
    let trimmed = after.trim_start();

    let end = trimmed
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(trimmed.len());
    if end == 0 {
        return None;
    }
    let active: i32 = trimmed[..end].parse().ok()?;

    let traffic = line
        .find("Трафик:")
        .and_then(|i| {
            let after = &line[i + "Трафик:".len()..];
            let t = after.trim_start();
            let end = t
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(t.len());
            t[..end].parse::<f64>().ok()
        })
        .unwrap_or(0.0);

    Some((active, traffic))
}

fn tracing_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split_whitespace().find_map(|part| {
        let part = part.trim_matches(|c: char| c == ',' || c == ';');
        part.strip_prefix(key)?.strip_prefix('=')
    })
}

fn strip_tots_ansi(line: &str) -> std::borrow::Cow<'_, str> {
    static ANSI: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    ANSI.get_or_init(|| regex::Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]").unwrap())
        .replace_all(line, "")
}

fn tots_worker_counts(line: &str) -> Option<(u64, u64)> {
    let workers = tracing_field(line, "workers")
        .or_else(|| tracing_field(line, "workers_healthy"))?
        .parse::<u64>().ok()?;
    let target = tracing_field(line, "workers_target")?.parse::<u64>().ok()?;
    (target > 0 && target <= 256 && workers <= target).then_some((workers, target))
}

fn tots_traffic(line: &str) -> Option<(u64, u64)> {
    let bytes = |key| tracing_field(line, key)?.parse::<u64>().ok();
    let mib = |key| {
        let bytes = tracing_field(line, key)?.parse::<f64>().ok()? * 1_048_576.0;
        (bytes.is_finite() && bytes >= 0.0 && bytes < u64::MAX as f64)
            .then(|| bytes.round() as u64)
    };
    bytes("tun_rx_bytes").zip(bytes("tun_tx_bytes"))
        .or_else(|| mib("tun_rx_mb").zip(mib("tun_tx_mb")))
}

/// Read actual worker counts and traffic from the native ToTS status record.
pub fn parse_tots_status(raw: &str) -> Option<TotsMetrics> {
    if !raw.to_ascii_lowercase().contains("tots status") {
        return None;
    }
    let line = strip_tots_ansi(raw);
    let (workers, workers_target) = tots_worker_counts(&line)?;
    let providers = ["vk", "jazz", "ya_docs", "mail_docs", "cups", "max", "telemost"];
    let counts = |suffix: &str, expected: u64| {
        let counts: std::collections::BTreeMap<_, _> = providers.into_iter()
            .filter_map(|key| {
                let count = tracing_field(&line, &format!("workers_{key}{suffix}"))?.parse::<u64>().ok()?;
                Some((key, count))
            }).collect();
        let valid = !counts.is_empty()
            && counts.values().all(|&count| count <= expected)
            && counts.values().sum::<u64>() == expected;
        (counts, valid)
    };
    let (active, worker_providers_available) = counts("", workers);
    let (targets, targets_available) = counts("_target", workers_target);
    let count = |name| active.get(name).copied().unwrap_or_default();
    Some(TotsMetrics {
        traffic: tots_traffic(&line),
        workers,
        workers_target,
        workers_vk: count("vk"),
        workers_jazz: count("jazz"),
        workers_ya_docs: count("ya_docs"),
        workers_mail_docs: count("mail_docs"),
        workers_cups: count("cups"),
        workers_max: count("max"),
        workers_telemost: count("telemost"),
        worker_providers_available,
        worker_targets: if targets_available { targets } else { Default::default() },
        tunnel_rtt_ms: tracing_field(&line, "rtt_p50_ms").and_then(|value| value.parse().ok())
            .filter(|value| workers > 0 && (1..=60_000).contains(value)).unwrap_or_default(),
    })
}

/// Worker counts are available on the initial TUN and pool-ready messages.
pub fn parse_tots_worker_status(line: &str) -> Option<(u64, u64)> {
    let lower = line.to_ascii_lowercase();
    if !lower.contains("tots worker pool ready")
        && !lower.contains("tots tun connected")
        && !lower.contains("tots windows full-tunnel connected")
    {
        return None;
    }
    tots_worker_counts(&strip_tots_ansi(line))
}

/// The pool-ready log is not enough: TUN and default routes are established
/// only after tots-client emits this explicit message.
pub fn is_tots_tun_connected(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("tots tun connected")
        || lower.contains("tots windows full-tunnel connected")
}

pub fn extract_ipv4_addrs(line: &str) -> Vec<String> {
    use std::net::Ipv4Addr;
    let mut result = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        let mut dots = 0;
        let mut last_was_digit = false;

        while i < bytes.len() {
            let c = bytes[i];
            if c.is_ascii_digit() {
                last_was_digit = true;
                i += 1;
            } else if c == b'.' && last_was_digit && dots < 3 {
                dots += 1;
                last_was_digit = false;
                i += 1;
            } else {
                break;
            }
        }

        if dots == 3 && last_was_digit {
            if let Ok(candidate) = std::str::from_utf8(&bytes[start..i]) {
                if candidate.parse::<Ipv4Addr>().is_ok() {
                    result.push(candidate.to_string());
                }
            }
        } else {
            i = start + 1;
        }
    }

    result
}

#[cfg(test)]
mod route_ownership_tests {
    use super::{partition_bypass_routes, VpnRuntime};
    use std::sync::atomic::Ordering;

    #[test]
    fn tunnel_is_not_reported_connected_before_routing_is_ready() {
        let runtime = VpnRuntime::new();
        runtime.set_phase("connecting", "");
        runtime.running.store(true, Ordering::Release);
        assert!(!runtime.status(1).connected);
        runtime.set_phase("connected", "");
        assert!(runtime.status(1).connected);
    }

    #[test]
    fn only_successfully_added_routes_are_owned() {
        let requested = vec!["192.0.2.0/24".into(), "198.51.100.1/32".into()];
        let (owned, failed) = partition_bypass_routes(&requested, |route| route == "192.0.2.0/24");
        assert_eq!(owned, vec!["192.0.2.0/24"]);
        assert_eq!(failed, vec!["198.51.100.1/32"]);
    }
}

#[cfg(all(test, target_os = "windows"))]
mod windows_lifecycle_tests {
    use super::*;

    #[tokio::test]
    async fn stop_cancels_watchdog_and_clears_runtime_without_tun() {
        struct OnDrop(Arc<AtomicBool>);
        impl Drop for OnDrop {
            fn drop(&mut self) { self.0.store(true, Ordering::Release); }
        }

        let runtime = VpnRuntime::new();
        let started = Arc::new(tokio::sync::Notify::new());
        let cancelled = Arc::new(AtomicBool::new(false));
        let started_task = started.clone();
        let cancelled_task = cancelled.clone();
        *runtime.watchdog.lock() = Some(tokio::spawn(async move {
            let _on_drop = OnDrop(cancelled_task);
            started_task.notify_one();
            std::future::pending::<()>().await;
        }));
        started.notified().await;
        runtime.running.store(true, Ordering::Release);
        *runtime.started_at.lock() = Some(Instant::now());
        *runtime.tun_conf.lock() = Some(TunConf {
            ip: "192.0.2.1".into(), dns: "192.0.2.53".into(), mtu: TUN_MTU,
        });

        tokio::time::timeout(Duration::from_secs(2), runtime.stop()).await.unwrap();
        assert!(cancelled.load(Ordering::Acquire));
        assert!(!runtime.running.load(Ordering::Acquire));
        assert!(runtime.watchdog.lock().is_none());
        assert!(runtime.wintun.lock().is_none());
        assert!(runtime.started_at.lock().is_none());
        assert!(runtime.tun_conf.lock().is_none());
        runtime.stop().await;
    }
}


#[cfg(test)]
mod tots_log_tests {
    use super::*;

    #[test]
    fn parses_tots_status_counters_and_workers() {
        let line = "2026-11-20T10:00:00Z INFO tots_client::workers: ToTS status tun_tx_mb=1.5 tun_rx_mb=2.25 workers=7 workers_target=10 workers_vk=3 workers_jazz=2 workers_ya_docs=1 workers_mail_docs=1 workers_cups=0 rtt_min_ms=12.0";
        let stats = parse_tots_status(line).expect("ToTS status line should parse");
        assert_eq!(stats.traffic, Some((2_359_296, 1_572_864)));
        assert_eq!(stats.workers, 7);
        assert_eq!(stats.workers_target, 10);
        assert_eq!(stats.workers_vk, 3);
        assert_eq!(stats.workers_jazz, 2);
        assert_eq!(stats.workers_ya_docs, 1);
        assert_eq!(stats.workers_mail_docs, 1);
        assert_eq!(stats.workers_cups, 0);
    }

    #[test]
    fn tots_counts_new_providers_and_prefers_exact_traffic() {
        let stats = parse_tots_status(concat!(
            "ToTS status \x1b[3mworkers\x1b[0m=3 workers_target=4 ",
            "workers_vk=1 workers_max=1 workers_telemost=1 ",
            "workers_vk_target=1 workers_max_target=1 workers_telemost_target=2 ",
            "tun_rx_bytes=134514 tun_tx_bytes=1187 tun_rx_mb=0 tun_tx_mb=0",
        )).unwrap();
        assert_eq!(stats.traffic, Some((134_514, 1_187)));
        assert!(stats.worker_providers_available);
        assert_eq!(stats.workers_telemost, 1);
        assert_eq!(stats.worker_targets["telemost"], 2);
    }

    #[test]
    fn tots_rate_only_changes_with_native_samples() {
        let runtime = VpnRuntime::new();
        let status = |rx, tx| TotsMetrics {
            traffic: Some((rx, tx)),
            workers: 1,
            workers_target: 1,
            ..TotsMetrics::default()
        };
        runtime.update_tots_metrics(status(20, 50));
        assert!(!runtime.stats().traffic_rates_available);
        runtime.tots_sample.lock().as_mut().unwrap().measured_at -= Duration::from_secs(5);
        runtime.update_tots_metrics(status(1020, 550));
        assert!(runtime.stats().rx_rate >= 190);
        assert_eq!(runtime.stats().rx_bytes, 1020);
        assert!(runtime.stats().workers_available);
        runtime.tots_sample.lock().as_mut().unwrap().measured_at -= Duration::from_secs(5);
        runtime.update_tots_metrics(status(1020, 550));
        assert!(runtime.stats().traffic_rates_available);
        assert_eq!(runtime.stats().rx_rate, 0);
        runtime.reset_stats();
        assert!(!runtime.stats().workers_available);
    }

    #[test]
    fn parses_worker_pool_counts_before_tun_is_ready() {
        assert_eq!(
            parse_tots_worker_status("ToTS worker pool ready workers=8 workers_target=10"),
            Some((8, 10)),
        );
    }

    #[test]
    fn does_not_mark_worker_pool_ready_as_tun_connected() {
        assert!(!is_tots_tun_connected("ToTS worker pool ready workers=10"));
        assert!(is_tots_tun_connected("ToTS TUN connected workers=10"));
    }

    #[test]
    fn recognizes_windows_full_tunnel_readiness_and_worker_counts() {
        let line = "ToTS Windows full-tunnel connected workers=10 workers_target=10";
        assert!(is_tots_tun_connected(line));
        assert_eq!(parse_tots_worker_status(line), Some((10, 10)));
    }
}
