use super::*;

impl Controller {
    pub(super) fn remove_destroyed(&mut self,closed:Vec<(Key,Cookie)>)->Result<()> {
        let mut removed=false;
        for (k,cookie) in closed{
            // Tuple reuse is safe: a late notification for the old socket must
            // never delete the new socket's classification.
            if self.flows.get(&k).map(|f|f.cookie)==Some(cookie){self.remove(&k);self.closed_events+=1;removed=true;}
        }
        if removed{self.prune_grace()?;self.flush()?;}
        Ok(())
    }
    pub(super) fn cleanup_closed(&mut self,live:&Snapshot)->Result<()> {self.shared.retain(|k,v|live.get(k)==Some(v));self.observed.retain(|k,(v,_)|live.get(k)==Some(v));let gone:Vec<Key>=self.flows.iter().filter(|(k,f)|live.get(*k)!=Some(&f.cookie)).map(|(k,_)|*k).collect();for k in gone{self.remove(&k)}self.prune_grace()?;self.flush()}
    pub(super) fn sample_period(&self)->Duration{self.profiles.values().filter(|p|p.mode==ShapeMode::Quota&&p.enabled()).fold(self.c.sample,|period,p|period.min(Duration::from_secs_f64((p.quota_window/10.).min(p.quota_penalty/5.).max(0.5))))}
    pub(super) fn sweep(&mut self,live:&Snapshot)->Result<()> {self.cleanup_closed(live)?;self.expire();if self.c.dry||self.users.is_empty(){self.load=[0.;2];return Ok(())}
        let ids:Vec<u16>=self.users.values().map(|u|u.id).collect();for i in 0..2{let counters=match self.tc.counters(i,&ids){Ok(v)=>v,Err(e)=>{self.stats_errors+=1;self.healthy=false;self.load[i]=0.;eprintln!("class counters unavailable: {e:#}");let now=self.epoch.elapsed().as_secs_f64();for u in self.users.values_mut(){let v=&mut u.shape[i];let before=v.ceil;v.missing(now,&u.policy);if before!=v.ceil{self.tc.class(i,u.id,u.rate,v.ceil,u.policy.mode==ShapeMode::FairUse,"change")}}continue}};let now=self.epoch.elapsed().as_secs_f64();let gap=self.c.sample.as_secs_f64()*4.;let total:f64=self.users.values().filter_map(|u|counters.get(&u.id).and_then(|b|u.shape[i].preview(now,*b,gap))).sum();let load=total/self.c.max as f64;self.load[i]=load;
            let mut reserved=if self.users.values().all(|u|u.connections==0||counters.get(&u.id).and_then(|b|u.shape[i].preview(now,*b,gap)).is_some()){0.}else{f64::INFINITY};
            // Existing recoveries claim headroom first; use class ID for stable ordering.
            let channel_modes=self.users.values().any(|u|u.shape[i].mode!=Mode::Normal&&matches!(u.policy.mode,ShapeMode::Congestion|ShapeMode::Hybrid));
            let mut ordered:Vec<_>=self.users.values_mut().collect();if channel_modes{ordered.sort_unstable_by_key(|u|(u.shape[i].mode!=Mode::Recovery,u.id));}
            let candidate=|u:&User|u.connections>0&&u.shape[i].mode!=Mode::Normal&&matches!(u.policy.mode,ShapeMode::Congestion|ShapeMode::Hybrid)&&counters.get(&u.id).and_then(|b|u.shape[i].preview(now,*b,gap)).is_some_and(|speed|speed>u.policy.min as f64*u.policy.idle);
            let mut candidates=ordered.iter().filter(|u|candidate(&***u)).count();
            for u in ordered{let shares=candidates.max(1);if candidate(&*u){candidates-=1;}let s=&mut u.shape[i];if let Some(&b)=counters.get(&u.id){let before=s.ceil;s.sample_with_budget(now,b,&u.policy,gap,load,self.c.max,&mut reserved,shares);if before!=s.ceil{self.tc.class(i,u.id,u.rate,s.ceil,u.policy.mode==ShapeMode::FairUse,"change")}}else{self.counter_missing+=1;self.healthy=false;let before=s.ceil;s.missing(now,&u.policy);if before!=s.ceil{self.tc.class(i,u.id,u.rate,s.ceil,u.policy.mode==ShapeMode::FairUse,"change")}}}
        }self.flush()?;Ok(())
    }
}
