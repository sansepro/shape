use super::*;

impl Controller {
    // Membership changes only mark the budget dirty. At a batch boundary every
    // surviving account is considered once, and pending adds get their final rate.
    pub(super) fn finish_rates(&mut self)->Result<()> {
        if !self.rates_dirty{return Ok(())}
        // Borrow users directly; avoid cloning all account IDs every batch.
        let mut active=Vec::with_capacity(self.users.len());let mut idle=Vec::with_capacity(self.empty_users.len());
        for (k,u) in self.users.iter_mut(){if self.empty_users.contains_key(k){idle.push(u)}else{active.push(u)}}
        let policies:Vec<&Policy>=active.iter().map(|u|&u.policy).collect();
        let rates=shared_reservations(&policies,self.c.max.saturating_sub(idle.len() as u64))?;
        let group:u64=policies.iter().zip(&rates).filter(|(p,_)|p.mode==ShapeMode::FairUse).map(|(_,r)|*r).sum::<u64>()+idle.iter().filter(|u|u.policy.mode==ShapeMode::FairUse).count() as u64;
        if group>0&&group!=self.fair_rate{self.tc.fair_group(group,self.c.max,if self.fair_rate==0{"add"}else{"change"});}
        for (u,r) in active.into_iter().zip(rates).chain(idle.into_iter().map(|u|(u,1))){if u.rate!=r{u.rate=r;for i in 0..2{self.tc.class(i,u.id,r,u.shape[i].ceil,u.policy.mode==ShapeMode::FairUse,"change");}}}
        if group==0&&self.fair_rate>0{self.tc.delete_class(tc::FAIR_GROUP);}
        let fair_ids:Vec<u16>=self.users.values().filter(|u|u.policy.mode==ShapeMode::FairUse).map(|u|u.id).collect();self.tc.fair_queue_budget(&fair_ids);
        self.fair_rate=group;self.rates_dirty=false;Ok(())
    }
}
