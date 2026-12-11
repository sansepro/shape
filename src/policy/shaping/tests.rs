use super::*;
#[cfg(test)]mod tests{use super::*;use crate::config::test_policy;
fn tick(s:&mut Shape,p:&Policy,b:&mut u64,t:u64,rate:u64,load:f64){*b+=rate*250;s.sample(t as f64,*b,p,8.,load);}
#[test]fn ramp_and_recover(){let p=test_policy();let mut s=Shape::new(p.peak);let mut b=0;s.sample(0.,0,&p,8.,0.);for t in (2..=120).step_by(2){let r=s.ceil;tick(&mut s,&p,&mut b,t,r,0.);if t==60{assert_eq!(s.mode,Mode::Ramp)}if t==90{assert_eq!(s.ceil,6000)}}assert_eq!(s.mode,Mode::Limited);for t in (122..=166).step_by(2){tick(&mut s,&p,&mut b,t,0,0.)}assert_eq!(s.mode,Mode::Normal);assert_eq!(s.ceil,10000);}
#[test]fn brief_dips(){let p=test_policy();let mut s=Shape::new(p.peak);let mut b=0;s.sample(0.,0,&p,8.,0.);for t in (2..=100).step_by(2){tick(&mut s,&p,&mut b,t,if t%10==0{1000}else{8000},0.);}assert_ne!(s.mode,Mode::Normal);}
#[test]fn fixed(){let mut p=test_policy();p.mode=ShapeMode::Fixed;let mut s=Shape::new(p.peak);let mut b=0;s.sample(0.,0,&p,8.,0.);for t in (2..=200).step_by(2){tick(&mut s,&p,&mut b,t,10000,1.)}assert_eq!(s.ceil,10000)}
#[test]fn hybrid(){let mut p=test_policy();p.mode=ShapeMode::Hybrid;let mut s=Shape::new(p.peak);let mut b=0;s.sample(0.,0,&p,8.,0.);for t in (2..=100).step_by(2){tick(&mut s,&p,&mut b,t,10000,0.5)}assert_eq!(s.mode,Mode::Normal);for t in (102..=160).step_by(2){tick(&mut s,&p,&mut b,t,10000,0.9)}assert_eq!(s.mode,Mode::Ramp);}
#[test]fn quota(){let mut p=test_policy();p.mode=ShapeMode::Quota;p.quota_bytes=1_000_000;let mut s=Shape::new(p.peak);let mut b=0;s.sample(0.,0,&p,8.,0.);tick(&mut s,&p,&mut b,2,5000,0.);assert_eq!(s.mode,Mode::Limited);assert_eq!(s.ceil,p.min);}
#[test]fn resets(){let p=test_policy();let mut s=Shape::new(p.peak);s.sample(0.,1000000,&p,8.,0.);s.sample(2.,0,&p,8.,0.);assert_eq!(s.ceil,10000);}
#[test]fn smooth_average(){let mut p=test_policy();p.average=4.;let mut s=Shape::new(p.peak);let mut b=0;s.sample(0.,0,&p,8.,0.);tick(&mut s,&p,&mut b,2,10000,0.);tick(&mut s,&p,&mut b,4,0,0.);assert_eq!(s.average,5000.);tick(&mut s,&p,&mut b,6,8000,0.);assert_eq!(s.average,4000.);}
}

