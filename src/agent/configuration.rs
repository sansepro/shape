use super::*;

impl Controller {
    // Configuration commits run on the same owner thread as TC mutations.
    // No HTTP/gRPC thread can modify network rules directly.
    pub(super) fn apply_inner(&mut self,next:Config,profiles:Profiles,text:String,live:&Snapshot)->Result<()> {
        let structural=self.c.max!=next.max||self.c.dry!=next.dry||self.c.interface!=next.interface||self.c.network_backend!=next.network_backend||self.c.classifier_backend!=next.classifier_backend||self.c.stats_backend!=next.stats_backend||self.c.max_flows!=next.max_flows||self.users.iter().any(|(a,u)|profiles.get(&a.tag).is_some_and(|p|(u.policy.mode==ShapeMode::FairUse)!=(p.mode==ShapeMode::FairUse)));
        self.observed.retain(|k,(cookie,_)|live.get(k)==Some(cookie));self.shared.retain(|k,cookie|live.get(k)==Some(cookie));
        if structural {
            self.tc.cleanup()?;
            let previous=std::mem::take(&mut self.users);
            self.flows.clear();self.free_ids=(16..65534u16).rev().collect();self.free_handles.clear();self.next=1;self.demand=0;self.rates_dirty=false;self.fair_rate=0;self.empty_users.clear();
            self.load=[0.;2];self.c=next;self.profiles=profiles;self.profile_text=text;self.tc=Tc::new(&self.c);self.tc.setup(&self.c)?;
            let known:Vec<_>=self.observed.iter().map(|(k,(cookie,a))|(*k,*cookie,a.clone())).collect();
            for (k,cookie,a) in known {if self.allowed(&a){self.map_known(k,cookie,a)?;}}
            for (a,u) in &mut self.users {if let Some(old)=previous.get(a){if old.policy==u.policy{u.shape=old.shape.clone();for i in 0..2{u.shape[i].detach();u.shape[i].advance_quota(self.epoch.elapsed().as_secs_f64(),&u.policy);u.shape[i].attach_class(self.epoch.elapsed().as_secs_f64(),&u.policy);self.tc.class(i,u.id,u.rate,u.shape[i].ceil,u.policy.mode==ShapeMode::FairUse,"change");}}}}
        } else {
            let gone:Vec<_>=self.flows.iter().filter(|(k,f)|live.get(*k)!=Some(&f.cookie)||!profiles.contains_key(&f.user.tag)||next.exclusions.contains(&f.user.email)).map(|(k,_)|*k).collect();
            for k in gone {self.remove(&k)}self.prune()?;self.flush()?;
            self.c=next;self.profiles=profiles;self.profile_text=text;
            let mut changed=Vec::new();let mut changed_quota_ids=HashSet::new();for (k,u) in &mut self.users{let p=&self.profiles[&k.tag];if u.policy!=*p{u.policy=p.clone();u.shape=[Shape::new(p.peak),Shape::new(p.peak)];if p.mode==ShapeMode::Quota&&p.enabled(){changed_quota_ids.insert(u.id);}changed.push((k.clone(),u.rate));}}
            self.demand=self.users.values().map(|u|u.policy.min).sum();self.rates_dirty=true;self.finish_rates()?;
            for (k,old_rate) in changed {let u=&self.users[&k];if u.rate==old_rate{for i in 0..2{self.tc.class(i,u.id,u.rate,u.shape[i].ceil,u.policy.mode==ShapeMode::FairUse,"change")}}}
            // These classes already have counters from the old policy. Establish
            // a new quota baseline before further traffic is attributed to it.
            let quota_changed:HashSet<u16>=changed_quota_ids;
            if !self.c.dry&&!quota_changed.is_empty(){for i in 0..2{let counters=self.tc.counters(i,&[]);let now=self.epoch.elapsed().as_secs_f64();match counters{Ok(counters)=>{for u in self.users.values_mut().filter(|u|quota_changed.contains(&u.id)){if let Some(&b)=counters.get(&u.id){u.shape[i].baseline_quota(now,b,&u.policy);}else{self.counter_missing+=1;}}},Err(e)=>{self.stats_errors+=1;eprintln!("quota baseline unavailable: {e:#}");}}}}
            let known:Vec<_>=self.observed.iter().filter(|(k,_)|!self.flows.contains_key(*k)).map(|(k,(cookie,a))|(*k,*cookie,a.clone())).collect();
            for (k,cookie,a) in known {if self.allowed(&a){self.map_known(k,cookie,a)?;}}
        }
        self.prune()?;self.expire();self.flush()?;Ok(())
    }
    pub(super) fn apply_remote(&mut self,snapshot:&managed::Snapshot,url:&str,ingress:&mut Ingress,backend:&mut diag::Backend)->Result<()> {
        let revision=self.m.revision.load(Ordering::Acquire);if snapshot.revision==revision{return Ok(())}if snapshot.revision<revision{bail!("stale configuration revision")}let (next,profiles,text)=snapshot.validate()?;
        let mut next_backend=if next.socket_backend==self.c.socket_backend{*backend}else{diag::Backend::select(&next.socket_backend)?};
        let live=match next_backend.read(){Ok(v)=>v,Err(e) if next.socket_backend=="auto"&&matches!(next_backend,diag::Backend::Netlink)=>{eprintln!("configuration SOCK_DIAG failed: {e:#}; trying ss");next_backend=diag::Backend::Ss;next_backend.read()?},Err(e)=>return Err(e)};
        self.prune()?;self.capture_all_quota();self.flush()?;let restart_ingress=Ingress::different(&self.c,&next);
        let old=(self.c.clone(),self.profiles.clone(),self.profile_text.clone(),self.users.clone(),self.flows.clone(),self.detached.clone(),self.free_ids.clone(),self.free_handles.clone(),self.next,self.demand,self.load,self.fair_rate);
        if restart_ingress {if let Err(e)=ingress.replace(&next,self.m.clone()){ingress.replace(&self.c,self.m.clone()).context("rollback listener restore")?;return Err(e)}}
        let result=(||->Result<()>{
            self.apply_inner(next,profiles,text,&live)?;
            if !self.c.dry {let classes:Vec<_>=self.users.values().map(|u|(u.id,u.rate,[u.shape[0].ceil,u.shape[1].ceil],u.policy.mode==ShapeMode::FairUse)).collect();let flows:Vec<_>=self.flows.iter().map(|(k,f)|(*k,f.dev.clone(),f.handle,self.users[&f.user].id)).collect();self.tc.verify(&classes,&flows,self.c.max,self.fair_rate).context("verify applied network configuration")?;}
            snapshot.save(url)?;Ok(())
        })();
        if let Err(e)=result{
            // A bind failure may occur before TC was touched; rebuild only owned state.
            self.tc.cleanup().context("rollback cleanup")?;
            (self.c,self.profiles,self.profile_text,self.users,self.flows,self.detached,self.free_ids,self.free_handles,self.next,self.demand,self.load,self.fair_rate)=old;self.rates_dirty=false;self.empty_users.clear();
            self.tc=Tc::new(&self.c);
            self.rebuild().context("rollback network restore")?;
            if restart_ingress{ingress.replace(&self.c,self.m.clone()).context("rollback listener restore")?;}
            self.publish();return Err(e);
        }
        *backend=next_backend;self.reload_ok=true;self.healthy=true;self.m.revision.store(snapshot.revision,Ordering::Release);*self.m.profiles.lock().unwrap()=self.profile_text.clone();self.save();self.publish();println!("configuration applied revision={}",snapshot.revision);Ok(())
    }
}
