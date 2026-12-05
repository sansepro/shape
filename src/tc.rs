//! Native RTNETLINK with compatibility tc-batch and optional TC-BPF.
use crate::{config::Config,diag::Key,native::Native,bpf::Bpf};
use anyhow::{bail,Context,Result};
use serde::{Deserialize,Serialize};
use serde_json::Value;
use std::{collections::{HashMap,HashSet},fs,io::{Read,Write},net::IpAddr,os::unix::fs::OpenOptionsExt,path::Path,process::{Command,Stdio},time::{Duration,Instant}};
pub const IFBS:[&str;2]=["shape-up","shape-down"];
pub const DIRS:[&str;2]=["ingress","egress"];
const OWNER:&str="shape";
const STATE:&str="/data/interfaces.json";

const PREFS:[(&str,u32);2]=[("ip",49150),("ipv6",49151)];
fn run(prog:&str,args:&[&str])->Result<String>{let o=Command::new(prog).args(args).output().with_context(||format!("run {prog}"))?;if !o.status.success(){bail!("{prog} failed: {}",String::from_utf8_lossy(&o.stderr).trim())}Ok(String::from_utf8(o.stdout)?)}
fn json(prog:&str,args:&[&str])->Result<Vec<Value>>{Ok(serde_json::from_str(&run(prog,args)?)?)}
fn valid_dev(d:&str)->bool{!d.is_empty()&&d.len()<=15&&d.bytes().all(|b|b.is_ascii_alphanumeric()||b"_.:-".contains(&b))}
fn namespace()->Result<String>{Ok(fs::read_link("/proc/self/ns/net")?.to_string_lossy().into_owned())}
fn valid_cookie(s:&str)->bool{s.len()==32&&s.bytes().all(|b|b.is_ascii_hexdigit())}
fn new_cookie()->Result<String>{let mut b=[0u8;16];fs::File::open("/dev/urandom")?.read_exact(&mut b)?;Ok(b.iter().map(|v|format!("{v:02x}")).collect::<Vec<_>>().join(""))}
#[derive(Debug)]struct Redirect{pref:u32,protocol:String,kind:String,handle:u32,cookie:String}
fn filter_handle(v:&Value)->Option<u32>{v.as_u64().and_then(|v|u32::try_from(v).ok()).or_else(||u32::from_str_radix(v.as_str()?.trim_start_matches("0x"),16).ok())}
fn redirect(v:&Value)->Option<Redirect>{if v["chain"].as_u64().unwrap_or(0)!=0{return None}let pref=u32::try_from(v["pref"].as_u64()?).ok()?;let protocol=v["protocol"].as_str()?;if !PREFS.contains(&(protocol,pref)){return None}let kind=v["kind"].as_str()?;let h=filter_handle(&v["handle"]).or_else(||filter_handle(&v["options"]["handle"]))?;if h==0{return None}let cookie=v["cookie"].as_str().or_else(||{let a=v["options"]["actions"].as_array()?;if a.len()!=1||a[0]["kind"]!="mirred"{return None}a[0]["cookie"].as_str()}).filter(|c|valid_cookie(c)&&matches!(kind,"flower"|"bpf")).unwrap_or("").to_ascii_lowercase();Some(Redirect{pref,protocol:protocol.into(),kind:kind.into(),handle:h,cookie})}
#[derive(Serialize,Deserialize)]struct Journal{namespace:String,devices:HashSet<String>,#[serde(default)]cookie:String}
pub struct Tc { pub dry:bool, devices:HashSet<String>, routes:HashMap<(IpAddr,IpAddr),(String,Instant)>, owned:bool, cookie:String, pub pending:Vec<String>, stats_backend: String, native:Option<Native>, bpf:Option<Bpf>, network_mode:String, classifier_mode:String }
impl Tc {
    pub fn new(c:&Config)->Self{Self{dry:c.dry,devices:HashSet::new(),routes:HashMap::new(),owned:false,cookie:String::new(),pending:Vec::new(),stats_backend:c.stats_backend.clone(),native:None,bpf:None,network_mode:c.network_backend.clone(),classifier_mode:c.classifier_backend.clone()}}
    pub fn fallback(&mut self)->bool{if self.bpf.is_some()&&self.classifier_mode=="auto"{self.classifier_mode="flower".into();return true}if self.native.is_some()&&self.network_mode=="auto"&&self.classifier_mode!="ebpf"{self.network_mode="tc".into();return true}false}
    pub fn backend(&self)->&str{if self.native.is_some(){"netlink"}else{"tc-batch"}}
    pub fn classifier(&self)->&str{if self.bpf.is_some(){"ebpf"}else{"flower"}}
    fn cmd(&self,prog:&str,args:&[&str])->Result<()> {if let Some(n)=&self.native{if prog=="ip"{n.ip(args)}else{n.tc(args)}}else{run(prog,args).map(|_|())}}
    fn query(&self,prog:&str,args:&[&str])->Result<Vec<Value>>{if let Some(n)=&self.native{n.query(prog,args)}else{json(prog,args)}}
    fn save(&self)->Result<()>{fs::create_dir_all("/data")?;let p=format!("{STATE}.tmp");let mut f=fs::OpenOptions::new().create(true).truncate(true).write(true).mode(0o600).open(&p)?;serde_json::to_writer(&mut f,&Journal{namespace:namespace()?,devices:self.devices.clone(),cookie:self.cookie.clone()})?;f.sync_all()?;fs::rename(p,STATE)?;fs::File::open("/data")?.sync_all()?;Ok(())}
    fn owner_alias(&self)->String{if self.cookie.is_empty(){OWNER.into()}else{format!("{OWNER}:{}",self.cookie)}}
    fn exists_owned(&self,d:&str)->Result<bool>{let all=self.query("ip",&["-j","link","show"])?;if let Some(v)=all.iter().find(|v|v["ifname"].as_str()==Some(d)){if v["ifalias"].as_str()!=Some(self.owner_alias().as_str()){bail!("{d}: interface exists, not owned by shape")};Ok(true)}else{Ok(false)}}
    pub fn setup(&mut self,c:&Config)->Result<()> {
        if !matches!(self.network_mode.as_str(),"auto"|"netlink"|"tc")||!matches!(self.classifier_mode.as_str(),"auto"|"flower"|"ebpf"){bail!("invalid network_backend or classifier_backend")}
        self.native=if self.network_mode=="tc"{None}else{match Native::new(){Ok(n)=>Some(n),Err(e) if self.network_mode=="auto"=>{eprintln!("native networking unavailable: {e:#}; tc fallback");None},Err(e)=>return Err(e)}};
        let result=self.setup_inner(c);
        if let Err(e)=result{if self.network_mode=="auto"&&self.native.is_some()&&self.classifier_mode!="ebpf"{eprintln!("native setup failed: {e:#}; trying tc fallback");self.cleanup()?;self.native=None;self.bpf=None;self.network_mode="tc".into();return self.setup_inner(c)}return Err(e)}Ok(())
    }
    fn setup_inner(&mut self,c:&Config)->Result<()> {
        if !matches!(self.stats_backend.as_str(),"auto"|"netlink"|"tc"){bail!("stats_backend must be auto, netlink or tc")}
        let journal=if Path::new(STATE).exists(){Some(serde_json::from_slice::<Journal>(&fs::read(STATE)?)?)}else{None};
        let ns=namespace()?;
        let matching=journal.as_ref().filter(|j|j.namespace==ns);
        if let Some(j)=matching{if j.devices.iter().any(|d|!valid_dev(d))||(!j.cookie.is_empty()&&!valid_cookie(&j.cookie)){bail!("invalid ownership journal")};self.devices=j.devices.clone();self.cookie=j.cookie.clone();}
        for d in IFBS{if self.exists_owned(d)?&&matching.is_none(){bail!("orphan {d}: manual inspection required")}}
        if matching.is_some(){self.owned=true;self.cleanup()?;}
        self.owned=true;self.cookie=new_cookie()?;
        if self.classifier_mode=="ebpf"&&self.native.is_none(){bail!("ebpf requires native networking")}
        if self.native.is_some()&&self.classifier_mode!="flower"{match Bpf::load(c.max_flows){Ok(b)=>self.bpf=Some(b),Err(e) if self.classifier_mode=="auto"=>eprintln!("eBPF unavailable; using flower: {e:#}"),Err(e)=>return Err(e)}}
        if self.dry{return Ok(())}self.save()?;
        for d in IFBS{
            self.cmd("ip",&["link","add","name",d,"type","ifb"])?;
            if let Err(e)=self.cmd("ip",&["link","set","dev",d,"alias",&self.owner_alias()]){let _=self.cmd("ip",&["link","del","dev",d]);return Err(e)}
            self.cmd("ip",&["link","set","dev",d,"up"])?;
            self.pending.extend([format!("qdisc add dev {d} root handle 1: htb default fffe"),format!("class add dev {d} parent 1: classid 1:1 htb rate {}kbit ceil {}kbit",c.max,c.max),format!("class add dev {d} parent 1:1 classid 1:fffe htb rate 1kbit ceil {}kbit prio 1",c.max),format!("qdisc add dev {d} parent 1:fffe fq_codel")]);
        }self.flush()?;
        if let (Some(n),Some(b))=(&self.native,&self.bpf){let result=(||{for d in IFBS{for (proto,pref) in PREFS{n.bpf_filter(d,0x10000,proto,pref,b.classify,None,None)?;}}Ok::<(),anyhow::Error>(())})();if let Err(e)=result{if self.classifier_mode!="auto"{return Err(e)}eprintln!("eBPF attach failed; switching to flower: {e:#}");self.cleanup()?;self.bpf=None;self.classifier_mode="flower".into();return self.setup_inner(c)}}Ok(())
    }
    pub fn flush(&mut self)->Result<()> {if self.dry||self.pending.is_empty(){self.pending.clear();return Ok(())}let ops=std::mem::take(&mut self.pending);let ops=self.guard_deletes(ops)?;if ops.is_empty(){return Ok(())}if let Some(n)=&self.native{for op in ops{let args:Vec<_>=op.split_whitespace().collect();if args.first()==Some(&"map"){let k=(args[2].parse()?,args[3].parse()?);self.bpf.as_ref().context("missing BPF map")?.update(&k,args[4].parse()?,args[1]=="add")?;}else{n.tc(&args)?;}}return Ok(())}let input=ops.join("\n")+"\n";let mut child=Command::new("tc").args(["-batch","-"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn()?;let wrote=child.stdin.take().context("missing tc stdin")?.write_all(input.as_bytes());let status=child.wait()?;wrote?;if !status.success(){bail!("tc batch partially failed; stopping and cleaning owned rules")};Ok(())}
    pub fn cleanup(&mut self)->Result<()> {
        self.pending.clear();if !self.owned{return Ok(())}
        // The priority is not ownership. Delete only individual marked redirects.
        // A legacy journal cannot prove ownership: refuse ambiguous recovery.
        let mut failed=false;
        for d in &self.devices {
            let links=self.query("ip",&["-j","link","show"])?;if !links.iter().any(|v|v["ifname"].as_str()==Some(d.as_str())){continue}
            let qs=self.query("tc",&["-j","qdisc","show","dev",d])?;if !qs.iter().any(|v|v["kind"]=="clsact"){continue}
            for dir in DIRS{if self.cookie.is_empty()&&self.query("tc",&["-j","filter","show","dev",d,dir])?.iter().any(|v|matches!(v["pref"].as_u64(),Some(49150)|Some(49151))){bail!("legacy journal contains unmarked filters on {d} {dir}; manual inspection required")};for rule in self.redirects(d,dir)?{if self.cookie.is_empty()||rule.cookie!=self.cookie{continue}let pref=rule.pref.to_string();let handle=format!("0x{:x}",rule.handle);if self.cmd("tc",&["filter","del","dev",d,dir,"protocol",&rule.protocol,"pref",&pref,"handle",&handle,&rule.kind]).is_err(){failed=true;}}}
        }
        if failed{bail!("cannot clean all owned redirects; preserving journal and IFBs for recovery")}
        for d in IFBS{if self.exists_owned(d)?{self.cmd("ip",&["link","del","dev",d])?;}}
        self.devices.clear();self.routes.clear();self.bpf=None;if Path::new(STATE).exists(){fs::remove_file(STATE)?;}self.owned=false;Ok(())
    }
    fn redirects(&self,d:&str,dir:&str)->Result<Vec<Redirect>>{
        let v=self.query("tc",&["-j","filter","show","dev",d,dir])?;Ok(v.iter().filter_map(redirect).collect())
    }
    fn guard_deletes(&self,ops:Vec<String>)->Result<Vec<String>>{
        // Snapshot once per affected hook, then simulate the ordered batch.
        // This also handles add/delete/reuse of a handle within one batch.
        let mut cache:HashMap<(String,String),Vec<Redirect>>=HashMap::new();
        for op in &ops{let a:Vec<_>=op.split_whitespace().collect();if a.starts_with(&["filter","del","dev"])&&a.get(4).is_some_and(|v|DIRS.contains(v)){let key=(a[3].to_owned(),a[4].to_owned());if !cache.contains_key(&key){cache.insert(key,self.redirects(a[3],a[4])?);}}}
        let mut out=Vec::with_capacity(ops.len());
        for op in ops{let a:Vec<_>=op.split_whitespace().collect();if a.first()==Some(&"filter")&&a.get(4).is_some_and(|v|DIRS.contains(v)){
            let key=(a[3].to_owned(),a[4].to_owned());if let Some(rules)=cache.get_mut(&key){let pref=a[8].parse::<u32>()?;let handle=u32::from_str_radix(a[10].trim_start_matches("0x"),16)?;let protocol=a[6];
                let i=rules.iter().position(|r|r.pref==pref&&r.protocol==protocol&&r.handle==handle);
                if a[1]=="del"{let Some(i)=i else{continue};if rules[i].kind!="flower"||rules[i].cookie!=self.cookie{continue}rules.remove(i);}
                else if a[1]=="add"&&i.is_none(){rules.push(Redirect{pref,protocol:protocol.into(),kind:"flower".into(),handle,cookie:self.cookie.clone()});}
            }
        }out.push(op);}Ok(out)
    }
    pub fn route(&mut self,k:&Key,c:&Config)->Result<String>{let key=(k.0.ip(),k.1.ip());if let Some((d,t))=self.routes.get(&key){if t.elapsed()<Duration::from_secs(30){return Ok(d.clone())}}
        let local=key.0.to_string();let remote=key.1.to_string();let family=if key.1.is_ipv4(){"-4"}else{"-6"};let r=self.query("ip",&[family,"-j","route","get",&remote,"from",&local])?;let d=r.first().and_then(|v|v["dev"].as_str()).context("no route interface")?;
        if !valid_dev(d)||d=="lo"||IFBS.contains(&d)|| (c.interface!="auto"&&!c.interface.split(',').any(|v|v.trim()==d)){bail!("loopback or excluded route interface")}
        if self.routes.len()>=4096{self.routes.clear()}self.routes.insert(key,(d.to_owned(),Instant::now()));Ok(d.to_owned())
    }
    pub fn attach(&mut self,d:&str)->Result<()> {if self.dry||self.devices.contains(d){return Ok(())}let qs=self.query("tc",&["-j","qdisc","show","dev",d])?;let cls=qs.iter().any(|v|v["kind"]=="clsact");if !cls&&qs.iter().any(|v|v["kind"]=="ingress"){bail!("existing ingress qdisc incompatible")}
        if cls{for dir in DIRS{let f=self.query("tc",&["-j","filter","show","dev",d,dir])?;if f.iter().any(|v|matches!(v["pref"].as_u64(),Some(49150)|Some(49151))){bail!("reserved filter priority in use")}}}else{self.cmd("tc",&["qdisc","add","dev",d,"clsact"])?;}
        self.devices.insert(d.into());self.save()?;
        if let (Some(n),Some(b))=(&self.native,&self.bpf){for i in 0..2{for (proto,pref) in PREFS{n.bpf_filter(d,if i==0{0xfffffff2}else{0xfffffff3},proto,pref,b.redirect,Some(IFBS[i]),Some(&self.cookie))?;}}}Ok(())
    }
    pub fn class(&mut self,dir:usize,id:u16,rate:u64,ceil:u64,op:&str){if self.dry{return}let d=IFBS[dir];self.pending.push(format!("class {op} dev {d} parent 1:1 classid 1:{id:x} htb rate {rate}kbit ceil {ceil}kbit prio 0 quantum 1514"));if op=="add"{self.pending.push(format!("qdisc add dev {d} parent 1:{id:x} fq_codel"))}}
    pub fn delete_class(&mut self,id:u16){if !self.dry{for d in IFBS{self.pending.push(format!("class del dev {d} classid 1:{id:x}"));}}}
    pub fn filters(&mut self,k:&Key,d:&str,handle:u32,id:u16,add:bool){if self.dry{return}if self.bpf.is_some(){self.pending.push(format!("map {} {} {} {}",if add{"add"}else{"del"},k.0,k.1,id));return}let (proto,pref)=if k.0.is_ipv4(){PREFS[0]}else{PREFS[1]};for i in 0..2{let (src,dst)=if i==0{(k.1,k.0)}else{(k.0,k.1)};let v=IFBS[i];let direction=DIRS[i];let m=format!("skip_hw ip_proto tcp src_ip {} dst_ip {} src_port {} dst_port {}",src.ip(),dst.ip(),src.port(),dst.port());let base=format!("protocol {proto} pref {pref} handle 0x{handle:x} flower");if add{self.pending.push(format!("filter add dev {v} parent 1: {base} {m} classid 1:{id:x}"));self.pending.push(format!("filter add dev {d} {direction} {base} {m} action mirred egress redirect dev {v} cookie {}",self.cookie));}else{self.pending.push(format!("filter del dev {d} {direction} {base}"));self.pending.push(format!("filter del dev {v} parent 1: {base}"));}}}
    pub fn verify(&mut self,classes:&[(u16,u64,[u64;2])],flows:&[(Key,String,u32,u16)],max:u64)->Result<()> {let ids:Vec<u16>=classes.iter().map(|x|x.0).collect();
        if self.dry{return Ok(())}for i in 0..2{if !self.exists_owned(IFBS[i])?{bail!("owned IFB missing")};let stat=self.counters(i,&ids)?;if !stat.contains_key(&1)||!stat.contains_key(&65534)||ids.iter().any(|id|!stat.contains_key(id)){bail!("HTB classes missing")}}
        // Native dumps are also used to verify tc-batch when NETLINK_ROUTE is available.
        let fallback;if self.native.is_none(){fallback=Native::new().ok();}else{fallback=None}let Some(n)=self.native.as_ref().or(fallback.as_ref())else{return Ok(())};
        for i in 0..2{let d=IFBS[i];let actual=n.list(d,42,0)?;let actual:HashMap<u64,&Value>=actual.iter().filter_map(|v|Some((v["handle"].as_u64()?,v))).collect();let mut want=classes.to_vec();want.push((1,max,[max,max]));want.push((65534,1,[max,max]));for (id,rate,ceil) in want{if !actual.get(&((0x10000|id as u32) as u64)).is_some_and(|v|v["rate_kbit"].as_u64()==Some(rate)&&v["ceil_kbit"].as_u64()==Some(ceil[i])){bail!("HTB class absent or rate changed: {d} 1:{id:x}")}}
        let qs=n.list(d,38,0)?;if !qs.iter().any(|v|v["kind"]=="htb"&&v["handle"].as_u64()==Some(0x10000)){bail!("HTB root missing")};let leaves:HashSet<u64>=qs.iter().filter(|v|v["kind"]=="fq_codel").filter_map(|v|v["parent"].as_u64()).collect();for id in ids.iter().copied().chain(std::iter::once(65534)){if !leaves.contains(&((0x10000|id as u32) as u64)){bail!("fq_codel missing: {d} 1:{id:x}")}}}
        let mut expected:HashMap<(String,u32),HashSet<(u32,u32)>>=HashMap::new();for d in &self.devices{for p in [0xfffffff2,0xfffffff3]{let e=expected.entry((d.clone(),p)).or_default();if self.bpf.is_some(){e.extend([(49150,1),(49151,1)]);}}}for d in IFBS{let e=expected.entry((d.to_owned(),0x10000)).or_default();if self.bpf.is_some(){e.extend([(49150,1),(49151,1)]);}}
        for (k,d,h,_) in flows{let pref=if k.0.is_ipv4(){49150}else{49151};for i in 0..2{let par=if i==0{0xfffffff2}else{0xfffffff3};let h=if self.bpf.is_some(){1}else{*h};expected.entry((d.clone(),par)).or_default().insert((pref,h));expected.entry((IFBS[i].to_owned(),0x10000)).or_default().insert((pref,h));}}
        for ((dev,par),want) in expected{let got:HashSet<(u32,u32)>=n.list(&dev,46,par)?.iter().filter_map(|v|{if v["chain"].as_u64().unwrap_or(0)!=0||(!IFBS.contains(&dev.as_str())&&v["cookie"].as_str()!=Some(self.cookie.as_str())){return None}let p=v["pref"].as_u64()? as u32;let h=v["handle"].as_u64()? as u32;if !matches!(p,49150|49151)||h==0{return None}Some((p,h))}).collect();if want!=got{bail!("classifier state differs on {dev}")}}
        if let Some(b)=&self.bpf{for (k,_,_,id) in flows{if !b.contains(k,*id){bail!("missing BPF map entry")}}}Ok(())
    }
    pub fn counters(&mut self,dir:usize,ids:&[u16])->Result<HashMap<u16,u64>> {if self.stats_backend!="tc"{let stats=crate::rtnl::counters(IFBS[dir]).and_then(|v|{if ids.iter().any(|id|!v.contains_key(id)){bail!("HTB leaf statistics missing")};Ok(v)});match stats{Ok(v)=>return Ok(v),Err(e) if self.stats_backend=="auto"=>{eprintln!("RTNETLINK stats unavailable ({e:#}); using tc statistics");self.stats_backend="tc".into();},Err(e)=>return Err(e)}}let s=run("tc",&["-s","class","show","dev",IFBS[dir]])?;Ok(parse_counters(&s))}
}
fn parse_counters(s:&str)->HashMap<u16,u64>{let mut out=HashMap::new();let mut id=None;for l in s.lines(){let p:Vec<&str>=l.split_whitespace().collect();if p.first()==Some(&"class"){id=if p.get(1)==Some(&"htb"){p.get(2).and_then(|x|x.strip_prefix("1:")).and_then(|x|u16::from_str_radix(x,16).ok())}else{None}}else if p.first()==Some(&"Sent"){if let(Some(i),Some(n))=(id.take(),p.get(1).and_then(|x|x.parse::<u64>().ok())){out.insert(i,n);}}}out}
#[cfg(test)]mod tests{use super::*;#[test]fn counters(){assert_eq!(parse_counters("class htb 1:10 parent 1:1\n Sent 12345 bytes 8 pkt\nclass htb 1:11 parent 1:1\n Sent 9 bytes 1 pkt").get(&16),Some(&12345));}}

#[cfg(test)]mod ownership_tests{use super::*;use serde_json::json;#[test]fn cookie_not_priority(){let c="0123456789abcdef0123456789abcdef";let own=json!({"kind":"flower","pref":49150,"protocol":"ip","handle":16,"cookie":c});let foreign=json!({"kind":"flower","pref":49150,"protocol":"ip","options":{"handle":"0x11","actions":[{"kind":"mirred","cookie":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]}});let unmarked=json!({"kind":"bpf","pref":49150,"protocol":"ip","handle":1});assert_eq!(redirect(&own).unwrap().cookie,c);assert_ne!(redirect(&foreign).unwrap().cookie,c);assert!(redirect(&unmarked).unwrap().cookie.is_empty());assert_eq!(redirect(&foreign).unwrap().handle,17);}}
