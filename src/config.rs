use anyhow::{bail, Context, Result};
use serde::{Deserialize,Serialize};
use std::{collections::{HashMap, HashSet}, env, fs, time::Duration};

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
    pub port:u16, pub max_flows:usize, pub sample:Duration, pub batch_ms:u64, pub profiles_file:String,
    pub persist:bool, pub state_ttl:u64, pub socket_lookup_threshold:usize, pub metrics:bool,
}
fn get(k:&str,d:&str)->String{env::var(k).unwrap_or_else(|_|d.into())}
fn num(k:&str,d:&str)->Result<u64>{get(k,d).parse().with_context(||format!("invalid {k}"))}
fn float(k:&str,d:&str)->Result<f64>{get(k,d).parse().with_context(||format!("invalid {k}"))}
fn boolean(k:&str,d:&str)->Result<bool>{match get(k,d).as_str(){"true"=>Ok(true),"false"=>Ok(false),_=>bail!("{k} must be true or false")}}
fn mbps(n:u64)->Result<u64>{n.checked_mul(1000).context("speed overflow")}
fn mb(n:u64)->Result<u64>{n.checked_mul(1_000_000).context("quota overflow")}
impl Config {
    pub fn load()->Result<Self>{
        let max=mbps(num("max_limit","100")?)?;
        let default=Policy{peak:mbps(num("speed_client","10")?)?,min:mbps(num("speed_client_min","2")?)?,trigger:float("speed_client_shape","60")?,ramp:float("speed_client_shape_ramp","60")?,recovery:float("speed_client_shape_recovery","30")?,threshold:float("speed_client_shape_threshold","70")?/100.0,idle:float("speed_client_shape_idle_pct","20")?/100.0,average:float("shape_average_window","10")?,decay:float("shape_decay","0.5")?,recovery_ramp:float("shape_recovery_ramp","15")?,mode:serde_json::from_value(serde_json::Value::String(get("shape_mode","adaptive"))).context("invalid shape_mode")?,congestion:float("shape_congestion_threshold","80")?/100.0,quota_bytes:mb(num("shape_quota_mb","1000")?)?};
        if max>100_000_000 {bail!("max_limit > 100000 Mbps")};default.validate(max)?;
        let max_flows=num("max_flows","65536")?;let sample=num("sample_interval","2000")?;let batch_ms=num("batch_ms","100")?;let port=num("webhook_port","9876")?;let lookup=num("socket_lookup_threshold","16")?;let state_ttl=num("state_ttl","86400")?;
        if !(1..=262144).contains(&max_flows)||!(500..=5000).contains(&sample)||!(10..=500).contains(&batch_ms)||!(1..=65535).contains(&port)||lookup>256||!(60..=604800).contains(&state_ttl){bail!("invalid capacity, interval, TTL or port")}
        let token=get("webhook_token","");if token.len()<24||token.starts_with("REPLACE_")||token.contains('\r')||token.contains('\n'){bail!("set SHAPE_TOKEN (24+ chars)")}
        let tags:HashSet<String>=get("inbound_tags","WEBSOCKET").split(',').map(str::trim).filter(|s|!s.is_empty()).map(str::to_owned).collect();
        if tags.is_empty()||tags.len()>256||tags.iter().any(|t|t.starts_with("REPLACE_")||t.len()>128){bail!("set exact TCP inbound tags (max 256)")}
        Ok(Self{max,default,dry:boolean("dry_run","true")?,tags,interface:get("interface","auto"),token,port:port as u16,max_flows:max_flows as usize,sample:Duration::from_millis(sample),batch_ms,profiles_file:get("profiles_file","/config/profiles.json"),persist:boolean("persist_state","true")?,state_ttl,socket_lookup_threshold:lookup as usize,metrics:boolean("metrics","true")?})
    }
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
    if f.inbounds.keys().any(|tag|!c.tags.contains(tag)){bail!("profile tag not in SHAPE_INBOUND_TAGS")}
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
    fn c()->Config {Config{max:100000,default:test_policy(),dry:true,tags:["WS".to_owned(),"FAST".to_owned()].into_iter().collect(),interface:"auto".into(),token:"test".into(),port:9876,max_flows:100,sample:Duration::from_secs(2),batch_ms:100,profiles_file:"/not-used".into(),persist:false,state_ttl:86400,socket_lookup_threshold:16,metrics:true}}
    #[test] fn exact_tag_and_inheritance(){let c=c();let p=parse_profiles(&c,r#"{"inbounds":{"FAST":{"speed_client":30,"mode":"fixed"}}}"#).unwrap();assert_eq!(p["WS"],c.default);assert_eq!(p["FAST"].peak,30000);assert_eq!(p["FAST"].min,c.default.min);assert_eq!(p["FAST"].mode,ShapeMode::Fixed);assert!(parse_profiles(&c,r#"{"inbounds":{"fast":{"speed_client":30}}}"#).is_err());assert!(parse_profiles(&c,r#"{"inbounds":{"FAST":{"speed_client":101}}}"#).is_err());}
    #[test] fn budgets(){assert!(reservations(&[1000,1000,1000],3).is_err());assert_eq!(reservations(&[1000,1000],3).unwrap(),vec![1,1]);}
}
