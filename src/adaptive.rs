use crate::config::{Policy,ShapeMode};
use serde::{Deserialize,Serialize};
use std::collections::VecDeque;
#[derive(Clone,Copy,PartialEq,Eq,Debug,Serialize,Deserialize)]
pub enum Mode{Normal,Ramp,Limited,Recovery}
#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Shape {
    pub ceil:u64,pub mode:Mode,pub measured:f64,pub average:f64,pub hot:f64,
    quiet:f64,progress:f64,from:u64,quota:u64,
    #[serde(skip)]last:Option<(f64,u64)>,#[serde(skip)]window:VecDeque<(f64,f64)>,#[serde(skip)]window_time:f64,#[serde(skip)]window_sum:f64,
}
impl Shape {
    pub fn new(peak:u64)->Self{Self{ceil:peak,mode:Mode::Normal,measured:0.,average:0.,hot:0.,quiet:0.,progress:0.,from:peak,quota:0,last:None,window:VecDeque::new(),window_time:0.,window_sum:0.}}
    pub fn detach(&mut self){self.last=None;self.clear_window();self.measured=0.;self.average=0.;self.quiet=0.;}
    pub fn valid_for(&self,p:&Policy)->bool{self.ceil>=p.min&&self.ceil<=p.peak&&self.from>=p.min&&self.from<=p.peak&&self.hot.is_finite()&&self.hot>=0.&&self.quiet.is_finite()&&self.quiet>=0.&&self.progress.is_finite()&&self.progress>=0.&&(self.mode!=Mode::Limited||self.ceil==p.min)&&(self.mode!=Mode::Normal||self.ceil==p.peak)&&p.enabled()}
    fn clear_window(&mut self){self.window.clear();self.window_time=0.;self.window_sum=0.;}
    fn avg(&mut self,dt:f64,p:&Policy){if p.average==0.{self.clear_window();self.average=self.measured;return}self.window.push_back((dt,self.measured));self.window_time+=dt;self.window_sum+=dt*self.measured;while self.window_time>p.average{let excess=self.window_time-p.average;let Some(front)=self.window.front_mut()else{break};let remove=if front.0<=excess+1e-9{front.0}else{excess};self.window_time-=remove;self.window_sum-=remove*front.1;if remove>=front.0{self.window.pop_front();}else{front.0-=remove;break}}if self.window.is_empty(){self.clear_window()}self.average=if self.window_time>0.{self.window_sum.max(0.)/self.window_time}else{self.measured};}
    pub fn preview(&self,now:f64,bytes:u64,max_gap:f64)->Option<f64>{let (then,old)=self.last?;let dt=now-then;if dt<=0.||dt>max_gap||bytes<old{return None}Some((bytes-old) as f64*8./(dt*1000.))}
    pub fn sample(&mut self,now:f64,bytes:u64,p:&Policy,max_gap:f64,load:f64){
        let Some((then,old))=self.last.replace((now,bytes))else{return};let dt=now-then;
        if dt<=0.||dt>max_gap||bytes<old{self.clear_window();self.measured=0.;self.average=0.;self.quiet=0.;return}
        self.measured=(bytes-old) as f64*8./(dt*1000.);self.avg(dt,p);
        if !p.enabled(){self.ceil=p.peak;return}
        let congested=load>=p.congestion;let idle=self.measured<=p.min as f64*p.idle;
        let high=match p.mode{ShapeMode::Adaptive=>self.average>=p.peak as f64*p.threshold,ShapeMode::Hybrid=>congested&&self.average>=p.peak as f64*p.threshold,ShapeMode::Congestion=>congested&&self.average>=p.min as f64*p.threshold,_=>false};
        let relieved=matches!(p.mode,ShapeMode::Hybrid|ShapeMode::Congestion)&&load<p.congestion*0.9;
        if self.mode==Mode::Normal {
            self.hot=if high{(self.hot+dt).min(p.trigger)}else{(self.hot-dt*p.decay).max(0.)};
            self.quiet=if idle{self.quiet+dt}else{0.};
            self.quota=self.quota.saturating_add(bytes-old);if self.quiet>=p.recovery{self.quota=0;self.hot=0.;}
            if (p.mode==ShapeMode::Quota&&self.quota>=p.quota_bytes)||(p.mode!=ShapeMode::Quota&&high&&self.hot>=p.trigger){self.mode=Mode::Ramp;self.progress=0.;self.from=self.ceil;self.quiet=0.;}
            return
        }
        if self.mode==Mode::Recovery {
            self.progress+=dt;
            let f=if p.recovery_ramp==0.{1.}else{(self.progress/p.recovery_ramp).min(1.)};
            self.ceil=(self.from as f64+(p.peak-self.from) as f64*f).round() as u64;
            if f>=1.{let last=self.last;*self=Self::new(p.peak);self.last=last;}return
        }
        self.quiet=if idle||relieved{self.quiet+dt}else{0.};
        if self.quiet>=p.recovery{self.mode=Mode::Recovery;self.progress=0.;self.from=self.ceil;self.hot=0.;self.quota=0;if p.recovery_ramp==0.{let last=self.last;*self=Self::new(p.peak);self.last=last;}return}
        if self.mode==Mode::Ramp{self.progress+=dt;let f=(self.progress/p.ramp).min(1.);self.ceil=(self.from as f64-(self.from-p.min) as f64*f).round() as u64;if f>=1.{self.mode=Mode::Limited;self.ceil=p.min;}}
    }
}
#[cfg(test)]mod tests{use super::*;use crate::config::test_policy;
fn tick(s:&mut Shape,p:&Policy,b:&mut u64,t:u64,rate:u64,load:f64){*b+=rate*250;s.sample(t as f64,*b,p,8.,load);}
#[test]fn ramp_and_recover(){let p=test_policy();let mut s=Shape::new(p.peak);let mut b=0;s.sample(0.,0,&p,8.,0.);for t in (2..=120).step_by(2){let r=s.ceil;tick(&mut s,&p,&mut b,t,r,0.);if t==60{assert_eq!(s.mode,Mode::Ramp)}if t==90{assert_eq!(s.ceil,6000)}}assert_eq!(s.mode,Mode::Limited);for t in (122..=166).step_by(2){tick(&mut s,&p,&mut b,t,0,0.)}assert_eq!(s.mode,Mode::Normal);assert_eq!(s.ceil,10000);}
#[test]fn brief_dips(){let p=test_policy();let mut s=Shape::new(p.peak);let mut b=0;s.sample(0.,0,&p,8.,0.);for t in (2..=100).step_by(2){tick(&mut s,&p,&mut b,t,if t%10==0{1000}else{8000},0.);}assert_ne!(s.mode,Mode::Normal);}
#[test]fn fixed(){let mut p=test_policy();p.mode=ShapeMode::Fixed;let mut s=Shape::new(p.peak);let mut b=0;s.sample(0.,0,&p,8.,0.);for t in (2..=200).step_by(2){tick(&mut s,&p,&mut b,t,10000,1.)}assert_eq!(s.ceil,10000)}
#[test]fn hybrid(){let mut p=test_policy();p.mode=ShapeMode::Hybrid;let mut s=Shape::new(p.peak);let mut b=0;s.sample(0.,0,&p,8.,0.);for t in (2..=100).step_by(2){tick(&mut s,&p,&mut b,t,10000,0.5)}assert_eq!(s.mode,Mode::Normal);for t in (102..=160).step_by(2){tick(&mut s,&p,&mut b,t,10000,0.9)}assert_eq!(s.mode,Mode::Ramp);}
#[test]fn quota(){let mut p=test_policy();p.mode=ShapeMode::Quota;p.quota_bytes=1_000_000;let mut s=Shape::new(p.peak);let mut b=0;s.sample(0.,0,&p,8.,0.);tick(&mut s,&p,&mut b,2,5000,0.);assert_eq!(s.mode,Mode::Ramp);}
#[test]fn resets(){let p=test_policy();let mut s=Shape::new(p.peak);s.sample(0.,1000000,&p,8.,0.);s.sample(2.,0,&p,8.,0.);assert_eq!(s.ceil,10000);}
#[test]fn smooth_average(){let mut p=test_policy();p.average=4.;let mut s=Shape::new(p.peak);let mut b=0;s.sample(0.,0,&p,8.,0.);tick(&mut s,&p,&mut b,2,10000,0.);tick(&mut s,&p,&mut b,4,0,0.);assert_eq!(s.average,5000.);tick(&mut s,&p,&mut b,6,8000,0.);assert_eq!(s.average,4000.);}
}
