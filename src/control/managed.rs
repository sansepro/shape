//! Authenticated outbound control plane. Network work never runs on this runtime.
use anyhow::{bail,Context,Result};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::{fs,io::{Read,Write},os::unix::fs::{OpenOptionsExt,PermissionsExt},path::Path,process::Command,sync::{Arc,atomic::{AtomicBool,Ordering},mpsc::SyncSender},time::{Duration,Instant}};
use crate::{config::{self,Config,Profiles},metrics::Metrics};
use tonic::transport::{Certificate,ClientTlsConfig,Endpoint};
use tokio_stream::wrappers::ReceiverStream;
pub mod wire { tonic::include_proto!("shape.v1"); }
use wire::{control_client::ControlClient,AgentMessage};
const CACHE:&str="/data/configuration.json";
const ID:&str="/data/identity.json";
const KEY:&str="/data/agent.key";
const CSR:&str="/data/agent.csr";
const LIMIT:usize=1024*1024;
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {pub revision:u64,pub settings:Value,pub profiles:Value,pub exclusions:Vec<String>}
#[derive(Serialize,Deserialize)]
struct Cached {controller:String,snapshot:Snapshot}
impl Snapshot {
    pub fn validate(&self)->Result<(Config,Profiles,String)> {
        if self.revision==0 || self.revision>9_007_199_254_740_991 {bail!("invalid configuration revision")}
        let settings=self.settings.as_object().context("settings must be an object")?;
        if settings.contains_key("profile_write")||settings.contains_key("inbound_tags"){bail!("unsupported managed setting")}
        let entries=self.profiles.as_object().context("profiles must be an object")?;
        let mut c=Config::parse_managed(&self.settings.to_string(),entries.keys().cloned().collect())?;
        if self.exclusions.len()>10000 || self.exclusions.iter().any(|v|v.is_empty()||v.len()>256||v.trim()!=v||v.chars().any(char::is_control)){bail!("invalid email exclusions")}
        c.exclusions=self.exclusions.iter().cloned().collect();
        let text=json!({"inbounds":self.profiles}).to_string();
        if text.len()>262144{bail!("profiles too large")}
        let profiles=config::parse_profiles(&c,&text)?;
        Ok((c,profiles,text))
    }
    pub fn save(&self,url:&str)->Result<()> {atomic(CACHE,&serde_json::to_vec(&Cached{controller:url.into(),snapshot:self.clone()})?)}
}
pub fn controller_url()->Result<String>{let raw=std::env::var("SHAPE_CONTROLLER_URL").context("SHAPE_CONTROLLER_URL is required")?;https_url(&raw)}
fn https_url(raw:&str)->Result<String>{let u=reqwest::Url::parse(raw)?;if u.scheme()!="https"||u.host_str().is_none()||!u.username().is_empty()||u.password().is_some()||u.path()!="/"||u.query().is_some()||u.fragment().is_some(){bail!("controller URL must be an HTTPS origin")};Ok(u.as_str().trim_end_matches('/').to_owned())}
pub fn cached(url:&str)->Result<Option<Snapshot>>{let data=match fs::read(CACHE){Ok(v)=>v,Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),Err(e)=>return Err(e.into())};if data.len()>LIMIT{bail!("cached configuration too large")};let v:Cached=serde_json::from_slice(&data)?;if v.controller!=url{bail!("cached configuration belongs to another controller; use a separate data directory")};v.snapshot.validate()?;Ok(Some(v.snapshot))}
fn atomic(path:&str,bytes:&[u8])->Result<()> {let mut random=[0u8;16];fs::File::open("/dev/urandom")?.read_exact(&mut random)?;let suffix=random.iter().map(|b|format!("{b:02x}")).collect::<String>();let tmp=format!("{path}.{suffix}.tmp");let res=(||->Result<()>{let mut f=fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(&tmp)?;f.write_all(bytes)?;f.sync_all()?;fs::rename(&tmp,path)?;if let Err(e)=fs::File::open("/data").and_then(|d|d.sync_all()){eprintln!("data directory sync: {e}");}Ok(())})();if res.is_err(){let _=fs::remove_file(tmp);}res}
#[derive(Serialize,Deserialize)]
struct AgentIdentity {controller:String,node_id:String,certificate:String,grpc_url:String,grpc_ca:String}
fn openssl(args:&[&str])->Result<Vec<u8>> {let o=Command::new("openssl").args(args).output()?;if !o.status.success(){bail!("openssl operation failed")};Ok(o.stdout)}
fn roots()->Result<Vec<u8>>{let path=std::env::var("SHAPE_CONTROLLER_CA").unwrap_or_else(|_|"/etc/ssl/certs/ca-certificates.crt".into());Ok(fs::read(path)?)}
async fn identity(url:&str)->Result<AgentIdentity>{
    if Path::new(ID).exists(){let v:AgentIdentity=serde_json::from_slice(&fs::read(ID)?).context("invalid identity; re-enroll if created before Controller CA support")?;if v.controller!=url{bail!("identity belongs to another controller")};https_url(&v.grpc_url)?;return Ok(v)}
    let token=std::env::var("SHAPE_REGISTRATION_TOKEN").context("registration token required until enrolled")?;
    if !Path::new(KEY).exists(){let key=openssl(&["genpkey","-algorithm","EC","-pkeyopt","ec_paramgen_curve:P-256"])?;atomic(KEY,&key)?;}
    fs::set_permissions(KEY,fs::Permissions::from_mode(0o600))?;
    if !Path::new(CSR).exists(){let csr=openssl(&["req","-new","-key",KEY,"-subj","/CN=shape-agent"])?;atomic(CSR,&csr)?;}
    let mut client=reqwest::Client::builder().https_only(true).redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(15));
    if std::env::var_os("SHAPE_CONTROLLER_CA").is_some(){client=client.add_root_certificate(reqwest::Certificate::from_pem(&roots()?)?);}
    let response=client.build()?.post(format!("{url}/api/enroll")).json(&json!({"token":token,"csr":fs::read_to_string(CSR)?})).send().await?.error_for_status()?;
    if response.content_length().is_some_and(|n|n>65536){bail!("registration response too large")};
    let mut response=response;let mut body=Vec::new();while let Some(chunk)=response.chunk().await?{if body.len()+chunk.len()>65536{bail!("registration response too large")};body.extend_from_slice(&chunk);}
    #[derive(Deserialize)]struct Enrollment{node_id:String,certificate:String,grpc_url:String,grpc_ca:String}
    let r:Enrollment=serde_json::from_slice(&body)?;let v=AgentIdentity{controller:url.into(),node_id:r.node_id,certificate:r.certificate,grpc_url:https_url(&r.grpc_url)?,grpc_ca:r.grpc_ca};
    atomic(ID,&serde_json::to_vec(&v)?)?;let _=fs::remove_file(CSR);Ok(v)
}
pub struct Update {pub snapshot:Snapshot,pub result:tokio::sync::oneshot::Sender<Result<(),String>>}
pub fn summary(v:&Value)->wire::Summary{wire::Summary{event_backend:v["event_backend"].as_str().unwrap_or("").to_owned(),unix_socket:v["unix_socket"].as_str().unwrap_or("").to_owned(),network_backend:v["network_backend"].as_str().unwrap_or("").to_owned(),classifier_backend:v["classifier_backend"].as_str().unwrap_or("").to_owned(),healthy:v["healthy"].as_bool().unwrap_or(false),profiles_valid:v["profiles_valid"].as_bool().unwrap_or(false),dry_run:v["dry_run"].as_bool().unwrap_or(false),process_cpu_pct:v["process_cpu_pct"].as_f64().unwrap_or(0.),load_up_pct:v["load_up_pct"].as_f64().unwrap_or(0.),load_down_pct:v["load_down_pct"].as_f64().unwrap_or(0.),classification_ms_avg:v["classification_ms_avg"].as_f64().unwrap_or(0.),process_rss_bytes:v["process_rss_bytes"].as_u64().unwrap_or(0),uptime_seconds:v["uptime_seconds"].as_u64().unwrap_or(0),reconciles:v["reconciles"].as_u64().unwrap_or(0),repair_errors:v["repair_errors"].as_u64().unwrap_or(0),closed_events:v["closed_events"].as_u64().unwrap_or(0),http_busy:v["http_busy"].as_u64().unwrap_or(0),revision:v["revision"].as_u64().unwrap_or(0),excluded_emails:v["excluded_emails"].as_u64().unwrap_or(0),users:v["users"].as_u64().unwrap_or(0),unique_accounts:v["unique_accounts"].as_u64().unwrap_or(0),flows:v["flows"].as_u64().unwrap_or(0),mapped:v["mapped"].as_u64().unwrap_or(0),skipped:v["skipped"].as_u64().unwrap_or(0),duplicates:v["duplicates"].as_u64().unwrap_or(0),queue_depth:v["queue_depth"].as_u64().unwrap_or(0),queue_dropped:v["queue_dropped"].as_u64().unwrap_or(0),max_kbit:v["max_kbit"].as_u64().unwrap_or(0),limited_up:v["limited_up"].as_u64().unwrap_or(0),limited_down:v["limited_down"].as_u64().unwrap_or(0),ramp_up:v["ramp_up"].as_u64().unwrap_or(0),ramp_down:v["ramp_down"].as_u64().unwrap_or(0),normal_up:v["normal_up"].as_u64().unwrap_or(0),normal_down:v["normal_down"].as_u64().unwrap_or(0),recovery_up:v["recovery_up"].as_u64().unwrap_or(0),recovery_down:v["recovery_down"].as_u64().unwrap_or(0),snapshot_errors:v["snapshot_errors"].as_u64().unwrap_or(0),stats_errors:v["stats_errors"].as_u64().unwrap_or(0),counter_missing:v["counter_missing"].as_u64().unwrap_or(0),tc_errors:v["tc_errors"].as_u64().unwrap_or(0),reload_errors:v["reload_errors"].as_u64().unwrap_or(0),state_errors:v["state_errors"].as_u64().unwrap_or(0),..Default::default()}}
pub fn direction(s:&crate::adaptive::Shape)->wire::Direction{wire::Direction{ceil:s.ceil,mode:format!("{:?}",s.mode),measured:s.measured.round(),average:s.average.round(),hot:(s.hot*10.).round()/10.}}
fn direction_patch(old:&wire::Direction,new:&wire::Direction)->Option<wire::DirectionPatch>{let mut p=wire::DirectionPatch::default();if old.ceil!=new.ceil{p.mask|=1;p.ceil=new.ceil}if old.mode!=new.mode{p.mask|=2;p.mode=new.mode.clone()}if old.measured!=new.measured{p.mask|=4;p.measured=new.measured}if old.average!=new.average{p.mask|=8;p.average=new.average}if old.hot!=new.hot{p.mask|=16;p.hot=new.hot}if p.mask==0{None}else{Some(p)}}
fn account_patch(old:&wire::AccountRow,new:&wire::AccountRow)->Option<wire::AccountPatch>{let mut p=wire::AccountPatch{email:new.email.clone(),inbound:new.inbound.clone(),..Default::default()};if old.class!=new.class{p.mask|=1;p.class=new.class.clone()}if old.rate_kbit!=new.rate_kbit{p.mask|=2;p.rate_kbit=new.rate_kbit}p.up=direction_patch(old.up.as_ref()?,new.up.as_ref()?);p.down=direction_patch(old.down.as_ref()?,new.down.as_ref()?);Some(p)}
#[derive(Default)]struct Delta{subscription:u64,sequence:u64,rows:std::collections::HashMap<(String,String),wire::AccountRow>}
impl Delta{fn set(&mut self,subscription:u64){if self.subscription!=subscription{*self=Self{subscription,..Default::default()}}}fn update(&mut self,rows:&[wire::AccountRow],total:u64)->Option<wire::AccountDelta>{if self.subscription==0{return None}let full=self.sequence==0;let mut next=std::collections::HashMap::new();let mut upsert=Vec::new();let mut patches=Vec::new();for r in rows{let key=(r.inbound.clone(),r.email.clone());match self.rows.get(&key){Some(old) if !full=>{if old!=r{if let Some(p)=account_patch(old,r){patches.push(p)}else{upsert.push(r.clone())}}},_=>upsert.push(r.clone())}next.insert(key,r.clone());}let removed=self.rows.keys().filter(|k|!next.contains_key(*k)).map(|(inbound,email)|wire::AccountKey{inbound:inbound.clone(),email:email.clone()}).collect();self.rows=next;self.sequence+=1;Some(wire::AccountDelta{subscription:self.subscription,sequence:self.sequence,full,total,truncated:total>rows.len() as u64,upsert,removed,patches})}}
async fn send(tx:&tokio::sync::mpsc::Sender<AgentMessage>,msg:AgentMessage)->Result<()>{tokio::time::timeout(Duration::from_secs(10),tx.send(msg)).await??;Ok(())}
async fn session(url:&str,m:&Arc<Metrics>,stop:&AtomicBool,updates:&SyncSender<Update>)->Result<()> {
    let id=identity(url).await?;
    let tls=ClientTlsConfig::new().ca_certificate(Certificate::from_pem(roots()?));
    let endpoint=Endpoint::from_shared(url.to_owned())?.connect_timeout(Duration::from_secs(10)).http2_keep_alive_interval(Duration::from_secs(20)).keep_alive_timeout(Duration::from_secs(10)).tls_config(tls)?;
    let channel=endpoint.connect().await?;
    let mut client=ControlClient::new(channel).max_decoding_message_size(2*1024*1024).max_encoding_message_size(8*1024*1024);
    let (tx,rx)=tokio::sync::mpsc::channel(4);
    send(&tx,AgentMessage{node_id:id.node_id.clone(),protocol_version:3,..Default::default()}).await?;
    let mut stream=tokio::time::timeout(Duration::from_secs(15),client.connect(ReceiverStream::new(rx))).await??.into_inner();
    let challenge=tokio::time::timeout(Duration::from_secs(10),stream.message()).await??.context("missing agent challenge")?;
    if challenge.protocol_version!=3||challenge.challenge.len()!=32{bail!("invalid agent challenge")}
    let mut child=Command::new("openssl").args(["dgst","-sha256","-sign",KEY]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn()?;
    {let mut input=child.stdin.take().context("missing signer stdin")?;input.write_all(b"shape.v1.Control/Connect\0")?;input.write_all(id.node_id.as_bytes())?;input.write_all(&[0])?;input.write_all(&challenge.challenge)?;}
    let proof=child.wait_with_output()?;if !proof.status.success(){bail!("agent proof failed")}
    send(&tx,AgentMessage{node_id:id.node_id,proof:proof.stdout,protocol_version:3,..Default::default()}).await?;
    let ack=tokio::time::timeout(Duration::from_secs(10),stream.message()).await??.context("missing agent authentication")?;
    if ack.protocol_version!=3||!ack.authenticated{bail!("agent authentication rejected")}
    send(&tx,AgentMessage{applied_revision:m.revision.load(Ordering::Acquire),protocol_version:3,..Default::default()}).await?;
    let mut tick=tokio::time::interval(Duration::from_secs(2));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut initial_tick=tokio::time::interval(Duration::from_millis(100));
    initial_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last=Instant::now();let mut delta=Delta::default();let mut count=0u64;let mut request_generation=0u64;
    // Configuration application must not block subscription changes or telemetry.
    let mut pending:Option<(u64,tokio::sync::oneshot::Receiver<Result<(),String>>,tokio::time::Instant)>=None;
    while !stop.load(Ordering::Relaxed){tokio::select!{
        _=tick.tick()=>{
            if last.elapsed()>Duration::from_secs(45){bail!("controller heartbeat timeout")};
            let (summary,inbounds,rows)={let r=m.report.lock().unwrap();let summary=r.summary.clone();let inbounds=if count%3==0{Some(wire::Inbounds{rows:r.inbounds.clone()})}else{None};let rows=if delta.subscription!=0&&r.accounts_ready&&r.account_request==request_generation&&r.at.elapsed()<Duration::from_secs(10){Some(r.accounts.clone())}else{None};(summary,inbounds,rows)};
            let accounts=rows.as_ref().and_then(|rows|delta.update(rows,summary.as_ref().map(|s|s.users).unwrap_or(0)));count=count.wrapping_add(1);
            send(&tx,AgentMessage{applied_revision:m.revision.load(Ordering::Acquire),summary,inbounds,accounts,protocol_version:3,..Default::default()}).await?;
        },
        _=initial_tick.tick(),if delta.subscription!=0&&delta.sequence==0=>{
            let snapshot={let r=m.report.lock().unwrap();if r.accounts_ready&&r.account_request==request_generation&&r.at.elapsed()<Duration::from_secs(10){Some((r.accounts.clone(),r.summary.as_ref().map(|s|s.users).unwrap_or(0)))}else{None}};
            if let Some((rows,total))=snapshot{let accounts=delta.update(&rows,total);send(&tx,AgentMessage{applied_revision:m.revision.load(Ordering::Acquire),accounts,protocol_version:3,..Default::default()}).await?;}
        },
        result=async{match pending.as_mut(){Some((_,rx,deadline))=>tokio::time::timeout_at(*deadline,rx).await,None=>std::future::pending().await}}=>{
            let (revision,_,_)=pending.take().expect("pending configuration");
            let outcome=match result{Ok(Ok(v))=>v,_=>bail!("configuration application timed out")};
            let (success,error)=match outcome{Ok(())=>(true,String::new()),Err(e)=>(false,e)};
            send(&tx,AgentMessage{applied_revision:m.revision.load(Ordering::Acquire),result_revision:revision,success,error:error.chars().take(1024).collect(),protocol_version:3,..Default::default()}).await?;
        },
        next=stream.message()=>{
            let msg=next?.context("controller disconnected")?;last=Instant::now();if msg.protocol_version!=3{bail!("controller protocol version mismatch")};
            if delta.subscription!=msg.subscription{delta.set(msg.subscription);m.remote_accounts.store(msg.subscription,Ordering::Relaxed);request_generation=m.account_request.fetch_add(1,Ordering::AcqRel).wrapping_add(1);}
            if msg.revision==0{continue}
            let current=m.revision.load(Ordering::Acquire);
            let outcome=if msg.revision==current {Ok(())}else if msg.revision<current{Err("stale configuration revision".into())}else if pending.is_some(){Err("configuration worker busy".into())}else if msg.configuration_json.len()>LIMIT{Err("configuration too large".into())}else{match serde_json::from_slice::<Snapshot>(&msg.configuration_json){Ok(s) if s.revision==msg.revision=>{let (a,b)=tokio::sync::oneshot::channel();match updates.try_send(Update{snapshot:s,result:a}){Ok(())=>{pending=Some((msg.revision,b,tokio::time::Instant::now()+Duration::from_secs(180)));continue},Err(_)=>Err("configuration worker busy".into())}},_=>Err("invalid configuration envelope".into())}};
            let (success,error)=match outcome{Ok(())=>(true,String::new()),Err(e)=>(false,e)};
            send(&tx,AgentMessage{applied_revision:m.revision.load(Ordering::Acquire),result_revision:msg.revision,success,error:error.chars().take(1024).collect(),protocol_version:3,..Default::default()}).await?;
        }
    }}Ok(())
}

pub fn start(url:String,m:Arc<Metrics>,stop:Arc<AtomicBool>,updates:SyncSender<Update>){std::thread::spawn(move||{let rt=match tokio::runtime::Builder::new_current_thread().enable_all().build(){Ok(rt)=>rt,Err(e)=>{eprintln!("control runtime: {e}");return}};rt.block_on(async move{let mut wait=1u64;while !stop.load(Ordering::Relaxed){let began=Instant::now();if let Err(e)=session(&url,&m,&stop,&updates).await{eprintln!("controller connection: {e}");}if m.remote_accounts.swap(0,Ordering::Relaxed)!=0{m.account_request.fetch_add(1,Ordering::AcqRel);}if began.elapsed()>Duration::from_secs(60){wait=1;}let mut b=[0u8;1];let _=fs::File::open("/dev/urandom").and_then(|mut f|f.read_exact(&mut b));let jitter=(b[0] as u64)%10;for _ in 0..(wait*10+jitter){if stop.load(Ordering::Relaxed){return};tokio::time::sleep(Duration::from_millis(100)).await;}wait=(wait*2).min(30);}});});}

#[cfg(test)]mod tests{use super::*;#[test]fn profiles_derive_tags_and_inherit(){let s=Snapshot{revision:1,settings:json!({"max_limit":300,"speed_client":25,"webhook_token":"synthetic-test-token-00000000"}),profiles:json!({"WS":{},"RAW":{"speed_client":50}}),exclusions:vec!["free".into()]};let(c,p,_)=s.validate().unwrap();assert_eq!(c.tags.len(),2);assert_eq!(p["WS"].peak,25000);assert_eq!(p["RAW"].peak,50000);assert!(c.exclusions.contains("free"));let mut bad=s.clone();bad.settings["inbound_tags"]=json!(["WS"]);assert!(bad.validate().is_err());}#[test]fn zero_profiles_allowed(){let s=Snapshot{revision:1,settings:json!({"webhook_token":"synthetic-test-token-00000000"}),profiles:json!({}),exclusions:vec![]};assert!(s.validate().unwrap().0.tags.is_empty());}}

#[cfg(test)]mod delta_tests{use super::*;#[test]fn subscription_delta_and_reconnect(){let mut d=Delta::default();let a=wire::AccountRow{email:"a".into(),inbound:"WS".into(),..Default::default()};assert!(d.update(&[a.clone()],1).is_none());d.set(1);let x=d.update(&[a.clone()],1).unwrap();assert!(x.full);assert_eq!(x.upsert.len(),1);assert!(d.update(&[a.clone()],1).unwrap().upsert.is_empty());assert_eq!(d.update(&[],0).unwrap().removed.len(),1);d.set(2);assert!(d.update(&[a],1).unwrap().full);d.set(0);assert!(d.update(&[],0).is_none());}}

#[cfg(test)]mod field_delta_tests{use super::*;#[test]fn zero_rate_is_present_by_mask(){let mut d=Delta::default();d.set(9);let mut a=wire::AccountRow{email:"a".into(),inbound:"WS".into(),up:Some(wire::Direction{measured:123.,..Default::default()}),down:Some(wire::Direction::default()),..Default::default()};assert_eq!(d.update(&[a.clone()],1).unwrap().upsert.len(),1);a.up.as_mut().unwrap().measured=0.;let v=d.update(&[a],1).unwrap();assert!(v.upsert.is_empty());assert_eq!(v.patches.len(),1);let u=v.patches[0].up.as_ref().unwrap();assert_eq!(u.mask,4);assert_eq!(u.measured,0.);assert!(v.patches[0].down.is_none());}}
