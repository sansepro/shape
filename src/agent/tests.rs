use super::*;
#[cfg(test)]
mod report_tests {
    use super::*;
    #[test] fn remote_account_request_generation_is_published() {
        let c=Config::parse(r#"{"webhook_token":"synthetic-report-test-token-123"}"#).unwrap();
        let profiles=config::parse_profiles(&c,"{}").unwrap();
        let m=Arc::new(Metrics::new());
        let mut ctl=Controller::new(c,profiles,"{}".into(),m.clone());
        ctl.publish();assert_eq!(m.report.lock().unwrap().account_request,0);
        m.remote_accounts.store(1,Ordering::Relaxed);m.account_request.fetch_add(1,Ordering::AcqRel);ctl.publish();
        {let r=m.report.lock().unwrap();assert_eq!(r.account_request,1);assert!(r.accounts_ready);}
        m.remote_accounts.store(0,Ordering::Relaxed);m.account_request.fetch_add(1,Ordering::AcqRel);ctl.publish();
        {let r=m.report.lock().unwrap();assert_eq!(r.account_request,2);assert!(!r.accounts_ready);assert!(r.accounts.is_empty());}
    }
    #[test] fn account_email_is_local_only() {
        let c=Config::parse(r#"{"webhook_token":"synthetic-report-test-token-123"}"#).unwrap();
        let profiles=config::parse_profiles(&c,"{}").unwrap();
        let p=profiles["DEFAULT"].clone();
        let m=Arc::new(Metrics::new());
        let mut ctl=Controller::new(c,profiles,"{}".into(),m.clone());
        let email="synthetic@example.test";
        ctl.users.insert(Account{tag:"DEFAULT".into(),email:email.into()},User{id:16,shape:[Shape::new(p.peak),Shape::new(p.peak)],rate:p.min,policy:p,connections:0});
        ctl.publish();assert!(!m.report.lock().unwrap().accounts_ready);assert!(m.report.lock().unwrap().accounts.is_empty());
        m.local_accounts_until.store(state::now()+10,Ordering::Relaxed);ctl.publish();
        let report=m.report.lock().unwrap();
        let users:serde_json::Value=serde_json::from_str(&report.users_json()).unwrap();
        assert_eq!(users["accounts"][0]["email"].as_str(),Some(email));
        assert!(!report.status.contains(email));assert!(!report.prometheus.contains(email));assert!(!report.flows.contains(email));
    }
}

#[cfg(test)]
mod live_configuration_tests {
    use super::*;
    fn fixture()->(Controller,managed::Snapshot,Key,Snapshot,Account){
        let s=managed::Snapshot{revision:1,settings:json!({"webhook_token":"synthetic-live-test-token-123456","dry_run":true}),profiles:json!({"WS":{}}),exclusions:vec![]};
        let (c,p,text)=s.validate().unwrap();let policy=p["WS"].clone();let mut ctl=Controller::new(c,p,text,Arc::new(Metrics::new()));
        let key=("192.0.2.10:443".parse().unwrap(),"192.0.2.20:40000".parse().unwrap());let cookie=[1,2];let a=Account{email:"EXEMPT".into(),tag:"WS".into()};
        let _id=ctl.user(&a).unwrap();ctl.insert_flow(key,Flow{user:a.clone(),cookie,dev:"eth0".into(),handle:1});ctl.observed.insert(key,(cookie,a.clone()));ctl.next=2;assert_eq!(ctl.users[&a].policy,policy);
        (ctl,s,key,HashMap::from([(key,cookie)]),a)
    }
    #[test]fn destroy_hint_requires_current_cookie(){let(mut ctl,_,key,_,a)=fixture();ctl.remove_destroyed(vec![(key,[9,9])]).unwrap();assert_eq!(ctl.flows.len(),1);assert_eq!(ctl.users[&a].connections,1);assert_eq!(ctl.closed_events,0);ctl.remove_destroyed(vec![(key,[1,2]),(key,[1,2])]).unwrap();assert!(ctl.flows.is_empty()&&ctl.users.is_empty());assert_eq!(ctl.closed_events,1);}
    #[test]fn recovery_snapshot_keeps_current_socket_and_removes_stale_cookie(){let(mut ctl,_,key,live,a)=fixture();ctl.cleanup_closed(&live).unwrap();assert_eq!(ctl.users[&a].connections,1);ctl.cleanup_closed(&HashMap::from([(key,[9,9])])).unwrap();assert!(ctl.flows.is_empty()&&ctl.users.is_empty());assert_eq!(ctl.closed_events,0);}
    #[test]fn active_exclusion_removes_existing_class(){let(mut ctl,mut s,key,live,a)=fixture();s.revision=2;s.exclusions.push(a.email.clone());let(c,p,text)=s.validate().unwrap();ctl.apply_inner(c,p,text,&live).unwrap();assert!(!ctl.flows.contains_key(&key));assert!(!ctl.users.contains_key(&a));assert!(ctl.observed.contains_key(&key));assert!(!ctl.allowed(&a));}
    #[test]fn profile_update_keeps_existing_flow(){let(mut ctl,mut s,key,live,a)=fixture();s.revision=2;s.profiles["WS"]=json!({"speed_client":25,"speed_client_min":5});let(c,p,text)=s.validate().unwrap();ctl.apply_inner(c,p,text,&live).unwrap();assert!(ctl.flows.contains_key(&key));assert_eq!(ctl.users[&a].policy.peak,25000);assert_eq!(ctl.users[&a].shape[0].ceil,25000);}
    #[test]fn inherited_speed_changes_live_without_remapping(){let(mut ctl,mut s,key,live,a)=fixture();let class=ctl.users[&a].id;let handle=ctl.flows[&key].handle;s.revision=2;s.settings["speed_client"]=json!(25);s.settings["speed_client_min"]=json!(5);let(c,p,text)=s.validate().unwrap();ctl.apply_inner(c,p,text,&live).unwrap();assert_eq!(ctl.users[&a].id,class);assert_eq!(ctl.flows[&key].handle,handle);assert_eq!(ctl.users[&a].rate,5000);assert!(ctl.users[&a].shape.iter().all(|v|v.ceil==25000));s.revision=3;s.settings["speed_client"]=json!(8);s.settings["speed_client_min"]=json!(2);let(c,p,text)=s.validate().unwrap();ctl.apply_inner(c,p,text,&live).unwrap();assert_eq!(ctl.users[&a].rate,2000);assert!(ctl.users[&a].shape.iter().all(|v|v.ceil==8000));}
    #[test]fn deleting_profile_unmaps_active_socket(){let(mut ctl,mut s,key,live,a)=fixture();s.revision=2;s.profiles=json!({});let(c,p,text)=s.validate().unwrap();ctl.apply_inner(c,p,text,&live).unwrap();assert!(!ctl.flows.contains_key(&key));assert!(!ctl.users.contains_key(&a));}
    #[test]fn mixed_identity_including_exempt_is_fail_open(){let(mut ctl,_,key,live,_)=fixture();let e=Event{email:"other".into(),tag:"UNMANAGED".into(),source:key.1.to_string(),local:key.0.to_string()};assert!(!ctl.event(e,&live).unwrap());ctl.prune().unwrap();assert!(!ctl.flows.contains_key(&key));assert_eq!(ctl.shared.get(&key),Some(&[1,2]));}
}

