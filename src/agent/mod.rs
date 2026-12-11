//! Single-owner Agent runtime and account lifecycle.
mod lifecycle;
mod reservations;
mod persistence;
mod accounts;
mod configuration;
mod sampling;
mod reporting;
mod worker;
mod runtime;
#[cfg(test)] mod tests;
pub(crate) use runtime::run;
use runtime::Ingress;

use crate::{adaptive,config,diag,tc,metrics,state,http,managed};
use adaptive::{Mode,Shape};use config::{Config,Policy,Profiles,ShapeMode,shared_reservations};use diag::{Key,Cookie,Snapshot};use tc::Tc;use metrics::{Metrics,Latency,val};use state::{Account,Saved};
use anyhow::{bail,Context,Result};use serde::Deserialize;use serde_json::json;use std::{collections::{HashMap,HashSet},io::{Read,Write},net::TcpStream,sync::{Arc,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver}},thread,time::{Duration,Instant}};
#[derive(Deserialize)]pub(crate) struct Event{pub(crate) email:String,#[serde(rename="inboundTag")]tag:String,source:String,#[serde(rename="inboundLocal")]local:String}
impl Event{pub(crate) fn key(&self)->Result<Key>{if self.email.is_empty()||self.email.len()>256||self.tag.is_empty()||self.tag.len()>128||self.email.chars().any(char::is_control)||self.tag.chars().any(char::is_control){bail!("invalid identity")}let l=diag::endpoint(&self.local)?;let r=diag::endpoint(&self.source)?;if l.is_ipv4()!=r.is_ipv4(){bail!("address family mismatch")};Ok((l,r))}}
pub(crate) struct Queued{pub(crate) event:Event,pub(crate) key:Key,pub(crate) at:Instant}
const EMPTY_GRACE:Duration=Duration::from_millis(250);
const MAX_EMPTY_FAIR:usize=256;
#[derive(Clone)]
struct Flow{user:Account,cookie:Cookie,dev:String,handle:u32}
#[derive(Clone)]
pub(crate) struct User{pub(crate) id:u16,pub(crate) shape:[Shape;2],pub(crate) policy:Policy,pub(crate) rate:u64,pub(crate) connections:usize}
pub(crate) struct Controller{c:Config,profiles:Profiles,profile_text:String,tc:Tc,flows:HashMap<Key,Flow>,pub(crate) users:HashMap<Account,User>,shared:HashMap<Key,Cookie>,observed:HashMap<Key,(Cookie,Account)>,detached:HashMap<Account,Saved>,free_ids:Vec<u16>,free_handles:Vec<u32>,next:u32,demand:u64,rates_dirty:bool,fair_rate:u64,empty_users:HashMap<Account,Instant>,epoch:Instant,last_stats:Instant,last_save:Instant,state_nonempty:bool,skipped:u64,mapped:u64,duplicates:u64,snapshot_errors:u64,stats_errors:u64,tc_errors:u64,reload_errors:u64,state_errors:u64,counter_missing:u64,healthy:bool,reload_ok:bool,load:[f64;2],latency:Latency,m:Arc<Metrics>,reconciles:u64,repair_errors:u64,closed_events:u64,destroy_received:u64,destroy_overruns:u64,destroy_errors:u64,destroy_budget_hits:u64,destroy_rcvbuf_bytes:u64,destroy_recovery_scans:u64,process:metrics::ProcessSample,host:metrics::HostSample,last_history:Instant}
