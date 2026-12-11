use anyhow::{bail, Context, Result};
use serde::{Deserialize,Serialize};
use std::{collections::{HashMap, HashSet}, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
pub enum ShapeMode { Fixed, Adaptive, Congestion, Hybrid, Quota, FairUse }
#[derive(Clone, Debug, PartialEq,Serialize,Deserialize)]
pub struct Policy {
    pub peak:u64, pub min:u64, pub trigger:f64, pub ramp:f64, pub recovery:f64,
    pub threshold:f64, pub idle:f64, pub average:f64, pub decay:f64, pub recovery_ramp:f64,
    pub mode:ShapeMode, pub congestion:f64, pub quota_bytes:u64,
    #[serde(default="default_quota_window")] pub quota_window:f64,
    #[serde(default="default_quota_penalty")] pub quota_penalty:f64,
}
fn default_quota_window()->f64{30.}
fn default_quota_penalty()->f64{15.}
impl Policy {
    pub fn enabled(&self)->bool { self.min < self.peak && !matches!(self.mode,ShapeMode::Fixed|ShapeMode::FairUse) && (self.trigger>0.0 || self.mode==ShapeMode::Quota) }
    fn validate(&self,max:u64)->Result<()> {
        if self.mode!=ShapeMode::FairUse && !(1000<=self.min && self.min<=self.peak && self.peak<=max) {bail!("require 1 <= speed_client_min <= speed_client <= max_limit (Mbps)")}
        if !(0.0..=86400.0).contains(&self.trigger) || !(2.0..=86400.0).contains(&self.ramp) || !(2.0..=86400.0).contains(&self.recovery) || !(0.01..=1.0).contains(&self.threshold) || !(0.0..self.threshold).contains(&self.idle) || !(0.0..=120.0).contains(&self.average) || !(0.0..=10.0).contains(&self.decay) || !(0.0..=86400.0).contains(&self.recovery_ramp) || !(0.01..=1.0).contains(&self.congestion) || self.quota_bytes==0 || !(1.0..=86400.0).contains(&self.quota_window) || !(1.0..=86400.0).contains(&self.quota_penalty) {bail!("invalid shaping policy")}
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub exclusions:HashSet<String>, pub max:u64, pub default:Policy, pub dry:bool, pub tags:HashSet<String>, pub interface:String, pub token:String,
    pub port:u16, pub event_backend:String, pub unix_socket:String, pub max_flows:usize, pub sample:Duration, pub batch_ms:u64, 
    pub persist:bool, pub state_ttl:u64, pub socket_lookup_threshold:usize, pub metrics:bool,
    pub socket_backend:String, pub network_backend:String, pub classifier_backend:String, pub stats_backend:String,
    pub workers:usize, pub queue_size:usize, pub max_http:usize, pub reconcile_interval:u64,
}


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
    quota_window: u64,
    quota_penalty: u64,
    interface: String,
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
        quota_window: 30,
        quota_penalty: 15,
        interface: "auto".into(),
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
        persist_state: true,
        state_ttl: 86400,
        metrics: true,
    } }
}
fn mbps(n:u64)->Result<u64>{n.checked_mul(1000).context("speed overflow")}
fn mb(n:u64)->Result<u64>{n.checked_mul(1_000_000).context("quota overflow")}
impl Config {
    // Production tags are derived exclusively from the managed profile map.
    pub(crate) fn parse_managed(text: &str, tags: HashSet<String>) -> Result<Self> {
        if text.len() > 262144 { bail!("config file too large") }
        if !text.trim_start().starts_with('{') { bail!("config must be a JSON object") }
        let s: Settings = serde_json::from_str(text).context("invalid config JSON")?;
        let max = mbps(s.max_limit)?;
        let default = Policy { peak: mbps(s.speed_client)?, min: mbps(s.speed_client_min)?,
            trigger: s.shape, ramp: s.ramp, recovery: s.recovery, threshold: s.threshold/100.0,
            idle: s.idle_pct/100.0, average: s.average_window, decay: s.decay,
            recovery_ramp: s.recovery_ramp, mode: s.mode, congestion: s.congestion_threshold/100.0,
            quota_bytes: mb(s.quota_mb)?, quota_window:s.quota_window as f64, quota_penalty:s.quota_penalty as f64 };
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
        let token = s.webhook_token.context("webhook_token missing")?;
        if token.len() < 24 || token.starts_with("REPLACE_")
            || !token.bytes().all(|b| (33..=126).contains(&b)) { bail!("set webhook_token (24+ printable ASCII characters without spaces)") }
        if tags.len() > 256 || tags.iter().any(|t| t.trim()!=t || t.is_empty() || t.len()>128 || t.chars().any(char::is_control)) { bail!("invalid profile inbound tag") }
        if s.interface!="auto" && (s.interface.is_empty() || s.interface.split(',').any(|v| {let v=v.trim(); v.is_empty() || v.len()>15 || !v.bytes().all(|b|b.is_ascii_alphanumeric()||b"_.:-".contains(&b))})) {bail!("invalid interface")}
        Ok(Self { exclusions:HashSet::new(), max, default, dry:s.dry_run, tags, interface:s.interface, token,
            port:s.webhook_port, event_backend:s.event_backend, unix_socket:s.unix_socket, max_flows:s.max_flows, sample:Duration::from_millis(s.sample_interval),
            batch_ms:s.batch_ms, persist:s.persist_state,
            state_ttl:s.state_ttl, socket_lookup_threshold:s.socket_lookup_threshold, metrics:s.metrics,
            socket_backend:s.socket_backend, network_backend:s.network_backend, classifier_backend:s.classifier_backend,
            stats_backend:s.stats_backend, workers:s.workers, queue_size:s.queue_size, max_http:s.max_http,
            reconcile_interval:s.reconcile_interval })
    }
}
#[cfg(test)]
impl Config {
    pub(crate) fn parse(text:&str)->Result<Self>{Self::parse_managed(text,HashSet::from(["DEFAULT".into()]))}
}