#[cfg(test)]
mod fair_batch_tests {
    use super::*;
    fn fixture()->Controller {
        let c=Config::parse_managed(r#"{"webhook_token":"synthetic-fair-batch-test-token","max_limit":100,"mode":"fair_use","dry_run":true}"#,HashSet::from(["FAIR".into(),"FIXED".into()])).unwrap();
        let text=r#"{"inbounds":{"FIXED":{"mode":"fixed","speed_client":10,"speed_client_min":2}}}"#;
        let p=config::parse_profiles(&c,text).unwrap();
        Controller::new(c,p,text.into(),Arc::new(Metrics::new()))
    }
    fn account(n:usize,tag:&str)->Account{Account{email:format!("user-{n}"),tag:tag.into()}}
    fn flow(ctl:&mut Controller,a:&Account,port:u16)->Key{
        ctl.user(a).unwrap();let key=("192.0.2.1:443".parse().unwrap(),format!("192.0.2.2:{port}").parse().unwrap());
        ctl.insert_flow(key,Flow{user:a.clone(),cookie:[1,2],dev:"eth0".into(),handle:port as u32});key
    }
    #[test]fn one_batch_emits_final_rates_and_parent_before_leaves(){
        let mut ctl=fixture();ctl.tc.dry=false; // only queue commands, never execute TC
        for i in 0..256{ctl.user(&account(i,"FAIR")).unwrap();}
        assert!(ctl.rates_dirty);ctl.finish_rates().unwrap();
        let rate=99999/256;assert_eq!(ctl.fair_rate,rate*256);
        assert!(ctl.users.values().all(|u|u.rate==rate));
        assert_eq!(ctl.tc.pending.iter().filter(|x|x.starts_with("class add ")).count(),2*(256+1));
        assert!(!ctl.tc.pending.iter().any(|x|x.starts_with("class change ")));
        for (i,d) in tc::IFBS.iter().enumerate(){let group=ctl.tc.pending.iter().position(|x|x.contains(&format!("dev {d} parent 1:1 classid 1:2 "))).unwrap();assert_eq!(group,i);assert!(ctl.tc.pending.iter().enumerate().filter(|(_,x)|x.contains(&format!("dev {d} parent 1:2 classid"))).all(|(j,x)|j>group&&x.contains(&format!("rate {rate}kbit"))));}
        assert_eq!(ctl.tc.pending.iter().filter(|x|x.contains("fq_codel limit 256 flows 128 memory_limit 524288")).count(),512);
    }
    #[test]fn mixed_reservations_and_group_removal(){
        let mut ctl=fixture();ctl.tc.dry=false;
        let a=account(0,"FIXED");let b=account(1,"FAIR");let c=account(2,"FAIR");
        flow(&mut ctl,&a,20000);let kb=flow(&mut ctl,&b,20001);let kc=flow(&mut ctl,&c,20002);ctl.finish_rates().unwrap();
        assert_eq!(ctl.users[&a].rate,2000);assert_eq!(ctl.users[&b].rate,48999);assert_eq!(ctl.users[&c].rate,48999);assert_eq!(ctl.fair_rate,97998);
        ctl.remove(&kb);ctl.remove(&kc);ctl.prune().unwrap();ctl.finish_rates().unwrap();assert_eq!(ctl.fair_rate,0);assert_eq!(ctl.users.len(),1);
        for d in tc::IFBS{let last=ctl.tc.pending.iter().rposition(|x|x.starts_with(&format!("class del dev {d} "))).unwrap();assert_eq!(ctl.tc.pending[last],format!("class del dev {d} classid 1:2"));}
    }
    #[test]fn thousand_accounts_twenty_flows_each_and_reconnect(){
        let mut ctl=fixture();let mut keys=Vec::new();for i in 0..1000{let a=account(i,"FAIR");for j in 0..20{keys.push(flow(&mut ctl,&a,(10000+i*20+j) as u16));}if (i+1)%256==0{ctl.finish_rates().unwrap();}}
        ctl.finish_rates().unwrap();assert_eq!(ctl.flows.len(),20000);assert_eq!(ctl.users.len(),1000);assert_eq!(ctl.fair_rate,99000);assert!(ctl.users.values().all(|u|u.connections==20&&u.rate==99));
        let a=account(0,"FAIR");let id=ctl.users[&a].id;for k in &keys[..20]{ctl.remove(k);}assert_eq!(ctl.users[&a].connections,0);
        let k=flow(&mut ctl,&a,40000);ctl.prune().unwrap();ctl.finish_rates().unwrap();assert_eq!(ctl.users[&a].id,id);assert_eq!(ctl.users[&a].connections,1);
        ctl.remove(&k);for k in &keys[20..]{ctl.remove(k);}ctl.prune().unwrap();ctl.finish_rates().unwrap();assert!(ctl.users.is_empty()&&ctl.flows.is_empty());assert_eq!(ctl.fair_rate,0);assert_eq!(ctl.demand,0);assert_eq!(ctl.free_ids.len(),65534-16);
    }
    #[test]fn grace_reuses_fair_class_and_releases_reservation(){
        let mut ctl=fixture();let a=account(0,"FAIR");let b=account(1,"FAIR");let k=flow(&mut ctl,&a,20000);let kb=flow(&mut ctl,&b,20001);ctl.finish_rates().unwrap();let id=ctl.users[&a].id;
        ctl.remove(&k);assert!(!ctl.prune_grace().unwrap());ctl.finish_rates().unwrap();assert_eq!(ctl.users[&a].rate,1);assert_eq!(ctl.users[&b].rate,99998);
        let k=flow(&mut ctl,&a,20002);ctl.finish_rates().unwrap();assert_eq!(ctl.users[&a].id,id);assert_eq!(ctl.users[&a].rate,49999);
        ctl.remove(&k);*ctl.empty_users.get_mut(&a).unwrap()=Instant::now()-EMPTY_GRACE;assert!(ctl.prune_grace().unwrap());ctl.finish_rates().unwrap();assert!(!ctl.users.contains_key(&a));assert_eq!(ctl.users[&b].rate,99999);ctl.remove(&kb);ctl.prune().unwrap();ctl.finish_rates().unwrap();assert!(ctl.users.is_empty());
    }
    #[test]fn grace_is_bounded_and_fixed_prunes_immediately(){let mut ctl=fixture();for i in 0..300{let k=flow(&mut ctl,&account(i,"FAIR"),20000+i as u16);ctl.remove(&k);}let k=flow(&mut ctl,&account(0,"FIXED"),25000);ctl.remove(&k);ctl.prune_grace().unwrap();assert!(ctl.empty_users.len()<=MAX_EMPTY_FAIR);assert!(!ctl.users.contains_key(&account(0,"FIXED")));ctl.prune().unwrap();ctl.finish_rates().unwrap();assert!(ctl.users.is_empty());}
    #[test]fn reservation_budget_when_other_modes_oversubscribed(){
        let mut ctl=fixture();for i in 0..100{ctl.user(&account(i,"FIXED")).unwrap();}for i in 0..1000{ctl.user(&account(i,"FAIR")).unwrap();}ctl.finish_rates().unwrap();
        assert!(ctl.users.values().map(|u|u.rate).sum::<u64>()<=ctl.c.max-1);assert!(ctl.users.values().all(|u|u.rate>0&&u.rate<=u.shape[0].ceil));
        let first=ctl.users[&account(0,"FAIR")].rate;assert!(ctl.users.values().filter(|u|u.policy.mode==ShapeMode::FairUse).all(|u|u.rate==first));assert_eq!(ctl.fair_rate,first*1000);
    }
}
