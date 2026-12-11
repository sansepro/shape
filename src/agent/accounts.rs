use super::*;

impl Controller {
    pub(super) fn user(&mut self,name:&Account)->Result<u16>{if let Some(u)=self.users.get(name){return Ok(u.id)}let id=self.free_ids.pop().context("HTB class capacity reached")?;let p=self.profiles[&name.tag].clone();let mut shape=match self.detached.remove(name){Some(s) if self.saved_valid(&s)=>{let age=s.age();let mut shape=s.shape;for v in &mut shape{v.resume(age,&p);}shape},_=>[Shape::new(p.peak),Shape::new(p.peak)]};for v in &mut shape{v.attach_class(self.epoch.elapsed().as_secs_f64(),&p);}self.demand+=p.min;
        let fair=p.mode==ShapeMode::FairUse;
        let fast=!self.rates_dirty&&self.fair_rate==0&&!fair&&self.demand<=self.c.max-1;
        if fair&&self.fair_rate==0{self.tc.fair_group(1,self.c.max,"add");self.fair_rate=1;}
        let rate=if fast{p.min}else{1};
        for i in 0..2{self.tc.class(i,id,rate,shape[i].ceil,fair,"add");}
        self.users.insert(name.clone(),User{id,shape,policy:p,rate,connections:0});
        if !fast{self.rates_dirty=true;}Ok(id)
    }
    pub(super) fn insert_flow(&mut self,k:Key,f:Flow){
        let u=self.users.get_mut(&f.user).expect("flow account exists");
        u.connections+=1;if self.empty_users.remove(&f.user).is_some()&&u.policy.mode==ShapeMode::FairUse{self.rates_dirty=true;}
        assert!(self.flows.insert(k,f).is_none(),"duplicate flow insertion");
    }
    pub(super) fn remove(&mut self,k:&Key){if let Some(f)=self.flows.remove(k){self.tc.filters(k,&f.dev,f.handle,0,false);self.free_handles.push(f.handle);let u=self.users.get_mut(&f.user).expect("flow account exists");u.connections-=1;if u.connections==0{if u.policy.mode==ShapeMode::FairUse{self.rates_dirty=true;}self.empty_users.insert(f.user,Instant::now());}}}
    pub(super) fn prune(&mut self)->Result<()>{self.prune_inner(true,true).map(|_|())}
    pub(super) fn prune_grace(&mut self)->Result<bool>{self.prune_inner(false,true)}
    // Read once per direction for a batch of closing Quota accounts. Do not
    // flush pending creates/deletes here: uncommitted classes cannot have bytes.
    pub(super) fn capture_quota(&mut self,ids:&HashSet<u16>){
        if self.c.dry||ids.is_empty(){return}
        for i in 0..2{
            let counters=match self.tc.counters(i,&[]){Ok(v)=>v,Err(e)=>{self.stats_errors+=1;eprintln!("final quota counters unavailable: {e:#}");continue}};
            let now=self.epoch.elapsed().as_secs_f64();let gap=self.c.sample.as_secs_f64()*4.;
            for u in self.users.values_mut().filter(|u|ids.contains(&u.id)){
                if self.tc.pending_class_add(i,u.id){continue}
                if let Some(&b)=counters.get(&u.id){let before=u.shape[i].ceil;u.shape[i].sample_with_budget(now,b,&u.policy,gap,0.,self.c.max,&mut 0.,1);if u.connections>0&&before!=u.shape[i].ceil{self.tc.class(i,u.id,u.rate,u.shape[i].ceil,false,"change");}}
                else{self.counter_missing+=1;u.shape[i].missing(now,&u.policy);}
            }
        }
    }
    pub(super) fn capture_all_quota(&mut self){let ids=self.users.values().filter(|u|u.policy.mode==ShapeMode::Quota&&u.policy.enabled()).map(|u|u.id).collect();self.capture_quota(&ids);}
    pub(super) fn prune_inner(&mut self,force:bool,capture:bool)->Result<bool>{
        if self.empty_users.is_empty(){return Ok(false)}
        let mut gone=Vec::new();let mut retain=Vec::new();
        for (a,at) in &self.empty_users{
            if force||at.elapsed()>=EMPTY_GRACE||!self.users.get(a).is_some_and(|u|u.policy.mode==ShapeMode::FairUse&&u.connections==0){gone.push(a.clone());}else{retain.push((a.clone(),*at));}
        }
        if retain.len()>MAX_EMPTY_FAIR{retain.sort_unstable_by_key(|(_,t)|*t);let excess=retain.len()-MAX_EMPTY_FAIR;gone.extend(retain.into_iter().take(excess).map(|(a,_)|a));}
        if gone.is_empty(){return Ok(false)}
        if capture{let quota_ids=gone.iter().filter_map(|a|self.users.get(a)).filter(|u|u.connections==0&&u.policy.mode==ShapeMode::Quota&&u.policy.enabled()).map(|u|u.id).collect();self.capture_quota(&quota_ids);}
        let was_over=self.demand>self.c.max-1||self.fair_rate>0||self.rates_dirty;
        for name in gone{
            self.empty_users.remove(&name);
            if self.users.get(&name).is_some_and(|u|u.connections>0){continue}
            if let Some(mut u)=self.users.remove(&name){self.tc.delete_class(u.id);self.free_ids.push(u.id);self.demand-=u.policy.min;
                if u.shape.iter().any(|s|s.pending(&u.policy)){for s in &mut u.shape{s.advance_quota(self.epoch.elapsed().as_secs_f64(),&u.policy);s.detach();}if self.detached.len()<65536{self.detached.insert(name.clone(),Saved{account:name,policy:u.policy,shape:u.shape,updated:state::now(),updated_ms:state::now_ms(),active:false});}}
            }
        }
        if was_over{self.rates_dirty=true;}Ok(true)
    }
    pub(super) fn allowed(&self,account:&Account)->bool {self.profiles.contains_key(&account.tag)&&!self.c.exclusions.contains(&account.email)}
    #[cfg(test)]pub(super) fn event(&mut self,e:Event,live:&Snapshot)->Result<bool>{let k=match e.key(){Ok(k)=>k,Err(_)=>{self.skipped+=1;return Ok(false)}};self.event_key(e,k,live)}
    pub(super) fn event_key(&mut self,e:Event,k:Key,live:&Snapshot)->Result<bool>{
        let Some(&cookie)=live.get(&k)else{self.skipped+=1;return Ok(false)};
        if self.shared.get(&k)==Some(&cookie){self.skipped+=1;return Ok(false)}
        let account=Account{tag:e.tag,email:e.email};
        // Track even unmanaged and excluded accounts. A shared socket must remain fail-open.
        if self.observed.get(&k).is_some_and(|(old,a)|*old==cookie&&a!=&account)||self.flows.get(&k).is_some_and(|f|f.cookie==cookie&&f.user!=account){self.remove(&k);self.observed.remove(&k);self.shared.insert(k,cookie);self.skipped+=1;return Ok(false)}
        if let Some(f)=self.flows.get(&k){if f.cookie==cookie&&f.user==account&&self.observed.get(&k).is_some_and(|(c,a)|*c==cookie&&a==&account){self.duplicates+=1;return Ok(false)}}
        if self.flows.get(&k).is_some_and(|f|f.cookie!=cookie){self.remove(&k);}
        if !self.observed.contains_key(&k)&&self.observed.len()>=262144{self.skipped+=1;return Ok(false)}
        self.observed.insert(k,(cookie,account.clone()));self.map_known(k,cookie,account)
    }
    pub(super) fn map_known(&mut self,k:Key,cookie:Cookie,account:Account)->Result<bool>{
        if self.shared.get(&k)==Some(&cookie)||!self.allowed(&account){self.skipped+=1;return Ok(false)}
        if self.flows.contains_key(&k){self.duplicates+=1;return Ok(false)}
        if !self.users.contains_key(&account)&&!self.empty_users.is_empty()&&(self.free_ids.is_empty()||self.users.len() as u64>=self.c.max-1){self.prune()?;}
        if self.flows.len()>=self.c.max_flows||(self.free_handles.is_empty()&&self.next>=0x7fff_ffff)||(!self.users.contains_key(&account)&&(self.free_ids.is_empty()||self.users.len() as u64>=self.c.max-1)){self.skipped+=1;return Ok(false)}
        let d=match self.tc.route(&k,&self.c){Ok(d)=>d,Err(_)=>{self.skipped+=1;return Ok(false)}};if let Err(e)=self.tc.attach(&d){self.tc_errors+=1;eprintln!("attach failed: {e:#}");self.repair()?;self.tc.attach(&d)?;}let id=self.user(&account)?;let handle=if let Some(h)=self.free_handles.pop(){h}else{let h=self.next;self.next+=1;h};self.tc.filters(&k,&d,handle,id,true);self.insert_flow(k,Flow{user:account,cookie,dev:d,handle});self.mapped+=1;Ok(true)
    }
}