#[cfg(test)]mod quota_tests{use super::*;use crate::config::test_policy;
fn policy()->Policy{let mut p=test_policy();p.mode=ShapeMode::Quota;p.quota_bytes=1000;p.quota_window=30.;p.quota_penalty=15.;p}
#[test]fn unused_window_resets(){let p=policy();let mut s=Shape::new(p.peak);s.sample(0.,0,&p,40.,0.);s.sample(30.,1000,&p,40.,0.);assert_eq!(s.mode,Mode::Normal);s.sample(31.,1800,&p,40.,0.);assert_eq!(s.mode,Mode::Normal);s.sample(32.,2001,&p,40.,0.);assert_eq!(s.mode,Mode::Limited);}
#[test]fn penalty_ends_even_under_load(){let p=policy();let mut s=Shape::new(p.peak);s.sample(0.,0,&p,40.,0.);s.sample(2.,1001,&p,40.,0.);assert_eq!(s.ceil,p.min);s.sample(16.,99999,&p,40.,0.);assert_eq!(s.ceil,p.min);s.sample(17.,100000,&p,40.,0.);assert_eq!(s.ceil,p.peak);s.sample(18.,100001,&p,40.,0.);assert_eq!(s.mode,Mode::Normal);}
#[test]fn crossing_window_splits_bytes(){let p=policy();let mut s=Shape::new(p.peak);s.sample(0.,0,&p,40.,0.);s.sample(29.,900,&p,40.,0.);s.sample(31.,1000,&p,40.,0.);assert_eq!(s.quota,50);assert_eq!(s.mode,Mode::Normal);}
#[test]fn reconnect_preserves_remaining_penalty(){let p=policy();let mut s=Shape::new(p.peak);s.sample(0.,0,&p,40.,0.);s.sample(2.,1001,&p,40.,0.);s.sample(5.,1100,&p,40.,0.);s.detach();s.resume_quota(7.,&p);s.attach_quota(12.,&p);s.sample(17.,100,&p,40.,0.);assert_eq!(s.mode,Mode::Normal);}
#[test]fn reconnect_keeps_partial_quota(){let p=policy();let mut s=Shape::new(p.peak);s.attach_quota(0.,&p);s.sample(2.,800,&p,40.,0.);s.detach();s.resume_quota(4.,&p);s.attach_quota(6.,&p);s.sample(8.,201,&p,40.,0.);assert_eq!(s.mode,Mode::Limited);}
#[test]fn missing_stats_dont_extend_penalty(){let p=policy();let mut s=Shape::new(p.peak);s.sample(0.,0,&p,40.,0.);s.sample(2.,1001,&p,40.,0.);s.detach();s.advance_quota(17.,&p);assert_eq!(s.mode,Mode::Normal);}
}

#[cfg(test)]
mod regression_tests {
    use super::*;
    use crate::config::test_policy;

    #[test]
    fn detached_hot_timer_decays_without_reset() {
        let p = test_policy();
        let mut s = Shape::new(p.peak);
        s.hot = 50.;
        assert!(s.pending(&p));
        s.detach();
        s.resume(2., &p);
        assert_eq!(s.hot, 49.);
        s.resume(30., &p);
        assert_eq!(s.hot, 0.);
        assert!(!s.pending(&p));
    }

    #[test]
    fn disconnected_limited_user_recovers_after_real_idle() {
        let p = test_policy();
        let mut s = Shape::new(p.peak);
        s.ceil = p.min;
        s.mode = Mode::Limited;
        s.detach();
        s.resume(p.recovery + p.recovery_ramp / 2., &p);
        assert_eq!(s.mode, Mode::Recovery);
        assert_eq!(s.ceil, 6000);
        s.resume(p.recovery_ramp / 2., &p);
        assert_eq!(s.mode, Mode::Normal);
        assert_eq!(s.ceil, p.peak);
    }

    #[test]
    fn congestion_and_hybrid_share_recovery_headroom() {
        for mode in [ShapeMode::Congestion, ShapeMode::Hybrid] {
            let mut p = test_policy();
            p.mode = mode;
            p.recovery = 2.;
            let mut users = vec![Shape::new(p.peak); 10];
            for s in &mut users { s.mode = Mode::Limited; s.ceil = p.min; s.last = Some((0., 0)); }
            // Ten busy 2 Mbit/s users consume 20% of a 100 Mbit/s channel.
            // Even instant recovery must share the 52 Mbit/s headroom, not
            // restore all ten to 10 Mbit/s or leave them permanently at 2.
            p.recovery_ramp=0.;
            let mut reserved = 0.;
            for (i,s) in users.iter_mut().enumerate(){s.sample_with_budget(2.,500_000,&p,8.,0.2,100_000,&mut reserved,10-i);}
            assert_eq!(reserved,52_000.);
            assert!(users.iter().all(|s|s.mode==Mode::Recovery&&s.ceil==7200));
        }
    }

