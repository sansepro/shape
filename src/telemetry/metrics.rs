use std::{sync::{Mutex,atomic::{AtomicU64,Ordering}},time::{Instant,Duration}};
pub struct Report {pub accounts_ready:bool,pub account_request:u64,pub at:Instant,pub ok:bool,pub status:String,pub accounts:Vec<crate::managed::wire::AccountRow>,pub summary:Option<crate::managed::wire::Summary>,pub inbounds:Vec<crate::managed::wire::Inbound>,pub flows:String,pub prometheus:String}
pub struct Metrics {pub remote_accounts:AtomicU64,pub account_request:AtomicU64,pub local_accounts_until:AtomicU64,pub profiles:Mutex<String>,pub revision:AtomicU64,pub http_busy:AtomicU64,pub history:Mutex<std::collections::VecDeque<serde_json::Value>>,pub received:AtomicU64,pub queue_dropped:AtomicU64,pub queue_depth:AtomicU64,pub queue_high_water:AtomicU64,pub rejected:AtomicU64,pub report:Mutex<Report>}
impl Metrics{pub fn new()->Self{Self{remote_accounts:AtomicU64::new(0),account_request:AtomicU64::new(0),local_accounts_until:AtomicU64::new(0),profiles:Mutex::new("{}".into()),revision:AtomicU64::new(0),http_busy:AtomicU64::new(0),history:Mutex::new(std::collections::VecDeque::new()),received:AtomicU64::new(0),queue_dropped:AtomicU64::new(0),queue_depth:AtomicU64::new(0),queue_high_water:AtomicU64::new(0),rejected:AtomicU64::new(0),report:Mutex::new(Report{accounts_ready:false,account_request:0,at:Instant::now(),ok:false,status:"{}".into(),accounts:vec![],summary:None,inbounds:vec![],flows:"{}".into(),prometheus:String::new()})}}pub fn history_json(&self)->String{serde_json::to_string(&*self.history.lock().unwrap()).unwrap_or_else(|_|"[]".into())}pub fn record(&self,v:serde_json::Value){let mut h=self.history.lock().unwrap();if h.len()>=360{h.pop_front();}h.push_back(v);}pub fn health(&self)->bool{let r=self.report.lock().unwrap();r.ok&&r.at.elapsed()<Duration::from_secs(30)}}
pub fn val(a:&AtomicU64)->u64{a.load(Ordering::Relaxed)}
pub fn inc(a:&AtomicU64){a.fetch_add(1,Ordering::Relaxed);}
pub fn label(s:&str)->String{s.replace('\\',"\\\\").replace('"',"\\\"").replace('\n',"\\n")}
#[derive(Default)]pub struct Latency{pub count:u64,pub sum:f64,pub max:f64,buckets:[u64;8]}
impl Latency{const BOUNDS:[f64;8]=[0.005,0.01,0.025,0.05,0.1,0.25,0.5,1.0];pub fn add(&mut self,t:f64){self.count+=1;self.sum+=t;self.max=self.max.max(t);for (i,b) in Self::BOUNDS.iter().enumerate(){if t<=*b{self.buckets[i]+=1}}}pub fn render(&self)->String{let mut s=String::from("# TYPE shape_classification_seconds histogram\n");for (i,b) in Self::BOUNDS.iter().enumerate(){s+=&format!("shape_classification_seconds_bucket{{le=\"{b}\"}} {}\n",self.buckets[i]);}s+=&format!("shape_classification_seconds_bucket{{le=\"+Inf\"}} {}\nshape_classification_seconds_sum {}\nshape_classification_seconds_count {}\n",self.count,self.sum,self.count);s}}
// Percent of one logical CPU; do not reset the baseline on frequent publishes.
#[derive(Default)]pub struct ProcessSample{last:Option<(Instant,u64)>,cpu:f64}
fn process_ticks(stat:&str)->Option<u64>{let (_,tail)=stat.rsplit_once(')')?;let mut a=tail.split_whitespace().skip(11);Some(a.next()?.parse::<u64>().ok()?.saturating_add(a.next()?.parse::<u64>().ok()?))}
impl ProcessSample {
    fn update(&mut self,now:Instant,ticks:Option<u64>,hz:f64)->f64 {
        let Some(ticks)=ticks else{return self.cpu};
        if !hz.is_finite()||hz<=0.{return self.cpu}
        if let Some((at,previous))=self.last {
            let elapsed=now.saturating_duration_since(at);
            if elapsed<Duration::from_secs(1){return self.cpu}
            if ticks<previous {self.cpu=0.;}else{self.cpu=(ticks-previous) as f64/hz/elapsed.as_secs_f64()*100.;}
        }
        self.last=Some((now,ticks));self.cpu
    }
    pub fn read(&mut self)->(f64,u64){
        let now=Instant::now();
        if self.last.is_none_or(|(at,_)|now.saturating_duration_since(at)>=Duration::from_secs(1)){
            let ticks=std::fs::read_to_string("/proc/self/stat").ok().and_then(|s|process_ticks(&s));
            self.update(now,ticks,unsafe{libc::sysconf(libc::_SC_CLK_TCK)} as f64);
        }
        let rss=std::fs::read_to_string("/proc/self/status").unwrap_or_default().lines().find_map(|s|s.strip_prefix("VmRSS:").and_then(|v|v.split_whitespace().next()?.parse::<u64>().ok())).unwrap_or(0)*1024;
        (self.cpu,rss)
    }
}
#[cfg(test)]mod cpu_tests {
    use super::*;
    #[test]fn rapid_reports_keep_baseline(){let mut p=ProcessSample::default();let t=Instant::now();assert_eq!(p.update(t,Some(100),100.),0.);for ms in [1,10,250,999]{assert_eq!(p.update(t+Duration::from_millis(ms),Some(101),100.),0.);}assert_eq!(p.update(t+Duration::from_secs(1),Some(150),100.),50.);assert_eq!(p.update(t+Duration::from_millis(1001),Some(151),100.),50.);assert_eq!(p.update(t+Duration::from_secs(2),Some(300),100.),150.);}
    #[test]fn invalid_sample_keeps_baseline(){let mut p=ProcessSample::default();let t=Instant::now();p.update(t,Some(100),100.);assert_eq!(p.update(t+Duration::from_secs(1),None,100.),0.);assert_eq!(p.update(t+Duration::from_secs(2),Some(200),100.),50.);assert_eq!(p.update(t+Duration::from_secs(3),Some(1),100.),0.);}
    #[test]fn proc_name_with_parens(){assert_eq!(process_ticks("12 (a ) b) S 0 0 0 0 0 0 0 0 0 0 12 23 0"),Some(35));assert_eq!(process_ticks("broken"),None);}
}