#[derive(Deserialize,Default)]
#[serde(default,deny_unknown_fields)]
struct Override {
    speed_client:Option<u64>,speed_client_min:Option<u64>,shape:Option<f64>,ramp:Option<f64>,recovery:Option<f64>,threshold:Option<f64>,idle_pct:Option<f64>,average_window:Option<f64>,decay:Option<f64>,recovery_ramp:Option<f64>,mode:Option<ShapeMode>,congestion_threshold:Option<f64>,quota_mb:Option<u64>,quota_window:Option<u64>,quota_penalty:Option<u64>,
}
impl Override {
    fn apply(self,mut p:Policy,max:u64)->Result<Policy>{
        if let Some(v)=self.speed_client{p.peak=mbps(v)?}if let Some(v)=self.speed_client_min{p.min=mbps(v)?}
        if let Some(v)=self.shape{p.trigger=v}if let Some(v)=self.ramp{p.ramp=v}if let Some(v)=self.recovery{p.recovery=v}if let Some(v)=self.threshold{p.threshold=v/100.0}if let Some(v)=self.idle_pct{p.idle=v/100.0}if let Some(v)=self.average_window{p.average=v}if let Some(v)=self.decay{p.decay=v}if let Some(v)=self.recovery_ramp{p.recovery_ramp=v}if let Some(v)=self.mode{p.mode=v}if let Some(v)=self.congestion_threshold{p.congestion=v/100.0}if let Some(v)=self.quota_mb{p.quota_bytes=mb(v)?}if let Some(v)=self.quota_window{p.quota_window=v as f64}if let Some(v)=self.quota_penalty{p.quota_penalty=v as f64}p.validate(max)?;Ok(p)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileFile{#[serde(default)] inbounds:HashMap<String,Override>}
pub type Profiles=HashMap<String,Policy>;
pub fn parse_profiles(c:&Config,text:&str)->Result<Profiles>{
    let f:ProfileFile=serde_json::from_str(text).context("invalid profiles JSON")?;
    if f.inbounds.keys().any(|tag|!c.tags.contains(tag)){bail!("profile tag not managed")}
    let mut out:Profiles=c.tags.iter().map(|t|(t.clone(),c.default.clone())).collect();
    for (tag,p) in f.inbounds{out.insert(tag.clone(),p.apply(c.default.clone(),c.max).with_context(||format!("profile {tag}"))?);}for p in out.values_mut(){if p.mode==ShapeMode::FairUse{p.peak=c.max;p.min=1;}}Ok(out)
}
/// Equal work-conserving HTB rates for fair-use users, with other policies retaining
/// their requested reservations when possible. All classes keep their own ceil.
pub fn shared_reservations(policies:&[&Policy],max:u64)->Result<Vec<u64>>{
    let fair=policies.iter().filter(|p|p.mode==ShapeMode::FairUse).count() as u64;
    if fair==0{return reservations(&policies.iter().map(|p|p.min).collect::<Vec<_>>(),max)}
    let reserved:u64=policies.iter().filter(|p|p.mode!=ShapeMode::FairUse).map(|p|p.min).sum();
    let share=(max.saturating_sub(1).saturating_sub(reserved)/fair).max(1);
    let minima:Vec<_>=policies.iter().map(|p|if p.mode==ShapeMode::FairUse{share}else{p.min}).collect();
    reservations(&minima,max)
}
/// Distribute guaranteed rates proportionally only if requested minima exceed the root.
pub fn reservations(minima:&[u64],max:u64)->Result<Vec<u64>>{let budget=max.saturating_sub(1);let n=minima.len() as u64;if n>budget{bail!("too many classes for root budget")};let sum:u64=minima.iter().sum();if sum<=budget{return Ok(minima.to_vec())}let extra=budget-n;let weights=sum-n;Ok(minima.iter().map(|&m|1+(((m-1) as u128*extra as u128)/weights as u128) as u64).collect())}
#[cfg(test)] pub fn test_policy()->Policy{Policy{peak:10000,min:2000,trigger:60.,ramp:60.,recovery:30.,threshold:0.7,idle:0.2,average:0.,decay:0.5,recovery_ramp:15.,mode:ShapeMode::Adaptive,congestion:0.8,quota_bytes:100_000_000,quota_window:30.,quota_penalty:15.}}
#[cfg(test)] mod tests{use super::*;#[test]fn proportional(){let r=reservations(&[2000,10000,5000],10000).unwrap();assert!(r.iter().sum::<u64>()<=9999);assert!(r[1]>r[2]&&r[2]>r[0]);assert_eq!(reservations(&[2000,5000],10000).unwrap(),vec![2000,5000]);}#[test]fn overrides(){let p:Override=serde_json::from_str(r#"{"speed_client":30,"speed_client_min":5,"mode":"fixed"}"#).unwrap();let p=p.apply(test_policy(),100000).unwrap();assert_eq!(p.peak,30000);assert!(!p.enabled());assert!(serde_json::from_str::<Override>(r#"{"typo":1}"#).is_err());}}

#[cfg(test)] mod profile_tests {
    use super::*;
    fn c()->Config {Config::parse_managed(r#"{"webhook_token":"synthetic-unit-test-token-123","average_window":0,"quota_mb":100,"persist_state":false,"max_flows":100}"#,HashSet::from(["WS".into(),"FAST".into()])).unwrap()}
    #[test] fn exact_tag_and_inheritance(){let c=c();let p=parse_profiles(&c,r#"{"inbounds":{"FAST":{"speed_client":30,"mode":"fixed"}}}"#).unwrap();assert_eq!(p["WS"],c.default);assert_eq!(p["FAST"].peak,30000);assert_eq!(p["FAST"].min,c.default.min);assert_eq!(p["FAST"].mode,ShapeMode::Fixed);assert!(parse_profiles(&c,r#"{"inbounds":{"fast":{"speed_client":30}}}"#).is_err());assert!(parse_profiles(&c,r#"{"inbounds":{"FAST":{"speed_client":101}}}"#).is_err());}
    #[test] fn budgets(){assert!(reservations(&[1000,1000,1000],3).is_err());assert_eq!(reservations(&[1000,1000],3).unwrap(),vec![1,1]);}
}

#[cfg(test)]
mod settings_tests {
    use super::*;
    fn minimal() -> serde_json::Value { serde_json::json!({"webhook_token":"synthetic-unit-test-token-123"}) }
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
        v["stats_backend"]="tc".into(); v["workers"]=4.into();
        let c=Config::parse(&v.to_string()).unwrap(); assert_eq!(c.default.peak,30000); assert_eq!(c.port,9988); assert_eq!(c.event_backend,"http"); assert_eq!(c.unix_socket,"@shape-test");
        assert!(!c.dry); assert_eq!(c.workers,4); assert_eq!(c.network_backend,"tc");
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


#[cfg(test)]mod fair_quota_tests{
    use super::*;
    fn fair()->Policy{let mut p=test_policy();p.mode=ShapeMode::FairUse;p.peak=100000;p.min=1;p}
    #[test]fn fair_equal_shares(){let p=fair();assert_eq!(shared_reservations(&[&p],100000).unwrap(),vec![99999]);assert_eq!(shared_reservations(&[&p,&p],100000).unwrap(),vec![49999,49999]);assert_eq!(shared_reservations(&[&p,&p,&p,&p],100000).unwrap(),vec![24999;4]);}
    #[test]fn mixed_modes_reserve_existing_minima(){let f=fair();let p=test_policy();assert_eq!(shared_reservations(&[&p,&f,&f],100000).unwrap(),vec![2000,48999,48999]);let mut p=test_policy();p.min=99999;let r=shared_reservations(&[&p,&f,&f],100000).unwrap();assert_eq!(r[1],r[2]);assert!(r.iter().sum::<u64>()<=99999);}
    #[test]fn fair_policy_uses_root_not_hidden_speeds(){let c=Config::parse_managed(r#"{"webhook_token":"synthetic-unit-test-token-123","max_limit":5,"mode":"fair_use"}"#,HashSet::from(["WS".into()])).unwrap();let p=parse_profiles(&c,r#"{"inbounds":{"WS":{}}}"#).unwrap();assert_eq!(p["WS"].peak,5000);assert_eq!(p["WS"].min,1);assert!(!p["WS"].enabled());}
    #[test]fn quota_defaults_and_profile_override(){let c=Config::parse(r#"{"webhook_token":"synthetic-unit-test-token-123","mode":"quota"}"#).unwrap();assert_eq!(c.default.quota_window,30.);assert_eq!(c.default.quota_penalty,15.);let p=parse_profiles(&c,r#"{"inbounds":{"DEFAULT":{"quota_window":20,"quota_penalty":5}}}"#).unwrap();assert_eq!(p["DEFAULT"].quota_window,20.);assert_eq!(p["DEFAULT"].quota_penalty,5.);assert!(parse_profiles(&c,r#"{"inbounds":{"DEFAULT":{"quota_window":0}}}"#).is_err());}
}