    #[test]
    fn busy_account_with_peak_equal_to_channel_can_recover_partially() {
        let mut p=test_policy();p.mode=ShapeMode::Congestion;p.peak=100_000;p.recovery=2.;p.recovery_ramp=0.;
        let mut s=Shape::new(p.peak);s.mode=Mode::Limited;s.ceil=p.min;s.last=Some((0.,0));
        s.sample_with_budget(2.,500_000,&p,8.,0.02,100_000,&mut 0.,1);
        assert_eq!(s.mode,Mode::Recovery);assert_eq!(s.ceil,72_000);
        s.sample_with_budget(4.,500_000,&p,8.,0.02,100_000,&mut 0.,1);
        assert_eq!(s.ceil,p.peak);assert_eq!(s.mode,Mode::Normal);
    }

    #[test]
    fn recovery_pauses_when_channel_fills_and_reenters_ramp() {
        let mut p = test_policy(); p.mode = ShapeMode::Congestion; p.trigger = 4.;
        let mut s = Shape::new(p.peak); s.mode = Mode::Recovery; s.from = p.min; s.ceil = 6000; s.progress = p.recovery_ramp / 2.;
        s.last = Some((0., 0));
        s.sample_with_budget(2., 1_500_000, &p, 8., 0.9, 100_000, &mut 0.,1);
        assert_eq!(s.ceil, 6000); assert_eq!(s.mode, Mode::Recovery);
        s.sample_with_budget(4., 3_000_000, &p, 8., 0.9, 100_000, &mut 0.,1);
        assert_eq!(s.mode, Mode::Ramp); assert_eq!(s.from, 6000);
    }

    #[test]
    fn unknown_load_does_not_release_busy_restricted_account() {
        let mut p = test_policy(); p.mode = ShapeMode::Congestion; p.recovery = 2.;
        let mut s = Shape::new(p.peak); s.mode = Mode::Limited; s.ceil = p.min; s.last = Some((0., 0));
        let mut budget=f64::INFINITY;
        s.sample_with_budget(2., 500_000, &p, 8., 0.1, 100_000, &mut budget,1);
        assert_eq!(s.mode, Mode::Limited);
    }

    fn quota_policy() -> Policy {
        let mut p = test_policy(); p.mode = ShapeMode::Quota; p.quota_bytes = 1000; p.quota_window = 30.; p.quota_penalty = 15.; p
    }

    #[test]
    fn final_counter_before_disconnect_preserves_partial_quota() {
        let p = quota_policy(); let mut s = Shape::new(p.peak);
        for i in 0..4 {
            let start = i as f64;
            s.attach_class(start, &p);
            s.sample_with_budget(start + 0.2, 300, &p, 8., 0., 100_000, &mut 0.,1);
            s.detach(); s.resume(0.8, &p);
        }
        assert_eq!(s.mode, Mode::Limited);
    }

    #[test]
    fn quota_retains_baseline_across_missing_statistics() {
        let p = quota_policy(); let mut s = Shape::new(p.peak);
        s.attach_quota(0., &p); s.sample(1., 700, &p, 8., 0.);
        s.missing(2., &p); s.sample(3., 1001, &p, 8., 0.);
        assert_eq!(s.mode, Mode::Limited);
    }

    #[test]
    fn quota_long_gap_is_bounded_and_does_not_reset_partial_usage() {
        let p = quota_policy(); let mut s = Shape::new(p.peak);
        s.attach_quota(0., &p); s.sample(1., 700, &p, 1., 0.);
        s.sample(5., 1001, &p, 1., 0.);
        assert_eq!(s.mode, Mode::Limited);
        let mut s = Shape::new(p.peak); s.attach_quota(0., &p);
        s.sample(30_000_001., 500, &p, 8., 0.);
        assert_eq!(s.mode, Mode::Normal); assert!(s.quota <= 500);
    }

    #[test]
    fn quota_reused_class_does_not_charge_old_baseline() {
        let p = quota_policy(); let mut s = Shape::new(p.peak);
        s.baseline_quota(0., 1_000_000, &p);
        s.sample(1., 1_000_500, &p, 8., 0.);
        assert_eq!(s.quota, 500); assert_eq!(s.mode, Mode::Normal);
    }
}