impl Report {pub fn users_json(&self)->String{let total=self.summary.as_ref().map(|s|s.users).unwrap_or(0);serde_json::json!({"total":total,"truncated":total>self.accounts.len() as u64,"accounts":self.accounts}).to_string()}}

#[derive(Default)]pub struct HostSample{last:Option<(Instant,u64,u64)>,cpu:f64,cores:u32}
impl HostSample {
    fn update(&mut self,now:Instant,cores:u32,total:u64,idle:u64){
        if let Some((at,t,i))=self.last{if now.saturating_duration_since(at)<Duration::from_secs(1){return}let d=total.saturating_sub(t);if d>0{self.cpu=100.*(1.-idle.saturating_sub(i).min(d) as f64/d as f64);}else if total<t{self.cpu=0.;}}
        self.last=Some((now,total,idle));self.cores=cores;
    }
    pub fn read(&mut self)->(u32,f64,u64,u64){
        let now=Instant::now();if self.last.is_none_or(|(at,_,_)|now.saturating_duration_since(at)>=Duration::from_secs(1)){
            if let Ok(stat)=std::fs::read_to_string("/proc/stat"){
                let cores=stat.lines().filter(|s|s.starts_with("cpu")&&s.as_bytes().get(3).is_some_and(|b|b.is_ascii_digit())).count() as u32;
                if let Some(line)=stat.lines().next(){if let Ok(ticks)=line.split_whitespace().skip(1).take(8).map(|v|v.parse::<u64>()).collect::<Result<Vec<_>,_>>(){if ticks.len()==8&&cores>0{self.update(now,cores,ticks.iter().sum(),ticks[3].saturating_add(ticks[4]));}}}
            }
        }
        let mem=std::fs::read_to_string("/proc/meminfo").unwrap_or_default();let get=|key:&str|mem.lines().find_map(|l|l.strip_prefix(key).and_then(|s|s.split_whitespace().next()?.parse::<u64>().ok())).unwrap_or(0)*1024;let total=get("MemTotal:");let available=get("MemAvailable:");(self.cores,self.cpu,total.saturating_sub(available),total)
    }
}
#[cfg(test)]mod host_cpu_tests{use super::*;#[test]fn rapid_host_reports_keep_baseline(){let mut h=HostSample::default();let t=Instant::now();h.update(t,2,100,50);h.update(t+Duration::from_millis(100),2,120,70);assert_eq!(h.cpu,0.);h.update(t+Duration::from_secs(1),2,300,150);assert_eq!(h.cpu,50.);h.update(t+Duration::from_millis(1001),2,301,150);assert_eq!(h.cpu,50.);}}
