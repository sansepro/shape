//! Per-direction mode state and transition logic.
mod congestion;
mod quota;
#[cfg(test)] mod tests;
use crate::config::{Policy,ShapeMode};
use serde::{Deserialize,Serialize};
use std::collections::VecDeque;
#[derive(Clone,Copy,PartialEq,Eq,Debug,Serialize,Deserialize)]
pub enum Mode{Normal,Ramp,Limited,Recovery}
#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Shape {
    pub ceil:u64,pub mode:Mode,pub measured:f64,pub average:f64,pub hot:f64,
    quiet:f64,progress:f64,from:u64,quota:u64,
    #[serde(default)]quota_elapsed:f64,#[serde(default)]quota_timed:bool,#[serde(skip)]quota_clock:Option<f64>,#[serde(skip)]quota_skip_sample:bool,
    #[serde(skip)]last:Option<(f64,u64)>,#[serde(skip)]window:VecDeque<(f64,f64)>,#[serde(skip)]window_time:f64,#[serde(skip)]window_sum:f64,
}
impl Shape {
    pub fn new(peak:u64)->Self{Self{ceil:peak,mode:Mode::Normal,measured:0.,average:0.,hot:0.,quiet:0.,progress:0.,from:peak,quota:0,quota_elapsed:0.,quota_timed:false,quota_clock:None,quota_skip_sample:false,last:None,window:VecDeque::new(),window_time:0.,window_sum:0.}}
    pub fn detach(&mut self){self.last=None;self.clear_window();self.measured=0.;self.average=0.;self.quiet=0.;}
    pub fn valid_for(&self,p:&Policy)->bool{self.ceil>=p.min&&self.ceil<=p.peak&&self.from>=p.min&&self.from<=p.peak&&self.hot.is_finite()&&self.hot>=0.&&self.quiet.is_finite()&&self.quiet>=0.&&self.progress.is_finite()&&self.progress>=0.&&(self.mode!=Mode::Limited||self.ceil==p.min)&&(self.mode!=Mode::Normal||self.ceil==p.peak)&&p.enabled()&&(p.mode!=ShapeMode::Quota||(self.quota_elapsed.is_finite()&&self.quota_elapsed>=0.&&self.quota_elapsed<p.quota_window&&(self.mode==Mode::Normal||(self.quota_timed&&self.mode==Mode::Limited&&self.progress<p.quota_penalty))))}
    fn clear_window(&mut self){self.window.clear();self.window_time=0.;self.window_sum=0.;}
    fn avg(&mut self,dt:f64,p:&Policy){if p.average==0.{self.clear_window();self.average=self.measured;return}self.window.push_back((dt,self.measured));self.window_time+=dt;self.window_sum+=dt*self.measured;while self.window_time>p.average{let excess=self.window_time-p.average;let Some(front)=self.window.front_mut()else{break};let remove=if front.0<=excess+1e-9{front.0}else{excess};self.window_time-=remove;self.window_sum-=remove*front.1;if remove>=front.0{self.window.pop_front();}else{front.0-=remove;break}}if self.window.is_empty(){self.clear_window()}self.average=if self.window_time>0.{self.window_sum.max(0.)/self.window_time}else{self.measured};}
    pub fn preview(&self,now:f64,bytes:u64,max_gap:f64)->Option<f64>{let (then,old)=self.last?;let dt=now-then;if dt<=0.||dt>max_gap||bytes<old{return None}Some((bytes-old) as f64*8./(dt*1000.))}
    pub fn pending(&self,p:&Policy)->bool{p.enabled()&&(self.mode!=Mode::Normal||if p.mode==ShapeMode::Quota{self.quota_pending()}else{self.hot>0.})}
    // Missing counters must not erase already-accounted quota or its baseline.
    // An interval overlapping a penalty is excluded because its packet timestamps are unknown.
    pub fn missing(&mut self,now:f64,p:&Policy){
        if p.mode==ShapeMode::Quota&&p.enabled(){if self.advance_quota(now,p){self.quota_skip_sample=true;}self.clear_window();self.measured=0.;self.average=0.;}else{self.detach();}
    }
    pub fn resume(&mut self,age:f64,p:&Policy){
        if p.mode==ShapeMode::Quota{self.resume_quota(age,p);return}
        if !p.enabled(){return}
        let age=age.max(0.);
        self.hot=(self.hot-age*p.decay).max(0.);
        if self.mode==Mode::Normal{if age>=p.recovery{self.hot=0.;}return}
        let was_recovery=self.mode==Mode::Recovery;
        if !was_recovery&&age>=p.recovery{self.mode=Mode::Recovery;self.from=self.ceil;self.progress=0.;self.hot=0.;}
        if self.mode==Mode::Recovery{let dt=if was_recovery{age}else{(age-p.recovery).max(0.)};self.progress+=dt;let f=if p.recovery_ramp==0.{1.}else{(self.progress/p.recovery_ramp).min(1.)};self.ceil=(self.from as f64+(p.peak-self.from) as f64*f).round() as u64;if f>=1.{*self=Self::new(p.peak);}}
        else{self.quiet=age.min(p.recovery);}
    }
    #[cfg(test)]
    pub fn sample(&mut self,now:f64,bytes:u64,p:&Policy,max_gap:f64,load:f64){self.sample_with_budget(now,bytes,p,max_gap,load,u64::MAX,&mut 0.,1);}
    pub fn sample_with_budget(&mut self,now:f64,bytes:u64,p:&Policy,max_gap:f64,load:f64,channel:u64,reserved:&mut f64,candidates:usize){
        let penalized=self.advance_quota(now,p)||self.quota_skip_sample;
        let Some((then,old))=self.last else{self.last=Some((now,bytes));self.quota_skip_sample=false;return};let dt=now-then;
        if dt<=0.{return}
        self.last=Some((now,bytes));self.quota_skip_sample=false;
        if bytes<old||dt>max_gap&&p.mode!=ShapeMode::Quota{self.clear_window();self.measured=0.;self.average=0.;self.quiet=0.;if p.mode==ShapeMode::Quota&&!penalized{self.age_window(dt,p);}return}
        self.measured=(bytes-old) as f64*8./(dt*1000.);self.avg(dt,p);
        if !p.enabled(){self.ceil=p.peak;return}
        if p.mode==ShapeMode::Quota{if !penalized{self.count_quota(dt,bytes-old,p);}return}
        let congested=load>=p.congestion;let idle=self.measured<=p.min as f64*p.idle;
        let high=match p.mode{ShapeMode::Adaptive=>self.average>=p.peak as f64*p.threshold,ShapeMode::Hybrid=>congested&&self.average>=p.peak as f64*p.threshold,ShapeMode::Congestion=>congested&&self.average>=p.min as f64*p.threshold,_=>false};
        let channel_mode=congestion::channel_mode(p);
        // Budget actual increments, not full maximums: a single account whose
        // peak is the channel capacity must still be able to recover partially.
        let allowance=congestion::share(congestion::available(p,load,channel,*reserved),candidates);
        let relieved=channel_mode&&allowance>0;
        if self.mode==Mode::Normal {
            self.hot=if high{(self.hot+dt).min(p.trigger)}else{(self.hot-dt*p.decay).max(0.)};
            self.quiet=if idle{self.quiet+dt}else{0.};
            if self.quiet>=p.recovery{self.hot=0.;}
            if high&&self.hot>=p.trigger{self.mode=Mode::Ramp;self.progress=0.;self.from=self.ceil;self.quiet=0.;}
            return
        }
        if self.mode==Mode::Recovery {
            if channel_mode&&!idle {
                if !relieved {
                    self.hot=if high{(self.hot+dt).min(p.trigger)}else{(self.hot-dt*p.decay).max(0.)};
                    if self.hot>=p.trigger&&high{self.mode=Mode::Ramp;self.from=self.ceil;self.progress=0.;self.quiet=0.;self.hot=0.;}
                    return
                }
                self.hot=0.;
                *reserved+=self.recovery_step(dt,p,allowance) as f64;
            }else{self.recovery_step(dt,p,u64::MAX);}
            return
        }
        self.quiet=if idle||relieved{self.quiet+dt}else{0.};
        if self.quiet>=p.recovery{
            self.mode=Mode::Recovery;self.progress=0.;self.from=self.ceil;self.hot=0.;self.quota=0;
            if p.recovery_ramp==0.{if channel_mode&&!idle{*reserved+=self.recovery_step(0.,p,allowance) as f64;}else{self.recovery_step(0.,p,u64::MAX);}}
            return
        }
        if self.mode==Mode::Ramp{self.progress+=dt;let f=(self.progress/p.ramp).min(1.);self.ceil=(self.from as f64-(self.from-p.min) as f64*f).round() as u64;if f>=1.{self.mode=Mode::Limited;self.ceil=p.min;}}
    }
    fn recovery_step(&mut self,dt:f64,p:&Policy,allowance:u64)->u64{
        let before=self.ceil;
        let next_progress=self.progress+dt;
        let fraction=if p.recovery_ramp==0.{1.}else{(next_progress/p.recovery_ramp).min(1.)};
        let desired=(self.from as f64+(p.peak-self.from) as f64*fraction).round() as u64;
        self.ceil=desired.min(before.saturating_add(allowance)).max(before);
        let increment=self.ceil-before;
        if self.ceil>=p.peak{let last=self.last;*self=Self::new(p.peak);self.last=last;}
        else if self.ceil<desired&&p.recovery_ramp>0.&&p.peak>self.from{
            self.progress=self.ceil.saturating_sub(self.from) as f64/(p.peak-self.from) as f64*p.recovery_ramp;
        }else{self.progress=next_progress;}
        increment
    }

}
