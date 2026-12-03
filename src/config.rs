use anyhow::{bail, Context, Result};
use serde::{Deserialize,Serialize};
use std::{collections::{HashMap, HashSet}, fs, io::{Read, Write}, os::unix::fs::OpenOptionsExt, path::Path, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
pub enum ShapeMode { Fixed, Adaptive, Congestion, Hybrid, Quota }
#[derive(Clone, Debug, PartialEq,Serialize,Deserialize)]
pub struct Policy {
    pub peak:u64, pub min:u64, pub trigger:f64, pub ramp:f64, pub recovery:f64,
    pub threshold:f64, pub idle:f64, pub average:f64, pub decay:f64, pub recovery_ramp:f64,
    pub mode:ShapeMode, pub congestion:f64, pub quota_bytes:u64,
}
impl Policy {
    pub fn enabled(&self)->bool { self.min < self.peak && self.mode != ShapeMode::Fixed && (self.trigger>0.0 || self.mode==ShapeMode::Quota) }
    fn validate(&self,max:u64)->Result<()> {
        if !(1000<=self.min && self.min<=self.peak && self.peak<=max) {bail!("require 1 <= speed_client_min <= speed_client <= max_limit (Mbps)")}
        if !(0.0..=86400.0).contains(&self.trigger) || !(2.0..=86400.0).contains(&self.ramp) || !(2.0..=86400.0).contains(&self.recovery) || !(0.01..=1.0).contains(&self.threshold) || !(0.0..self.threshold).contains(&self.idle) || !(0.0..=120.0).contains(&self.average) || !(0.0..=10.0).contains(&self.decay) || !(0.0..=86400.0).contains(&self.recovery_ramp) || !(0.01..=1.0).contains(&self.congestion) || self.quota_bytes==0 {bail!("invalid shaping policy")}
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct Config {
    pub max:u64, pub default:Policy, pub dry:bool, pub tags:HashSet<String>, pub interface:String, pub token:String,
    pub port:u16, pub event_backend:String, pub unix_socket:String, pub max_flows:usize, pub sample:Duration, pub batch_ms:u64, pub profiles_file:String,
    pub persist:bool, pub state_ttl:u64, pub socket_lookup_threshold:usize, pub metrics:bool,
    pub socket_backend:String, pub network_backend:String, pub classifier_backend:String, pub stats_backend:String,
    pub workers:usize, pub queue_size:usize, pub max_http:usize, pub reconcile_interval:u64, pub profile_write:bool,
}
pub const CONFIG_FILE: &str = "/config/config.json";
pub const PROFILES_FILE: &str = "/config/profiles.json";

// External settings use Mbps, seconds, percentages and JSON-native types.
#[derive(Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    max_limit: u64,
    speed_client: u64,
    speed_client_min: u64,
    mode: ShapeMode,
    shape: f64,
    ramp: f64,
    recovery: f64,
    threshold: f64,
    idle_pct: f64,
    average_window: f64,
    decay: f64,
    recovery_ramp: f64,
    congestion_threshold: f64,
    quota_mb: u64,
    interface: String,
    inbound_tags: Vec<String>,
    webhook_token: Option<String>,
    webhook_port: u16,
    event_backend: String,
    unix_socket: String,
    dry_run: bool,
    socket_backend: String,
    network_backend: String,
    classifier_backend: String,
    stats_backend: String,
    max_flows: usize,
    sample_interval: u64,
    batch_ms: u64,
    socket_lookup_threshold: usize,
    workers: usize,
    queue_size: usize,
    max_http: usize,
    reconcile_interval: u64,
    profile_write: bool,
    persist_state: bool,
    state_ttl: u64,
    metrics: bool,
 }
impl Default for Settings {
    fn default() -> Self { Self {
        max_limit: 100,
        speed_client: 10,
        speed_client_min: 2,
        mode: ShapeMode::Adaptive,
        shape: 60.0,
        ramp: 60.0,
        recovery: 30.0,
        threshold: 70.0,
        idle_pct: 20.0,
        average_window: 10.0,
        decay: 0.5,
        recovery_ramp: 15.0,
        congestion_threshold: 80.0,
        quota_mb: 1000,
        interface: "auto".into(),
        inbound_tags: vec!["DEFAULT".into()],
        webhook_token: None,
        webhook_port: 9876,
        event_backend: "unix".into(),
        unix_socket: "@shape".into(),
        dry_run: true,
        socket_backend: "auto".into(),
        network_backend: "auto".into(),
        classifier_backend: "flower".into(),
        stats_backend: "auto".into(),
        max_flows: 65536,
        sample_interval: 2000,
        batch_ms: 100,
        socket_lookup_threshold: 16,
        workers: 2,
        queue_size: 8192,
        max_http: 256,
        reconcile_interval: 30,
        profile_write: false,
        persist_state: true,
        state_ttl: 86400,
        metrics: true,
    } }
}
fn mbps(n:u64)->Result<u64>{n.checked_mul(1000).context("speed overflow")}
fn mb(n:u64)->Result<u64>{n.checked_mul(1_000_000).context("quota overflow")}
impl Config {
    pub fn load() -> Result<Self> {
        let text = fs::read_to_string(CONFIG_FILE).with_context(|| format!("read {CONFIG_FILE}"))?;
        Self::parse(&text).with_context(|| format!("invalid {CONFIG_FILE}"))
    }
    /// Only daemon startup initializes the configuration; CLI reads remain read-only.
    pub fn initialize() -> Result<Self> {
        initialize_at(Path::new(CONFIG_FILE)).with_context(|| format!("initialize {CONFIG_FILE}"))
    }
    pub(crate) fn parse(text: &str) -> Result<Self> {
        if text.len() > 262144 { bail!("config file too large") }
        if !text.trim_start().starts_with('{') { bail!("config must be a JSON object") }
        let s: Settings = serde_json::from_str(text).context("invalid config JSON")?;
        let max = mbps(s.max_limit)?;
        let default = Policy { peak: mbps(s.speed_client)?, min: mbps(s.speed_client_min)?,
            trigger: s.shape, ramp: s.ramp, recovery: s.recovery, threshold: s.threshold/100.0,
            idle: s.idle_pct/100.0, average: s.average_window, decay: s.decay,
            recovery_ramp: s.recovery_ramp, mode: s.mode, congestion: s.congestion_threshold/100.0,
            quota_bytes: mb(s.quota_mb)? };
        if max > 100_000_000 { bail!("max_limit > 100000 Mbps") }
        default.validate(max)?;
        if !(1..=262144).contains(&s.max_flows) || !(500..=5000).contains(&s.sample_interval)
            || !(10..=500).contains(&s.batch_ms) || s.webhook_port == 0 || s.socket_lookup_threshold > 256
            || !(60..=604800).contains(&s.state_ttl) || !(1..=16).contains(&s.workers)
            || !(128..=262144).contains(&s.queue_size) || !(16..=4096).contains(&s.max_http)
            || s.reconcile_interval > 3600 { bail!("invalid capacity, interval, TTL or port") }
        if !matches!(s.event_backend.as_str(), "unix"|"http") { bail!("invalid event_backend (unix or http)") }
        let name = s.unix_socket.strip_prefix('@').context("unix_socket must be an abstract socket (@name)")?;
        if name.is_empty() || name.len() > 107 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_'|b'-'|b'.')) { bail!("unix_socket must be @ followed by 1–107 ASCII letters, digits, dots, underscores or hyphens") }
        if !matches!(s.socket_backend.as_str(), "auto"|"netlink"|"ss") { bail!("invalid socket_backend") }
        if !matches!(s.network_backend.as_str(), "auto"|"netlink"|"tc") { bail!("invalid network_backend") }
        if !matches!(s.classifier_backend.as_str(), "auto"|"flower"|"ebpf") { bail!("invalid classifier_backend") }
        if !matches!(s.stats_backend.as_str(), "auto"|"netlink"|"tc") { bail!("invalid stats_backend") }
        if s.classifier_backend == "ebpf" && s.network_backend == "tc" { bail!("ebpf requires native networking") }
        let token = s.webhook_token.context("webhook_token missing; start shape to initialize")?;
        if token.len() < 24 || token.starts_with("REPLACE_")
            || !token.bytes().all(|b| (33..=126).contains(&b)) { bail!("set webhook_token (24+ printable ASCII characters without spaces)") }
        let tags: HashSet<String> = s.inbound_tags.iter().map(|t| t.trim().to_owned()).collect();
        if tags.is_empty() || tags.len() > 256 || tags.len() != s.inbound_tags.len()
            || tags.iter().any(|t| t.is_empty() || t.starts_with("REPLACE_") || t.len() > 128) {
            bail!("set exact, unique inbound_tags (1–256)")
        }
        Ok(Self { max, default, dry:s.dry_run, tags, interface:s.interface, token,
            port:s.webhook_port, event_backend:s.event_backend, unix_socket:s.unix_socket, max_flows:s.max_flows, sample:Duration::from_millis(s.sample_interval),
            batch_ms:s.batch_ms, profiles_file:PROFILES_FILE.into(), persist:s.persist_state,
            state_ttl:s.state_ttl, socket_lookup_threshold:s.socket_lookup_threshold, metrics:s.metrics,
            socket_backend:s.socket_backend, network_backend:s.network_backend, classifier_backend:s.classifier_backend,
            stats_backend:s.stats_backend, workers:s.workers, queue_size:s.queue_size, max_http:s.max_http,
            reconcile_interval:s.reconcile_interval, profile_write:s.profile_write })
    }
}
// Linux CSPRNG; no new dependencies and no token in logs.
fn random_hex() -> Result<String> {
    let mut bytes = [0u8; 32];
    fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(""))
}

fn initialize_at(path: &Path) -> Result<Config> {
    let old = match fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let mut value = if let Some(text) = &old {
        if text.len() > 262144 || !text.trim_start().starts_with('{') { bail!("invalid config object or size") }
        // Validate JSON types, unknown fields and duplicate settings before editing.
        let settings: Settings = serde_json::from_str(text).context("invalid config JSON")?;
        let missing = settings.webhook_token.as_deref().map_or(true, |s| s.trim().is_empty() || s == "REPLACE_WITH_RANDOM_TOKEN");
        if !missing { return Config::parse(text) }
        serde_json::from_str::<serde_json::Value>(text)?
    } else {
        serde_json::to_value(Settings::default())?
    };
    value["webhook_token"] = serde_json::Value::String(random_hex()?);
    let text = serde_json::to_string_pretty(&value)? + "\n";
    let config = Config::parse(&text)?; // Never replace an invalid existing config.
    let parent = path.parent().context("config parent missing")?;
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".config-{}.tmp", random_hex()?));
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)
        .context("config directory must be writable for initialization")?;
    let result = (|| -> Result<()> {
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        if let Some(previous) = &old {
            if fs::read_to_string(path)? != *previous { bail!("config changed during initialization; retry") }
            fs::rename(&tmp, path)?;
        } else {
            // Atomically publish without overwriting a file created concurrently.
            fs::hard_link(&tmp, path)?;
            fs::remove_file(&tmp)?;
        }
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() { let _ = fs::remove_file(&tmp); }
    result?;
    println!("config initialized; webhook token saved to {}", path.display());
    Ok(config)
}

#[derive(Deserialize,Default)]
#[serde(default,deny_unknown_fields)]
struct Override {
    speed_client:Option<u64>,speed_client_min:Option<u64>,shape:Option<f64>,ramp:Option<f64>,recovery:Option<f64>,threshold:Option<f64>,idle_pct:Option<f64>,average_window:Option<f64>,decay:Option<f64>,recovery_ramp:Option<f64>,mode:Option<ShapeMode>,congestion_threshold:Option<f64>,quota_mb:Option<u64>,
}
impl Override {
    fn apply(self,mut p:Policy,max:u64)->Result<Policy>{
        if let Some(v)=self.speed_client{p.peak=mbps(v)?}if let Some(v)=self.speed_client_min{p.min=mbps(v)?}
        if let Some(v)=self.shape{p.trigger=v}if let Some(v)=self.ramp{p.ramp=v}if let Some(v)=self.recovery{p.recovery=v}if let Some(v)=self.threshold{p.threshold=v/100.0}if let Some(v)=self.idle_pct{p.idle=v/100.0}if let Some(v)=self.average_window{p.average=v}if let Some(v)=self.decay{p.decay=v}if let Some(v)=self.recovery_ramp{p.recovery_ramp=v}if let Some(v)=self.mode{p.mode=v}if let Some(v)=self.congestion_threshold{p.congestion=v/100.0}if let Some(v)=self.quota_mb{p.quota_bytes=mb(v)?}p.validate(max)?;Ok(p)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileFile{#[serde(default)] inbounds:HashMap<String,Override>}
pub type Profiles=HashMap<String,Policy>;
pub fn parse_profiles(c:&Config,text:&str)->Result<Profiles>{
    let f:ProfileFile=serde_json::from_str(text).context("invalid profiles JSON")?;
    if f.inbounds.keys().any(|tag|!c.tags.contains(tag)){bail!("profile tag not in inbound_tags")}
    let mut out:Profiles=c.tags.iter().map(|t|(t.clone(),c.default.clone())).collect();
    for (tag,p) in f.inbounds{out.insert(tag.clone(),p.apply(c.default.clone(),c.max).with_context(||format!("profile {tag}"))?);}Ok(out)
}
pub fn load_profiles(c:&Config)->Result<(String,Profiles)>{let text=match fs::read_to_string(&c.profiles_file){Ok(s)=>s,Err(e) if e.kind()==std::io::ErrorKind::NotFound=>"{}".into(),Err(e)=>return Err(e.into())};if text.len()>262144{bail!("profiles file too large")};let profiles=parse_profiles(c,&text)?;Ok((text,profiles))}
/// Distribute guaranteed rates proportionally only if requested minima exceed the root.
pub fn reservations(minima:&[u64],max:u64)->Result<Vec<u64>>{let budget=max.saturating_sub(1);let n=minima.len() as u64;if n>budget{bail!("too many classes for root budget")};let sum:u64=minima.iter().sum();if sum<=budget{return Ok(minima.to_vec())}let extra=budget-n;let weights=sum-n;Ok(minima.iter().map(|&m|1+(((m-1) as u128*extra as u128)/weights as u128) as u64).collect())}
#[cfg(test)] pub fn test_policy()->Policy{Policy{peak:10000,min:2000,trigger:60.,ramp:60.,recovery:30.,threshold:0.7,idle:0.2,average:0.,decay:0.5,recovery_ramp:15.,mode:ShapeMode::Adaptive,congestion:0.8,quota_bytes:100_000_000}}
#[cfg(test)] mod tests{use super::*;#[test]fn proportional(){let r=reservations(&[2000,10000,5000],10000).unwrap();assert!(r.iter().sum::<u64>()<=9999);assert!(r[1]>r[2]&&r[2]>r[0]);assert_eq!(reservations(&[2000,5000],10000).unwrap(),vec![2000,5000]);}#[test]fn overrides(){let p:Override=serde_json::from_str(r#"{"speed_client":30,"speed_client_min":5,"mode":"fixed"}"#).unwrap();let p=p.apply(test_policy(),100000).unwrap();assert_eq!(p.peak,30000);assert!(!p.enabled());assert!(serde_json::from_str::<Override>(r#"{"typo":1}"#).is_err());}}

#[cfg(test)] mod profile_tests {
    use super::*;
    fn c()->Config {Config::parse(r#"{"webhook_token":"synthetic-unit-test-token-123","inbound_tags":["WS","FAST"],"average_window":0,"quota_mb":100,"persist_state":false,"max_flows":100}"#).unwrap()}
    #[test] fn exact_tag_and_inheritance(){let c=c();let p=parse_profiles(&c,r#"{"inbounds":{"FAST":{"speed_client":30,"mode":"fixed"}}}"#).unwrap();assert_eq!(p["WS"],c.default);assert_eq!(p["FAST"].peak,30000);assert_eq!(p["FAST"].min,c.default.min);assert_eq!(p["FAST"].mode,ShapeMode::Fixed);assert!(parse_profiles(&c,r#"{"inbounds":{"fast":{"speed_client":30}}}"#).is_err());assert!(parse_profiles(&c,r#"{"inbounds":{"FAST":{"speed_client":101}}}"#).is_err());}
    #[test] fn budgets(){assert!(reservations(&[1000,1000,1000],3).is_err());assert_eq!(reservations(&[1000,1000],3).unwrap(),vec![1,1]);}
}

#[cfg(test)]
mod settings_tests {
    use super::*;
    fn minimal() -> serde_json::Value { serde_json::json!({"webhook_token":"synthetic-unit-test-token-123","inbound_tags":["DEFAULT"]}) }
    #[test] fn defaults_and_types() {
        let c=Config::parse(&minimal().to_string()).unwrap();
        assert_eq!(c.max,100000); assert_eq!(c.default.peak,10000); assert_eq!(c.default.min,2000);
        assert_eq!(c.default.threshold,0.7); assert!(c.dry); assert_eq!(c.port,9876); assert_eq!(c.event_backend,"unix"); assert_eq!(c.unix_socket,"@shape");
        assert_eq!(c.workers,2); assert_eq!(c.queue_size,8192); assert_eq!(c.classifier_backend,"flower");
    }
    #[test] fn overrides_and_backends() {
        let mut v=minimal(); v["max_limit"]=200.into(); v["speed_client"]=30.into(); v["webhook_port"]=9988.into();
        v["event_backend"]="http".into(); v["unix_socket"]="@shape-test".into();
        v["dry_run"]=false.into(); v["network_backend"]="tc".into(); v["socket_backend"]="ss".into();
        v["stats_backend"]="tc".into(); v["workers"]=4.into(); v["profile_write"]=true.into();
        let c=Config::parse(&v.to_string()).unwrap(); assert_eq!(c.default.peak,30000); assert_eq!(c.port,9988); assert_eq!(c.event_backend,"http"); assert_eq!(c.unix_socket,"@shape-test");
        assert!(!c.dry && c.profile_write); assert_eq!(c.workers,4); assert_eq!(c.network_backend,"tc");
        assert_eq!(c.socket_backend,"ss"); assert_eq!(c.stats_backend,"tc");
    }
    #[test] fn rejects_invalid() {
        assert!(Config::parse("{}").is_err());
        assert!(Config::parse("[]").is_err());
        for (k,v) in [("webhook_token",serde_json::json!("REPLACE_WITH_RANDOM_TOKEN")),("inbound_tags",serde_json::json!([])),("inbound_tags",serde_json::json!(["DEFAULT","DEFAULT"])),("inbound_tags",serde_json::json!("DEFAULT")),("dry_run",serde_json::json!("false")),("workers",serde_json::json!(0)),("webhook_port",serde_json::json!(0)),("network_backend",serde_json::json!("unknown")),("typo",serde_json::json!(1)),("event_backend",serde_json::json!("auto")),("unix_socket",serde_json::json!("@@shape")),("unix_socket",serde_json::json!("@")),("unix_socket",serde_json::json!("/tmp/shape.sock")),("unix_socket",serde_json::json!("@shape:/api")),("unix_socket",serde_json::json!(format!("@{}","a".repeat(108))))] {
            let mut cfg=minimal(); cfg[k]=v; assert!(Config::parse(&cfg.to_string()).is_err(),"{k}");
        }
    }
}

#[cfg(test)]
mod initialization_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    struct Temp(std::path::PathBuf);
    impl Temp { fn new()->Self { let p=std::env::temp_dir().join(format!("shape-config-{}",random_hex().unwrap())); fs::create_dir(&p).unwrap(); Self(p) } }
    impl Drop for Temp { fn drop(&mut self){let _=fs::remove_dir_all(&self.0);} }
    #[test] fn creates_private_defaults_and_preserves_token(){
        let d=Temp::new(); let p=d.0.join("config.json");
        let c=initialize_at(&p).unwrap(); let original=fs::read_to_string(&p).unwrap();
        assert_eq!(c.token.len(),64); assert!(c.token.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(c.dry && c.tags.contains("DEFAULT"));
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777,0o600);
        assert_eq!(initialize_at(&p).unwrap().token,c.token);
        assert_eq!(fs::read_to_string(&p).unwrap(),original);
    }
    #[test] fn fills_only_missing_token(){
        let d=Temp::new(); let p=d.0.join("config.json");
        for input in [r#"{"speed_client":30,"inbound_tags":["REALITY"]}"#,r#"{"webhook_token":"","speed_client":30,"inbound_tags":["REALITY"]}"#,r#"{"webhook_token":null,"speed_client":30,"inbound_tags":["REALITY"]}"#,r#"{"webhook_token":"REPLACE_WITH_RANDOM_TOKEN","speed_client":30,"inbound_tags":["REALITY"]}"#] {
            fs::write(&p,input).unwrap(); let c=initialize_at(&p).unwrap();
            let mut expected:serde_json::Value=serde_json::from_str(input).unwrap(); expected["webhook_token"]=c.token.into();
            let actual:serde_json::Value=serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
            assert_eq!(actual,expected); assert_eq!(c.default.peak,30000);
        }
    }
    #[test] fn rejects_without_rewriting(){
        let d=Temp::new(); let p=d.0.join("config.json");
        for input in ["{",r#"{"webhook_token":"short"}"#,r#"{"speed_client":999}"#,r#"{"typo":true}"#,r#"{"webhook_token":1}"#,r#"{"webhook_token":null,"webhook_token":""}"#] {
            fs::write(&p,input).unwrap(); assert!(initialize_at(&p).is_err()); assert_eq!(fs::read_to_string(&p).unwrap(),input);
        }
    }
}
