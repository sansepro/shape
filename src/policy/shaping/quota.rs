use super::*;

impl Shape {
    // A penalty uses elapsed monotonic time, not traffic or idle detection.
    // Returns true if this interval belongs to a penalty (never charge those bytes).
    pub fn advance_quota(&mut self,now:f64,p:&Policy)->bool{
        if p.mode!=ShapeMode::Quota||!p.enabled(){return false}
        let dt=self.quota_clock.replace(now).map(|t|(now-t).max(0.)).unwrap_or(0.);
        if self.mode!=Mode::Limited{if self.last.is_none()&&self.quota_timed{self.age_window(dt,p);}return false}
        self.progress+=dt;
        if self.progress>=p.quota_penalty{self.finish_quota(p);}
        true
    }
    fn finish_quota(&mut self,p:&Policy){self.mode=Mode::Normal;self.ceil=p.peak;self.from=p.peak;self.progress=0.;self.quota=0;self.quota_elapsed=0.;self.hot=0.;self.quiet=0.;}
    pub(super) fn age_window(&mut self,dt:f64,p:&Policy){
        self.quota_elapsed+=dt;
        if self.quota_elapsed>=p.quota_window{self.quota=0;self.quota_elapsed%=p.quota_window;}
    }
    pub fn quota_pending(&self)->bool{self.quota_timed&&self.quota>0}
    // Newly created TC classes have zero counters. Start accounting immediately.
    pub fn attach_quota(&mut self,now:f64,p:&Policy){if p.mode==ShapeMode::Quota&&p.enabled(){self.quota_clock=Some(now);self.quota_skip_sample=false;self.last=Some((now,0));}}
    pub fn attach_class(&mut self,now:f64,p:&Policy){self.last=Some((now,0));self.attach_quota(now,p);}
    pub fn baseline_quota(&mut self,now:f64,bytes:u64,p:&Policy){if p.mode==ShapeMode::Quota&&p.enabled(){self.quota_clock=Some(now);self.last=Some((now,bytes));self.quota_skip_sample=false;}}
    // Detached/persisted penalties age in real time. Never restart the full penalty.
    pub fn resume_quota(&mut self,age:f64,p:&Policy){
        if p.mode!=ShapeMode::Quota{return}
        self.quota_clock=None;
        if self.mode==Mode::Limited{self.progress+=age.max(0.);if self.progress>=p.quota_penalty{self.finish_quota(p);}}else if self.quota_timed{self.age_window(age.max(0.),p);}else{self.quota=0;self.quota_elapsed=0.;}
    }
    pub(super) fn count_quota(&mut self,mut dt:f64,mut bytes:u64,p:&Policy){
        // Counters report interval totals, not packet timestamps. Split a sample
        // that crosses an aligned window boundary proportionally by elapsed time.
        self.quota_timed=true;
        while dt>1e-9{
            // A long statistics outage may span many windows. Handle complete
            // uniform-estimate windows in constant time instead of looping for hours.
            if self.quota_elapsed==0.&&dt>=2.*p.quota_window{
                let full=(dt/p.quota_window).floor();
                let per=(bytes as f64*p.quota_window/dt).floor() as u64;
                if per>p.quota_bytes{self.mode=Mode::Limited;self.ceil=p.min;self.from=p.min;self.progress=0.;self.quota=0;self.quota_elapsed=0.;return}
                let skip=(full-1.)*p.quota_window;
                let used=((bytes as f64*skip/dt).floor() as u64).min(bytes);
                dt-=skip;bytes-=used;self.quota=0;
            }
            let part=dt.min(p.quota_window-self.quota_elapsed);
            let chunk=if part>=dt{bytes}else{(((bytes as f64)*(part/dt)).floor() as u64).min(bytes)};
            self.quota=self.quota.saturating_add(chunk);
            self.quota_elapsed+=part;dt-=part;bytes-=chunk;
            if self.quota>p.quota_bytes{
                self.mode=Mode::Limited;self.ceil=p.min;self.from=p.min;self.progress=0.;self.quota=0;self.quota_elapsed=0.;return
            }
            if self.quota_elapsed>=p.quota_window-1e-9{self.quota_elapsed=0.;self.quota=0;}
        }
    }
}
