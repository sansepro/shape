use super::*;

impl Controller {
    pub(super) fn work(&mut self,ingress:&mut Ingress,stop:&AtomicBool,mut backend:diag::Backend,updates:&Receiver<managed::Update>,url:&str)->Result<()> {let mut last=Instant::now();let mut last_reconcile=Instant::now();let mut destroy=diag::DestroyEvents::open().map_err(|e|eprintln!("destroy multicast unavailable; periodic snapshots retained: {e:#}")).ok();
        self.destroy_rcvbuf_bytes=destroy.as_ref().map(|d|d.receive_buffer()).unwrap_or(0);
        let mut destroy_backlog=false;let mut loss_pending=false;
        let mut last_loss_scan:Option<Instant>=None;let mut last_loss_log:Option<Instant>=None;
        let mut events=Vec::with_capacity(256);let mut mapped=Vec::with_capacity(256);let mut keys=HashSet::with_capacity(256);self.publish();while !stop.load(Ordering::Relaxed){
        if let Ok(update)=updates.try_recv(){let outcome=self.apply_remote(&update.snapshot,url,ingress,&mut backend);let failed=outcome.as_ref().err().map(|e|format!("{e:#}"));if let Some(e)=&failed{self.reload_errors+=1;self.reload_ok=false;eprintln!("configuration rejected: {e}");self.publish();}let _=update.result.send(outcome.map_err(|e|format!("{e:#}")));if failed.as_ref().is_some_and(|e|e.starts_with("rollback ")){bail!("configuration rollback failed; fail-open cleanup")}}
        let rx=&ingress.rx;events.clear();match rx.recv_timeout(if destroy_backlog{Duration::ZERO}else{Duration::from_millis(100)}){Ok(e)=>{self.m.queue_depth.fetch_sub(1,Ordering::Relaxed);events.push(e);let deadline=Instant::now()+Duration::from_millis(self.c.batch_ms);while events.len()<256&&!stop.load(Ordering::Relaxed){let Some(wait)=deadline.checked_duration_since(Instant::now())else{break};match rx.recv_timeout(wait){Ok(e)=>{self.m.queue_depth.fetch_sub(1,Ordering::Relaxed);events.push(e)},Err(_)=>break}}},Err(mpsc::RecvTimeoutError::Disconnected)=>bail!("HTTP worker stopped"),Err(mpsc::RecvTimeoutError::Timeout)=>{}}
        // SIGTERM may arrive during recv_timeout or collection of a batch.
        // Do not start new kernel mutations after observing shutdown.
        if stop.load(Ordering::Relaxed){self.m.queue_dropped.fetch_add(events.len() as u64,Ordering::Relaxed);break}
        if let Some(d)=&mut destroy{
            let batch=d.drain();destroy_backlog=batch.budget_exhausted;
            self.destroy_received+=batch.closed.len() as u64;
            self.destroy_overruns+=batch.overruns;self.destroy_errors+=batch.errors;
            if destroy_backlog{self.destroy_budget_hits+=1;}
            if batch.overruns>0||batch.errors>0{
                loss_pending=true;
                if last_loss_log.is_none_or(|t|t.elapsed()>=Duration::from_secs(10)){
                    eprintln!("destroy multicast loss/error; cookie sweep retained: overruns={} errors={} rcvbuf={}",self.destroy_overruns,self.destroy_errors,self.destroy_rcvbuf_bytes);
                    last_loss_log=Some(Instant::now());
                }
            }
            self.remove_destroyed(batch.closed)?;
        }
        
        let sweep=last.elapsed()>=self.sample_period();
        // A loss-triggered scan only cleans cookies; keep the adaptive/Quota
        // sampling cadence unchanged. Coalesce burst loss, retry on failure.
        let recovery=loss_pending&&(sweep||last_loss_scan.is_none_or(|t|t.elapsed()>=Duration::from_millis(500)));
        if recovery{last_loss_scan=Some(Instant::now());}
        if !events.is_empty()||sweep||recovery{keys.clear();keys.extend(events.iter().map(|q|q.key));let mut live=if sweep||recovery{backend.read()}else{backend.read_keys(&keys,self.c.socket_lookup_threshold)};if live.is_err()&&self.c.socket_backend=="auto"&&matches!(backend,diag::Backend::Netlink){if let Ok(v)=diag::Backend::Ss.read(){eprintln!("SOCK_DIAG failed at runtime; switching to ss");backend=diag::Backend::Ss;live=Ok(v);}}match live{Ok(live)=>{self.healthy=true;mapped.clear();for q in events.drain(..){if self.event_key(q.event,q.key,&live)?{mapped.push(q.at)}}self.prune_grace()?;self.flush()?;for at in mapped.drain(..){self.latency.add(at.elapsed().as_secs_f64())}if sweep{self.sweep(&live)?;last=Instant::now();}else if recovery{self.cleanup_closed(&live)?;}if recovery{self.destroy_recovery_scans+=1;loss_pending=false;}if sweep||recovery{self.publish();}},Err(e)=>{self.healthy=false;self.snapshot_errors+=1;self.skipped+=events.len() as u64;eprintln!("TCP snapshot failed; existing filters retained: {e:#}");self.publish();last=Instant::now();thread::sleep(Duration::from_millis(250));}}}
        if self.prune_grace()?{self.flush()?;self.publish();}
        if self.flows.is_empty()&&self.users.is_empty()&&self.observed.is_empty(){
            // Avoid allocator churn during reconnect bursts. Shrink only large, now-unused maps.
            if self.flows.capacity()>4096{self.flows.shrink_to(1024);}
            if self.users.capacity()>4096{self.users.shrink_to(1024);}
            if self.observed.capacity()>4096{self.observed.shrink_to(1024);}
            if self.shared.is_empty()&&self.shared.capacity()>4096{self.shared.shrink_to(1024);}
        }
        // A new remote subscription requests a fresh report without waiting for the sample interval.
        let account_request=self.m.account_request.load(Ordering::Acquire);
        let account_report_due=self.m.report.lock().unwrap().account_request!=account_request;
        if account_report_due{self.publish();}
        let reconcile_interval=Duration::from_secs(self.c.reconcile_interval);if !reconcile_interval.is_zero()&&last_reconcile.elapsed()>=reconcile_interval{self.reconcile()?;self.publish();last_reconcile=Instant::now();}
        if self.last_save.elapsed()>=Duration::from_secs(15)&&self.c.persist&&!self.c.dry{self.save()}
        if self.last_stats.elapsed()>=Duration::from_secs(10){self.publish();println!("status {}",self.m.report.lock().unwrap().status);self.last_stats=Instant::now();}
    }Ok(())}
}
