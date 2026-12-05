#![recursion_limit = "512"]
mod adaptive;mod config;mod diag;mod tc;mod metrics;mod state;mod rtnl;mod native;mod bpf;mod http;mod managed;
use adaptive::{Mode,Shape};use config::{Config,Policy,Profiles,reservations};use diag::{Key,Cookie,Snapshot};use tc::Tc;use metrics::{Metrics,Latency,val};use state::{Account,Saved};
use anyhow::{bail,Context,Result};use serde::Deserialize;use serde_json::json;use std::{collections::{HashMap,HashSet},io::{Read,Write},net::TcpStream,sync::{Arc,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver}},thread,time::{Duration,Instant}};
#[derive(Deserialize)]struct Event{email:String,#[serde(rename="inboundTag")]tag:String,source:String,#[serde(rename="inboundLocal")]local:String}
impl Event{fn key(&self)->Result<Key>{if self.email.is_empty()||self.email.len()>256||self.tag.is_empty()||self.tag.len()>128||self.email.chars().any(char::is_control)||self.tag.chars().any(char::is_control){bail!("invalid identity")}let l=diag::endpoint(&self.local)?;let r=diag::endpoint(&self.source)?;if l.is_ipv4()!=r.is_ipv4(){bail!("address family mismatch")};Ok((l,r))}}
struct Queued{event:Event,at:Instant}
#[derive(Clone)]
struct Flow{user:Account,cookie:Cookie,dev:String,handle:u32}
#[derive(Clone)]
struct User{id:u16,shape:[Shape;2],policy:Policy,rate:u64}
struct Controller{c:Config,profiles:Profiles,profile_text:String,tc:Tc,flows:HashMap<Key,Flow>,users:HashMap<Account,User>,shared:HashMap<Key,Cookie>,observed:HashMap<Key,(Cookie,Account)>,detached:HashMap<Account,Saved>,free_ids:Vec<u16>,free_handles:Vec<u32>,next:u32,demand:u64,epoch:Instant,last_stats:Instant,last_save:Instant,state_nonempty:bool,skipped:u64,mapped:u64,duplicates:u64,snapshot_errors:u64,stats_errors:u64,tc_errors:u64,reload_errors:u64,state_errors:u64,counter_missing:u64,healthy:bool,reload_ok:bool,load:[f64;2],latency:Latency,m:Arc<Metrics>,reconciles:u64,repair_errors:u64,closed_events:u64,process:metrics::ProcessSample,host:metrics::HostSample,last_history:Instant}
impl Controller {
    fn new(c:Config,profiles:Profiles,profile_text:String,m:Arc<Metrics>)->Self{let tc=Tc::new(&c);Self{c,profiles,profile_text,tc,flows:HashMap::new(),users:HashMap::new(),shared:HashMap::new(),observed:HashMap::new(),detached:HashMap::new(),free_ids:(16..65534u16).rev().collect(),free_handles:Vec::new(),next:1,demand:0,epoch:Instant::now(),last_stats:Instant::now(),last_save:Instant::now(),state_nonempty:true,skipped:0,mapped:0,duplicates:0,snapshot_errors:0,stats_errors:0,tc_errors:0,reload_errors:0,state_errors:0,counter_missing:0,healthy:true,reload_ok:true,load:[0.;2],latency:Latency::default(),m,reconciles:0,repair_errors:0,closed_events:0,process:metrics::ProcessSample::default(),host:metrics::HostSample::default(),last_history:Instant::now()-Duration::from_secs(10)}}
    fn flush(&mut self)->Result<()>{if let Err(e)=self.tc.flush(){self.tc_errors+=1;self.healthy=false;self.publish();eprintln!("TC update failed, reconciling: {e:#}");self.repair()?;}Ok(())}
    fn rebuild(&mut self)->Result<()> {self.tc.cleanup()?;self.tc.setup(&self.c)?;for u in self.users.values(){for i in 0..2{self.tc.class(i,u.id,u.rate,u.shape[i].ceil,"add")}}self.tc.flush()?;for (k,f) in &mut self.flows{f.dev=self.tc.route(k,&self.c)?;self.tc.attach(&f.dev)?;self.tc.filters(k,&f.dev,f.handle,self.users[&f.user].id,true)}self.tc.flush()?;for u in self.users.values_mut(){for v in &mut u.shape{v.detach()}}Ok(())}
    fn repair(&mut self)->Result<()> {self.healthy=false;self.publish();let mut result=self.rebuild();if result.is_err()&&self.tc.fallback(){eprintln!("recovery switching to compatibility backend");result=self.rebuild();}match result{Ok(())=>{self.reconciles+=1;self.healthy=true;println!("RECONCILE repaired flows={} users={} backend={} classifier={}",self.flows.len(),self.users.len(),self.tc.backend(),self.tc.classifier());self.publish();Ok(())},Err(e)=>{self.repair_errors+=1;self.publish();Err(e).context("reconciliation failed; cleaning owned rules")}}}
    fn reconcile(&mut self)->Result<()> {if self.c.dry{return Ok(())}let classes:Vec<_>=self.users.values().map(|u|(u.id,u.rate,[u.shape[0].ceil,u.shape[1].ceil])).collect();let flows:Vec<_>=self.flows.iter().map(|(k,f)|(*k,f.dev.clone(),f.handle,self.users[&f.user].id)).collect();if let Err(e)=self.tc.verify(&classes,&flows,self.c.max){eprintln!("RECONCILE discrepancy: {e:#}");self.repair()?;}Ok(())}
    fn rebalance(&mut self,new:Option<u16>)->Result<()>{let keys:Vec<Account>=self.users.keys().cloned().collect();let minima:Vec<u64>=keys.iter().map(|k|self.users[k].policy.min).collect();let rates=reservations(&minima,self.c.max)?;for (k,r) in keys.iter().zip(rates){let u=self.users.get_mut(k).unwrap();if Some(u.id)==new||u.rate!=r{u.rate=r;for i in 0..2{self.tc.class(i,u.id,r,u.shape[i].ceil,if Some(u.id)==new{"add"}else{"change"});}}}Ok(())}
    fn saved_valid(&self,s:&Saved)->bool{if self.c.exclusions.contains(&s.account.email){return false}let age=state::now().saturating_sub(s.updated);self.profiles.get(&s.account.tag).map(|p|s.policy==*p&&age<=self.c.state_ttl&&(s.active||age<(p.recovery+p.recovery_ramp).ceil() as u64)&&s.shape.iter().all(|v|v.valid_for(p))).unwrap_or(false)}
    fn restore(&mut self){if !self.c.persist||self.c.dry{return}match state::load(){Ok(entries)=>{for mut s in entries{if self.saved_valid(&s){for v in &mut s.shape{v.detach()}self.detached.insert(s.account.clone(),s);}}println!("state restored accounts={}",self.detached.len());},Err(e)=>{self.state_errors+=1;eprintln!("state restore skipped: {e:#}");}}}
    fn user(&mut self,name:&Account)->Result<u16>{if let Some(u)=self.users.get(name){return Ok(u.id)}let id=self.free_ids.pop().context("HTB class capacity reached")?;let p=self.profiles[&name.tag].clone();let shape=match self.detached.remove(name){Some(s) if self.saved_valid(&s)=>s.shape,_=>[Shape::new(p.peak),Shape::new(p.peak)]};self.demand+=p.min;let fast=self.demand<=self.c.max-1;let rate=if fast{p.min}else{0};if fast{for i in 0..2{self.tc.class(i,id,rate,shape[i].ceil,"add")}}self.users.insert(name.clone(),User{id,shape,policy:p,rate});if !fast{self.rebalance(Some(id))?}Ok(id)}
    fn remove(&mut self,k:&Key){if let Some(f)=self.flows.remove(k){self.tc.filters(k,&f.dev,f.handle,0,false);self.free_handles.push(f.handle);}}
    fn prune(&mut self)->Result<()>{let active:HashSet<&Account>=self.flows.values().map(|f|&f.user).collect();let gone:Vec<Account>=self.users.keys().filter(|u|!active.contains(u)).cloned().collect();if gone.is_empty(){return Ok(())}let was_over=self.demand>self.c.max-1;for name in gone{if let Some(mut u)=self.users.remove(&name){self.tc.delete_class(u.id);self.free_ids.push(u.id);self.demand-=u.policy.min;if u.policy.enabled()&&u.shape.iter().any(|s|s.mode!=Mode::Normal){for s in &mut u.shape{s.detach()}if self.detached.len()<65536{self.detached.insert(name.clone(),Saved{account:name,policy:u.policy,shape:u.shape,updated:state::now(),active:false});}}}}if was_over{self.rebalance(None)?}Ok(())}
    fn allowed(&self,account:&Account)->bool {self.profiles.contains_key(&account.tag)&&!self.c.exclusions.contains(&account.email)}
    fn event(&mut self,e:Event,live:&Snapshot)->Result<bool>{
        let k=match e.key(){Ok(k)=>k,Err(_)=>{self.skipped+=1;return Ok(false)}};
        let Some(&cookie)=live.get(&k)else{self.skipped+=1;return Ok(false)};
        if self.shared.get(&k)==Some(&cookie){self.skipped+=1;return Ok(false)}
        let account=Account{tag:e.tag,email:e.email};
        // Track even unmanaged and excluded accounts. A shared socket must remain fail-open.
        if self.observed.get(&k).is_some_and(|(old,a)|*old==cookie&&a!=&account)||self.flows.get(&k).is_some_and(|f|f.cookie==cookie&&f.user!=account){self.remove(&k);self.observed.remove(&k);self.shared.insert(k,cookie);self.prune()?;self.skipped+=1;return Ok(false)}
        if self.flows.get(&k).is_some_and(|f|f.cookie!=cookie){self.remove(&k);self.prune()?;}
        if !self.observed.contains_key(&k)&&self.observed.len()>=262144{self.skipped+=1;return Ok(false)}
        self.observed.insert(k,(cookie,account.clone()));self.map_known(k,cookie,account)
    }
    fn map_known(&mut self,k:Key,cookie:Cookie,account:Account)->Result<bool>{
        if self.shared.get(&k)==Some(&cookie)||!self.allowed(&account){self.skipped+=1;return Ok(false)}
        if self.flows.contains_key(&k){self.duplicates+=1;return Ok(false)}
        if self.flows.len()>=self.c.max_flows||(self.free_handles.is_empty()&&self.next>=0x7fff_ffff)||(!self.users.contains_key(&account)&&(self.free_ids.is_empty()||self.users.len() as u64>=self.c.max-1)){self.skipped+=1;return Ok(false)}
        let d=match self.tc.route(&k,&self.c){Ok(d)=>d,Err(_)=>{self.skipped+=1;return Ok(false)}};if let Err(e)=self.tc.attach(&d){self.tc_errors+=1;eprintln!("attach failed: {e:#}");self.repair()?;self.tc.attach(&d)?;}let id=self.user(&account)?;let handle=if let Some(h)=self.free_handles.pop(){h}else{let h=self.next;self.next+=1;h};self.tc.filters(&k,&d,handle,id,true);self.flows.insert(k,Flow{user:account,cookie,dev:d,handle});self.mapped+=1;Ok(true)
    }
    fn expire(&mut self){let now=state::now();let ttl=self.c.state_ttl;let profiles=&self.profiles;let exclusions=&self.c.exclusions;self.detached.retain(|_,s|!exclusions.contains(&s.account.email)&&profiles.get(&s.account.tag).map(|p|s.policy==*p&&now.saturating_sub(s.updated)<=ttl&&(s.active||now.saturating_sub(s.updated)<(p.recovery+p.recovery_ramp).ceil() as u64)).unwrap_or(false));}
    fn save(&mut self){if self.c.dry||!self.c.persist{return}self.expire();let now=state::now();let mut entries:Vec<Saved>=self.users.iter().filter(|(_,u)|u.policy.enabled()&&u.shape.iter().any(|s|s.mode!=Mode::Normal)).map(|(k,u)|Saved{account:k.clone(),policy:u.policy.clone(),shape:u.shape.clone(),updated:now,active:true}).collect();let left=65536usize.saturating_sub(entries.len());entries.extend(self.detached.values().take(left).cloned());let nonempty=!entries.is_empty();if nonempty||self.state_nonempty{match state::save(entries){Ok(())=>self.state_nonempty=nonempty,Err(e)=>{self.state_errors+=1;eprintln!("state save failed: {e:#}")}}}self.last_save=Instant::now();}
    // Configuration commits run on the same owner thread as TC mutations.
    // No HTTP/gRPC thread can modify network rules directly.
    fn apply_inner(&mut self,next:Config,profiles:Profiles,text:String,live:&Snapshot)->Result<()> {
        let structural=self.c.max!=next.max||self.c.dry!=next.dry||self.c.interface!=next.interface||self.c.network_backend!=next.network_backend||self.c.classifier_backend!=next.classifier_backend||self.c.stats_backend!=next.stats_backend||self.c.max_flows!=next.max_flows;
        self.observed.retain(|k,(cookie,_)|live.get(k)==Some(cookie));self.shared.retain(|k,cookie|live.get(k)==Some(cookie));
        if structural {
            self.tc.cleanup()?;
            let previous=std::mem::take(&mut self.users);
            self.flows.clear();self.free_ids=(16..65534u16).rev().collect();self.free_handles.clear();self.next=1;self.demand=0;
            self.load=[0.;2];self.c=next;self.profiles=profiles;self.profile_text=text;self.tc=Tc::new(&self.c);self.tc.setup(&self.c)?;
            let known:Vec<_>=self.observed.iter().map(|(k,(cookie,a))|(*k,*cookie,a.clone())).collect();
            for (k,cookie,a) in known {if self.allowed(&a){self.map_known(k,cookie,a)?;}}
            for (a,u) in &mut self.users {if let Some(old)=previous.get(a){if old.policy==u.policy{u.shape=old.shape.clone();for i in 0..2{u.shape[i].detach();self.tc.class(i,u.id,u.rate,u.shape[i].ceil,"change");}}}}
        } else {
            let gone:Vec<_>=self.flows.iter().filter(|(k,f)|live.get(*k)!=Some(&f.cookie)||!profiles.contains_key(&f.user.tag)||next.exclusions.contains(&f.user.email)).map(|(k,_)|*k).collect();
            for k in gone {self.remove(&k)}self.prune()?;self.flush()?;
            self.c=next;self.profiles=profiles;self.profile_text=text;
            let mut changed=Vec::new();for (k,u) in &mut self.users{let p=&self.profiles[&k.tag];if u.policy!=*p{u.policy=p.clone();u.shape=[Shape::new(p.peak),Shape::new(p.peak)];changed.push((k.clone(),u.rate));}}
            self.demand=self.users.values().map(|u|u.policy.min).sum();self.rebalance(None)?;
            for (k,old_rate) in changed {let u=&self.users[&k];if u.rate==old_rate{for i in 0..2{self.tc.class(i,u.id,u.rate,u.shape[i].ceil,"change")}}}
            let known:Vec<_>=self.observed.iter().filter(|(k,_)|!self.flows.contains_key(*k)).map(|(k,(cookie,a))|(*k,*cookie,a.clone())).collect();
            for (k,cookie,a) in known {if self.allowed(&a){self.map_known(k,cookie,a)?;}}
        }
        self.expire();self.flush()?;Ok(())
    }
    fn apply_remote(&mut self,snapshot:&managed::Snapshot,url:&str,ingress:&mut Ingress,backend:&mut diag::Backend)->Result<()> {
        let revision=self.m.revision.load(Ordering::Acquire);if snapshot.revision==revision{return Ok(())}if snapshot.revision<revision{bail!("stale configuration revision")}let (next,profiles,text)=snapshot.validate()?;
        let mut next_backend=if next.socket_backend==self.c.socket_backend{*backend}else{diag::Backend::select(&next.socket_backend)?};
        let live=match next_backend.read(){Ok(v)=>v,Err(e) if next.socket_backend=="auto"&&matches!(next_backend,diag::Backend::Netlink)=>{eprintln!("configuration SOCK_DIAG failed: {e:#}; trying ss");next_backend=diag::Backend::Ss;next_backend.read()?},Err(e)=>return Err(e)};
        let restart_ingress=Ingress::different(&self.c,&next);
        let old=(self.c.clone(),self.profiles.clone(),self.profile_text.clone(),self.users.clone(),self.flows.clone(),self.detached.clone(),self.free_ids.clone(),self.free_handles.clone(),self.next,self.demand,self.load);
        if restart_ingress {if let Err(e)=ingress.replace(&next,self.m.clone()){ingress.replace(&self.c,self.m.clone()).context("rollback listener restore")?;return Err(e)}}
        let result=(||->Result<()>{
            self.apply_inner(next,profiles,text,&live)?;
            if !self.c.dry {let classes:Vec<_>=self.users.values().map(|u|(u.id,u.rate,[u.shape[0].ceil,u.shape[1].ceil])).collect();let flows:Vec<_>=self.flows.iter().map(|(k,f)|(*k,f.dev.clone(),f.handle,self.users[&f.user].id)).collect();self.tc.verify(&classes,&flows,self.c.max).context("verify applied network configuration")?;}
            snapshot.save(url)?;Ok(())
        })();
        if let Err(e)=result{
            // A bind failure may occur before TC was touched; rebuild only owned state.
            self.tc.cleanup().context("rollback cleanup")?;
            (self.c,self.profiles,self.profile_text,self.users,self.flows,self.detached,self.free_ids,self.free_handles,self.next,self.demand,self.load)=old;
            self.tc=Tc::new(&self.c);
            self.rebuild().context("rollback network restore")?;
            if restart_ingress{ingress.replace(&self.c,self.m.clone()).context("rollback listener restore")?;}
            self.publish();return Err(e);
        }
        *backend=next_backend;self.reload_ok=true;self.healthy=true;self.m.revision.store(snapshot.revision,Ordering::Release);*self.m.profiles.lock().unwrap()=self.profile_text.clone();self.save();self.publish();println!("configuration applied revision={}",snapshot.revision);Ok(())
    }
    fn sweep(&mut self,live:&Snapshot)->Result<()> {self.shared.retain(|k,v|live.get(k)==Some(v));self.observed.retain(|k,(v,_)|live.get(k)==Some(v));let gone:Vec<Key>=self.flows.iter().filter(|(k,f)|live.get(*k)!=Some(&f.cookie)).map(|(k,_)|*k).collect();for k in gone{self.remove(&k)}self.prune()?;self.flush()?;self.expire();if self.c.dry||self.users.is_empty(){self.load=[0.;2];return Ok(())}
        let ids:Vec<u16>=self.users.values().map(|u|u.id).collect();for i in 0..2{let counters=match self.tc.counters(i,&ids){Ok(v)=>v,Err(e)=>{self.stats_errors+=1;self.healthy=false;self.load[i]=0.;eprintln!("class counters unavailable: {e:#}");for u in self.users.values_mut(){u.shape[i].detach()}continue}};let now=self.epoch.elapsed().as_secs_f64();let gap=self.c.sample.as_secs_f64()*4.;let total:f64=self.users.values().filter_map(|u|counters.get(&u.id).and_then(|b|u.shape[i].preview(now,*b,gap))).sum();let load=total/self.c.max as f64;self.load[i]=load;
            for u in self.users.values_mut(){let s=&mut u.shape[i];if let Some(&b)=counters.get(&u.id){let before=s.ceil;s.sample(now,b,&u.policy,gap,load);if before!=s.ceil{self.tc.class(i,u.id,u.rate,s.ceil,"change")}}else{self.counter_missing+=1;self.healthy=false;s.detach();}}
        }self.flush()?;Ok(())
    }
    fn publish(&mut self){let (cpu,rss)=self.process.read();let mut mode_counts=[[0usize;4];2];let mode_idx=|mode:Mode|match mode{Mode::Normal=>0,Mode::Ramp=>1,Mode::Limited=>2,Mode::Recovery=>3};for u in self.users.values(){for i in 0..2{mode_counts[i][mode_idx(u.shape[i].mode)]+=1;}}let counts=|dir:usize,mode:Mode|mode_counts[dir][mode_idx(mode)];let depth=val(&self.m.queue_depth);let dropped=val(&self.m.queue_dropped);let mut tag_counts:HashMap<&str,(usize,usize)>=self.c.tags.iter().map(|s|(s.as_str(),(0,0))).collect();for k in self.users.keys(){if let Some(v)=tag_counts.get_mut(k.tag.as_str()){v.0+=1}}for f in self.flows.values(){if let Some(v)=tag_counts.get_mut(f.user.tag.as_str()){v.1+=1}}
        let mut status=json!({"event_backend":self.c.event_backend,"unix_socket":if self.c.event_backend=="unix"{Some(self.c.unix_socket.as_str())}else{None},"network_backend":self.tc.backend(),"classifier_backend":self.tc.classifier(),"process_cpu_pct":cpu,"process_rss_bytes":rss,"uptime_seconds":self.epoch.elapsed().as_secs(),"reconciles":self.reconciles,"repair_errors":self.repair_errors,"closed_events":self.closed_events,"http_busy":val(&self.m.http_busy),"revision":val(&self.m.revision),"excluded_emails":self.c.exclusions.len(),"healthy":self.healthy,"profiles_valid":self.reload_ok,"dry_run":self.c.dry,"users":self.users.len(),"unique_accounts":self.users.keys().map(|a|&a.email).collect::<HashSet<_>>().len(),"flows":self.flows.len(),"mapped":self.mapped,"skipped":self.skipped,"duplicates":self.duplicates,"queue_depth":depth,"queue_dropped":dropped,"max_kbit":self.c.max,"load_up_pct":self.load[0]*100.,"load_down_pct":self.load[1]*100.,"limited_up":counts(0,Mode::Limited),"limited_down":counts(1,Mode::Limited),"ramp_up":counts(0,Mode::Ramp),"ramp_down":counts(1,Mode::Ramp),"normal_up":counts(0,Mode::Normal),"normal_down":counts(1,Mode::Normal),"recovery_up":counts(0,Mode::Recovery),"recovery_down":counts(1,Mode::Recovery),"snapshot_errors":self.snapshot_errors,"stats_errors":self.stats_errors,"counter_missing":self.counter_missing,"tc_errors":self.tc_errors,"reload_errors":self.reload_errors,"state_errors":self.state_errors,"classification_ms_avg":if self.latency.count>0{self.latency.sum/self.latency.count as f64*1000.}else{0.}});
        let accounts_ready=val(&self.m.remote_accounts)!=0||val(&self.m.local_accounts_until)>state::now();
        let mut ordered_users:Vec<_>=if accounts_ready{self.users.iter().collect()}else{Vec::new()};if ordered_users.len()>4096{ordered_users.select_nth_unstable_by_key(4096,|(_,u)|u.id);ordered_users.truncate(4096);}ordered_users.sort_unstable_by_key(|(_,u)|u.id);
        let accounts=ordered_users.into_iter().map(|(k,u)|managed::wire::AccountRow{email:k.email.clone(),inbound:k.tag.clone(),class:format!("1:{:x}",u.id),rate_kbit:u.rate,up:Some(managed::direction(&u.shape[0])),down:Some(managed::direction(&u.shape[1]))}).collect();
        let inbounds=tag_counts.iter().map(|(tag,(u,f))|managed::wire::Inbound{tag:(*tag).to_owned(),users:*u as u64,flows:*f as u64}).collect();let flows=json!(tag_counts.iter().map(|(tag,(u,f))|(*tag,json!({"users":u,"flows":f}))).collect::<HashMap<_,_>>());
        let mut summary=managed::summary(&status);summary.measured_up_kbit=self.load[0]*self.c.max as f64;summary.measured_down_kbit=self.load[1]*self.c.max as f64;summary.received=val(&self.m.received);summary.rejected=val(&self.m.rejected);let host=self.host.read();summary.host_cores=host.0;summary.host_cpu_pct=host.1;summary.host_ram_used=host.2;summary.host_ram_total=host.3;status["measured_up_kbit"]=json!(summary.measured_up_kbit);status["measured_down_kbit"]=json!(summary.measured_down_kbit);status["received"]=json!(summary.received);status["rejected"]=json!(summary.rejected);status["host_cores"]=json!(host.0);status["host_cpu_pct"]=json!(host.1);status["host_ram_used"]=json!(host.2);status["host_ram_total"]=json!(host.3);
        let mut prom=String::new();if self.c.metrics{for (key,value) in [("users",self.users.len() as u64),("flows",self.flows.len() as u64),("queue_depth",depth),("healthy",self.healthy as u64),("process_rss_bytes",rss),("profiles_valid",self.reload_ok as u64)]{prom+=&format!("# TYPE shape_{key} gauge\nshape_{key} {value}\n")}
        for (key,value) in [("mapped",self.mapped),("skipped",self.skipped),("duplicates",self.duplicates),("webhook_received",val(&self.m.received)),("webhook_rejected",val(&self.m.rejected)),("queue_dropped",dropped),("snapshot_errors",self.snapshot_errors),("stats_errors",self.stats_errors),("counter_missing",self.counter_missing),("tc_errors",self.tc_errors),("reload_errors",self.reload_errors),("state_errors",self.state_errors),("reconciles",self.reconciles),("repair_errors",self.repair_errors),("closed_events",self.closed_events),("http_busy",val(&self.m.http_busy))]{prom+=&format!("# TYPE shape_{key}_total counter\nshape_{key}_total {value}\n")}
        for (tag,(u,f)) in &tag_counts{let t=metrics::label(tag);prom+=&format!("shape_inbound_users{{inbound=\"{t}\"}} {u}\nshape_inbound_flows{{inbound=\"{t}\"}} {f}\n");}
        for (i,d) in ["upload","download"].iter().enumerate(){prom+=&format!("shape_channel_load_ratio{{direction=\"{d}\"}} {}\n",self.load[i]);for mode in [Mode::Normal,Mode::Ramp,Mode::Limited,Mode::Recovery]{prom+=&format!("shape_shaping_users{{direction=\"{d}\",mode=\"{:?}\"}} {}\n",mode,counts(i,mode));}}prom+=&self.latency.render();prom+=&format!("# TYPE shape_process_cpu_percent gauge\nshape_process_cpu_percent {cpu}\n");}if self.last_history.elapsed()>=Duration::from_secs(10){self.m.record(json!({"ts":state::now(),"up":self.load[0]*100.,"down":self.load[1]*100.,"flows":self.flows.len(),"users":self.users.len(),"cpu":cpu,"rss":rss}));self.last_history=Instant::now();}
        *self.m.report.lock().unwrap()=metrics::Report{accounts_ready,at:Instant::now(),ok:self.healthy,status:status.to_string(),accounts,summary:Some(summary),inbounds,flows:flows.to_string(),prometheus:prom};
    }
    fn work(&mut self,ingress:&mut Ingress,stop:&AtomicBool,mut backend:diag::Backend,updates:&Receiver<managed::Update>,url:&str)->Result<()> {let mut last=Instant::now();let mut last_reconcile=Instant::now();let destroy=diag::DestroyEvents::open().map_err(|e|eprintln!("destroy multicast unavailable; periodic snapshots retained: {e:#}")).ok();self.publish();while !stop.load(Ordering::Relaxed){
        if let Ok(update)=updates.try_recv(){let outcome=self.apply_remote(&update.snapshot,url,ingress,&mut backend);let failed=outcome.as_ref().err().map(|e|format!("{e:#}"));if let Some(e)=&failed{self.reload_errors+=1;self.reload_ok=false;eprintln!("configuration rejected: {e}");self.publish();}let _=update.result.send(outcome.map_err(|e|format!("{e:#}")));if failed.as_ref().is_some_and(|e|e.starts_with("rollback ")){bail!("configuration rollback failed; fail-open cleanup")}}
        let rx=&ingress.rx;let mut events=Vec::new();match rx.recv_timeout(Duration::from_millis(100)){Ok(e)=>{self.m.queue_depth.fetch_sub(1,Ordering::Relaxed);events.push(e);let deadline=Instant::now()+Duration::from_millis(self.c.batch_ms);while events.len()<256&&!stop.load(Ordering::Relaxed){let Some(wait)=deadline.checked_duration_since(Instant::now())else{break};match rx.recv_timeout(wait){Ok(e)=>{self.m.queue_depth.fetch_sub(1,Ordering::Relaxed);events.push(e)},Err(_)=>break}}},Err(mpsc::RecvTimeoutError::Disconnected)=>bail!("HTTP worker stopped"),Err(mpsc::RecvTimeoutError::Timeout)=>{}}
        if let Some(d)=&destroy{match d.drain(){Ok(closed)=>{let mut removed=false;for (k,cookie) in closed{if self.flows.get(&k).map(|f|f.cookie)==Some(cookie){self.remove(&k);self.closed_events+=1;removed=true;}}if removed{self.prune()?;self.flush()?;}},Err(e)=>eprintln!("destroy event lost; periodic sweep retained: {e:#}")}}
        
        let sweep=last.elapsed()>=self.c.sample;if !events.is_empty()||sweep{let mut seen=HashSet::new();events.retain(|q|{let e=&q.event;let fresh=seen.insert((e.source.clone(),e.local.clone(),e.tag.clone(),e.email.clone()));if !fresh{self.duplicates+=1;}fresh});let keys:HashSet<Key>=events.iter().filter_map(|q|q.event.key().ok()).collect();let mut live=if sweep{backend.read()}else{backend.read_keys(&keys,self.c.socket_lookup_threshold)};if live.is_err()&&self.c.socket_backend=="auto"&&matches!(backend,diag::Backend::Netlink){if let Ok(v)=diag::Backend::Ss.read(){eprintln!("SOCK_DIAG failed at runtime; switching to ss");backend=diag::Backend::Ss;live=Ok(v);}}match live{Ok(live)=>{self.healthy=true;let mut mapped=Vec::new();for q in events{if self.event(q.event,&live)?{mapped.push(q.at)}}self.flush()?;for at in mapped{self.latency.add(at.elapsed().as_secs_f64())}if sweep{self.sweep(&live)?;last=Instant::now();self.publish();}},Err(e)=>{self.healthy=false;self.snapshot_errors+=1;self.skipped+=events.len() as u64;eprintln!("TCP snapshot failed; existing filters retained: {e:#}");self.publish();last=Instant::now();thread::sleep(Duration::from_millis(250));}}}
        let reconcile_interval=Duration::from_secs(self.c.reconcile_interval);if !reconcile_interval.is_zero()&&last_reconcile.elapsed()>=reconcile_interval{self.reconcile()?;last_reconcile=Instant::now();}
        if self.last_save.elapsed()>=Duration::from_secs(15)&&self.c.persist&&!self.c.dry{self.save()}
        if self.last_stats.elapsed()>=Duration::from_secs(10){self.publish();println!("status {}",self.m.report.lock().unwrap().status);self.last_stats=Instant::now();}
    }self.save();Ok(())}
}
fn local_api(action:&str)->Result<()> {let (method,path)=match action{"--status"|"status"=>("GET","/api/status"),"--users"|"users"=>("GET","/api/users"),"--flows"|"flows"=>("GET","/api/flows"),"--metrics"|"metrics"=>("GET","/metrics"),"--history"|"history"=>("GET","/api/history"),"--profiles"|"profiles"=>("GET","/api/profiles"),_=>bail!("unknown argument {action}")};println!("{}",api_request(method,path)?);Ok(())}
fn api_request(method:&str,path:&str)->Result<String>{let c=current_config()?;let port=c.port;let token=c.token;let mut s=TcpStream::connect_timeout(&([127,0,0,1],port).into(),Duration::from_secs(2))?;s.set_read_timeout(Some(Duration::from_secs(10)))?;s.set_write_timeout(Some(Duration::from_secs(2)))?;write!(s,"{method} {path} HTTP/1.0\r\nHost: localhost\r\nX-API-Key: {token}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;let mut r=String::new();s.take(32*1024*1024).read_to_string(&mut r)?;let (head,body)=r.split_once("\r\n\r\n").context("invalid HTTP reply")?;if !head.starts_with("HTTP/1.1 200")&&!head.starts_with("HTTP/1.0 200")&&!head.starts_with("HTTP/1.1 202")&&!head.starts_with("HTTP/1.0 202"){bail!("API status: {}",head.lines().next().unwrap_or("unknown"))}Ok(body.to_owned())}
fn health()->Result<()> {let port=current_config()?.port;let mut s=TcpStream::connect_timeout(&([127,0,0,1],port).into(),Duration::from_secs(2))?;s.set_read_timeout(Some(Duration::from_secs(2)))?;s.set_write_timeout(Some(Duration::from_secs(2)))?;s.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;let mut r=String::new();std::io::BufRead::read_line(&mut std::io::BufReader::new(s),&mut r)?;if !r.starts_with("HTTP/1.1 200")&&!r.starts_with("HTTP/1.0 200"){bail!("health HTTP failure")};Ok(())}
struct Ingress {rx:Receiver<Queued>,stop:Arc<AtomicBool>,thread:Option<thread::JoinHandle<Result<()>>>,m:Arc<Metrics>}
impl Ingress {
    fn start(c:&Config,m:Arc<Metrics>)->Result<Self>{
        let socket=socket2::Socket::new(socket2::Domain::IPV4,socket2::Type::STREAM,Some(socket2::Protocol::TCP))?;socket.set_reuse_address(true)?;socket.bind(&std::net::SocketAddr::from(([127,0,0,1],c.port)).into()).context("bind management API")?;socket.listen(128)?;socket.set_nonblocking(true)?;let listener:std::net::TcpListener=socket.into();
        let events=http::bind_events(c)?;let (tx,rx)=mpsc::sync_channel(c.queue_size);let stop=Arc::new(AtomicBool::new(false));let s=stop.clone();let cfg=c.clone();let mm=m.clone();
        let thread=thread::spawn(move||{let workers=cfg.workers;let max_http=cfg.max_http;http::serve(listener,events,tx,cfg,mm,s,workers,max_http)});
        Ok(Self{rx,stop,thread:Some(thread),m})
    }
    fn different(a:&Config,b:&Config)->bool{a.port!=b.port||a.event_backend!=b.event_backend||a.unix_socket!=b.unix_socket||a.token!=b.token||a.queue_size!=b.queue_size||a.workers!=b.workers||a.max_http!=b.max_http||a.metrics!=b.metrics}
    fn halt(&mut self){self.stop.store(true,Ordering::Relaxed);if let Some(t)=self.thread.take(){let _=t.join();}let n=self.rx.try_iter().count() as u64;self.m.queue_depth.fetch_sub(n,Ordering::Relaxed);self.m.queue_dropped.fetch_add(n,Ordering::Relaxed);}
    fn replace(&mut self,c:&Config,m:Arc<Metrics>)->Result<()> {self.halt();*self=Self::start(c,m)?;Ok(())}
}
impl Drop for Ingress{fn drop(&mut self){self.halt();}}
fn current_config()->Result<Config>{let url=managed::controller_url()?;Ok(managed::cached(&url)?.context("configuration not synchronized")?.validate()?.0)}
fn run()->Result<()> {
    if let Some(action)=std::env::args().nth(1){if action=="--help"||action=="help"{println!("shape-agent\nCommands: status users flows history profiles metrics health check");return Ok(())}if action=="check"{current_config()?;println!("OK");return Ok(())}if action=="--health"||action=="health"{return health()}return local_api(&action)}
    let _lock=state::lock()?;let url=managed::controller_url()?;let stop=Arc::new(AtomicBool::new(false));signal_hook::flag::register(signal_hook::consts::SIGTERM,stop.clone())?;signal_hook::flag::register(signal_hook::consts::SIGINT,stop.clone())?;
    let m=Arc::new(Metrics::new());let (tx,updates)=mpsc::sync_channel(2);let cache=managed::cached(&url)?;managed::start(url.clone(),m.clone(),stop.clone(),tx);
    let mut cached=cache;
    let (mut ctl,mut ingress,backend)=loop{
        if stop.load(Ordering::Relaxed){return Ok(())}
        let (snapshot,reply)=if let Some(s)=cached.take(){(s,None)}else{match updates.recv_timeout(Duration::from_millis(200)){Ok(u)=>(u.snapshot,Some(u.result)),Err(mpsc::RecvTimeoutError::Timeout)=>continue,Err(_)=>bail!("control worker stopped")}};
        let initial=(||->Result<(Controller,Ingress,diag::Backend)>{let(c,p,text)=snapshot.validate()?;let backend=diag::Backend::select(&c.socket_backend)?;let ingress=Ingress::start(&c,m.clone())?;let mut ctl=Controller::new(c.clone(),p,text,m.clone());if let Err(e)=ctl.tc.setup(&c){let _=ctl.tc.cleanup();return Err(e)}ctl.restore();if let Err(e)=snapshot.save(&url){let _=ctl.tc.cleanup();return Err(e)}Ok((ctl,ingress,backend))})();
        match initial{Ok((mut ctl,ingress,backend))=>{m.revision.store(snapshot.revision,Ordering::Release);*m.profiles.lock().unwrap()=ctl.profile_text.clone();ctl.publish();if let Some(r)=reply{let _=r.send(Ok(()));}println!("shape-agent revision={} backend={} classifier={}",snapshot.revision,ctl.tc.backend(),ctl.tc.classifier());break (ctl,ingress,backend)},Err(e)=>{if let Some(r)=reply{let _=r.send(Err(format!("{e:#}")));eprintln!("initial configuration rejected: {e:#}");}else{return Err(e)}}}
    };
    let result=ctl.work(&mut ingress,&stop,backend,&updates,&url);stop.store(true,Ordering::Relaxed);ingress.halt();let cleanup=ctl.tc.cleanup();if let Err(e)=cleanup{eprintln!("cleanup failed: {e:#}");if result.is_ok(){return Err(e)}}result
}
fn main(){if let Err(e)=run(){eprintln!("ERROR {e:#}");std::process::exit(1)}}

#[cfg(test)]
mod report_tests {
    use super::*;
    #[test] fn account_email_is_local_only() {
        let c=Config::parse(r#"{"webhook_token":"synthetic-report-test-token-123"}"#).unwrap();
        let profiles=config::parse_profiles(&c,"{}").unwrap();
        let p=profiles["DEFAULT"].clone();
        let m=Arc::new(Metrics::new());
        let mut ctl=Controller::new(c,profiles,"{}".into(),m.clone());
        let email="synthetic@example.test";
        ctl.users.insert(Account{tag:"DEFAULT".into(),email:email.into()},User{id:16,shape:[Shape::new(p.peak),Shape::new(p.peak)],rate:p.min,policy:p});
        ctl.publish();assert!(!m.report.lock().unwrap().accounts_ready);assert!(m.report.lock().unwrap().accounts.is_empty());
        m.local_accounts_until.store(state::now()+10,Ordering::Relaxed);ctl.publish();
        let report=m.report.lock().unwrap();
        let users:serde_json::Value=serde_json::from_str(&report.users_json()).unwrap();
        assert_eq!(users["accounts"][0]["email"].as_str(),Some(email));
        assert!(!report.status.contains(email));assert!(!report.prometheus.contains(email));assert!(!report.flows.contains(email));
    }
}

#[cfg(test)]
mod live_configuration_tests {
    use super::*;
    fn fixture()->(Controller,managed::Snapshot,Key,Snapshot,Account){
        let s=managed::Snapshot{revision:1,settings:json!({"webhook_token":"synthetic-live-test-token-123456","dry_run":true}),profiles:json!({"WS":{}}),exclusions:vec![]};
        let (c,p,text)=s.validate().unwrap();let policy=p["WS"].clone();let mut ctl=Controller::new(c,p,text,Arc::new(Metrics::new()));
        let key=("192.0.2.10:443".parse().unwrap(),"192.0.2.20:40000".parse().unwrap());let cookie=[1,2];let a=Account{email:"EXEMPT".into(),tag:"WS".into()};
        let _id=ctl.user(&a).unwrap();ctl.flows.insert(key,Flow{user:a.clone(),cookie,dev:"eth0".into(),handle:1});ctl.observed.insert(key,(cookie,a.clone()));ctl.next=2;assert_eq!(ctl.users[&a].policy,policy);
        (ctl,s,key,HashMap::from([(key,cookie)]),a)
    }
    #[test]fn active_exclusion_removes_existing_class(){let(mut ctl,mut s,key,live,a)=fixture();s.revision=2;s.exclusions.push(a.email.clone());let(c,p,text)=s.validate().unwrap();ctl.apply_inner(c,p,text,&live).unwrap();assert!(!ctl.flows.contains_key(&key));assert!(!ctl.users.contains_key(&a));assert!(ctl.observed.contains_key(&key));assert!(!ctl.allowed(&a));}
    #[test]fn profile_update_keeps_existing_flow(){let(mut ctl,mut s,key,live,a)=fixture();s.revision=2;s.profiles["WS"]=json!({"speed_client":25,"speed_client_min":5});let(c,p,text)=s.validate().unwrap();ctl.apply_inner(c,p,text,&live).unwrap();assert!(ctl.flows.contains_key(&key));assert_eq!(ctl.users[&a].policy.peak,25000);assert_eq!(ctl.users[&a].shape[0].ceil,25000);}
    #[test]fn inherited_speed_changes_live_without_remapping(){let(mut ctl,mut s,key,live,a)=fixture();let class=ctl.users[&a].id;let handle=ctl.flows[&key].handle;s.revision=2;s.settings["speed_client"]=json!(25);s.settings["speed_client_min"]=json!(5);let(c,p,text)=s.validate().unwrap();ctl.apply_inner(c,p,text,&live).unwrap();assert_eq!(ctl.users[&a].id,class);assert_eq!(ctl.flows[&key].handle,handle);assert_eq!(ctl.users[&a].rate,5000);assert!(ctl.users[&a].shape.iter().all(|v|v.ceil==25000));s.revision=3;s.settings["speed_client"]=json!(8);s.settings["speed_client_min"]=json!(2);let(c,p,text)=s.validate().unwrap();ctl.apply_inner(c,p,text,&live).unwrap();assert_eq!(ctl.users[&a].rate,2000);assert!(ctl.users[&a].shape.iter().all(|v|v.ceil==8000));}
    #[test]fn deleting_profile_unmaps_active_socket(){let(mut ctl,mut s,key,live,a)=fixture();s.revision=2;s.profiles=json!({});let(c,p,text)=s.validate().unwrap();ctl.apply_inner(c,p,text,&live).unwrap();assert!(!ctl.flows.contains_key(&key));assert!(!ctl.users.contains_key(&a));}
    #[test]fn mixed_identity_including_exempt_is_fail_open(){let(mut ctl,_,key,live,_)=fixture();let e=Event{email:"other".into(),tag:"UNMANAGED".into(),source:key.1.to_string(),local:key.0.to_string()};assert!(!ctl.event(e,&live).unwrap());assert!(!ctl.flows.contains_key(&key));assert_eq!(ctl.shared.get(&key),Some(&[1,2]));}
}
