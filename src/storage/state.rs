//! Local, private, atomic persistence. No credentials or raw client IPs are exported.
use crate::{adaptive::Shape,config::Policy};
use anyhow::{bail,Result};use serde::{Serialize,Deserialize};use std::{fs,io::Write,os::{fd::AsRawFd,unix::fs::OpenOptionsExt},time::{SystemTime,UNIX_EPOCH}};
const FILE:&str="/data/shaping.json";
#[derive(Clone,Debug,PartialEq,Eq,Hash,Serialize,Deserialize)]pub struct Account{pub tag:String,pub email:String}
#[derive(Clone,Serialize,Deserialize)]pub struct Saved{pub account:Account,pub policy:Policy,pub shape:[Shape;2],pub updated:u64,#[serde(default)]pub updated_ms:u64,pub active:bool}
#[derive(Serialize,Deserialize)]struct Disk{version:u32,entries:Vec<Saved>}
pub fn now_ms()->u64{SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis().min(u64::MAX as u128) as u64}
impl Saved{pub fn age(&self)->f64{self.age_at(now_ms())}pub fn age_at(&self,now:u64)->f64{now.saturating_sub(if self.updated_ms==0{self.updated.saturating_mul(1000)}else{self.updated_ms}) as f64/1000.}}
pub fn now()->u64{SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()}
pub fn lock()->Result<fs::File>{fs::create_dir_all("/data")?;let f=fs::OpenOptions::new().create(true).read(true).write(true).mode(0o600).open("/data/controller.lock")?;if unsafe{libc::flock(f.as_raw_fd(),libc::LOCK_EX|libc::LOCK_NB)}!=0{bail!("another controller holds /data/controller.lock")};Ok(f)}
pub fn load()->Result<Vec<Saved>>{let f=match fs::File::open(FILE){Ok(f)=>f,Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(vec![]),Err(e)=>return Err(e.into())};if f.metadata()?.len()>128*1024*1024{bail!("state too large")};let disk:Disk=serde_json::from_reader(f)?;if disk.version!=1||disk.entries.len()>65536{bail!("unsupported state format or capacity")};Ok(disk.entries)}
pub fn save(entries:Vec<Saved>)->Result<()>{let tmp=format!("{FILE}.tmp");let mut f=fs::OpenOptions::new().create(true).truncate(true).write(true).mode(0o600).open(&tmp)?;serde_json::to_writer(&mut f,&Disk{version:1,entries})?;f.flush()?;f.sync_all()?;fs::rename(tmp,FILE)?;Ok(())}

#[cfg(test)]mod tests{use super::*;#[test]fn identity_by_tag(){use std::collections::HashSet;let a=Account{tag:"WS".into(),email:"1".into()};let b=Account{tag:"FAST".into(),email:"1".into()};assert_eq!([a.clone(),a,b].into_iter().collect::<HashSet<_>>().len(),2);}#[test]fn state_roundtrip(){let p=crate::config::test_policy();let s=Saved{account:Account{tag:"WS".into(),email:"test".into()},shape:[Shape::new(p.peak),Shape::new(p.peak)],policy:p,updated:1,updated_ms:0,active:true};let b=serde_json::to_vec(&s).unwrap();let restored:Saved=serde_json::from_slice(&b).unwrap();assert_eq!(restored.account,s.account);assert_eq!(restored.policy,s.policy);assert_eq!(restored.shape[0].ceil,10000);}}
