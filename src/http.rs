use crate::{config::{self,Config},metrics::{Metrics,inc},Event,Queued};
use axum::{Router,body::{Body,to_bytes},extract::{State,Request},http::{Method,header},response::Response};
use std::{sync::{Arc,Mutex,atomic::{AtomicBool,Ordering},mpsc::{SyncSender,TrySendError}},time::{Duration,Instant},net::TcpListener,fs,io::Write,os::unix::fs::OpenOptionsExt,path::Path};
use subtle::ConstantTimeEq;
use std::os::{linux::net::SocketAddrExt, unix::net::{UnixListener, SocketAddr}};
use anyhow::Context;
#[derive(Clone, Copy)]enum Access { Management, Events, Both }
#[derive(Clone)]struct App{access:Access,c:Arc<Config>,tx:SyncSender<Queued>,m:Arc<Metrics>,slots:Arc<tokio::sync::Semaphore>,profile_write:bool,write_lock:Arc<Mutex<()>>}
fn response(code:u16,body:String,content:&str)->Response{Response::builder().status(code).header(header::CONTENT_TYPE,content).header(header::CACHE_CONTROL,"no-store").header("X-Content-Type-Options","nosniff").header("Referrer-Policy","no-referrer").body(Body::from(body)).unwrap()}
fn reply(code:u16)->Response{response(code,if code<300{"{\"ok\":true}"}else{"{\"ok\":false}"}.into(),"application/json")}
fn error(code:u16,e:impl std::fmt::Display)->Response{response(code,serde_json::json!({"error":e.to_string()}).to_string(),"application/json")}
fn authorized(req:&Request,token:&str)->bool{[req.headers().get("x-api-key").and_then(|v|v.to_str().ok()),req.headers().get(header::AUTHORIZATION).and_then(|v|v.to_str().ok()).and_then(|v|v.strip_prefix("Bearer "))].into_iter().flatten().any(|v|bool::from(v.as_bytes().ct_eq(token.as_bytes())))}
fn write_profile(c:&Config,text:&str)->anyhow::Result<()> {let p=Path::new(&c.profiles_file);let dir=p.parent().ok_or_else(||anyhow::anyhow!("no profile directory"))?;let tmp=dir.join(format!(".profiles.{}.tmp",std::process::id()));let result=(||{let mut f=fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(&tmp)?;f.write_all(text.as_bytes())?;f.sync_all()?;fs::rename(&tmp,p)?;Ok::<(),std::io::Error>(())})();if result.is_err(){let _=fs::remove_file(tmp);}result?;Ok(())}
async fn handle(State(a):State<App>,req:Request)->Response{let method=req.method().clone();let path=req.uri().path().to_owned();
 // In Unix mode the TCP management listener never accepts connection events.
 let event_path=path=="/api/connection";
 if (matches!(a.access,Access::Management)&&event_path)||(matches!(a.access,Access::Events)&&!event_path){return reply(404)}
 if method==Method::GET&&path=="/health"{return reply(if a.m.health(){200}else{503})}if method==Method::GET&&path=="/"{return response(200,include_str!("dashboard.html").into(),"text/html; charset=utf-8")}
 if !authorized(&req,&a.c.token){inc(&a.m.rejected);return reply(403)}
 let Ok(_slot)=a.slots.clone().try_acquire_owned()else{inc(&a.m.http_busy);return reply(503)};
 if method==Method::GET{if path=="/api/history"{return response(200,a.m.history_json(),"application/json")}if path=="/api/profiles"{return match config::load_profiles(&a.c){Ok((s,_))=>response(200,s,"application/json"),Err(e)=>error(422,e)}}let data={let r=a.m.report.lock().unwrap();match path.as_str(){"/metrics" if a.c.metrics=>Some((r.prometheus.clone(),"text/plain; version=0.0.4")),"/api/status"=>Some((r.status.clone(),"application/json")),"/api/users"=>Some((r.users.clone(),"application/json")),"/api/flows"=>Some((r.flows.clone(),"application/json")),_=>None}};return match data{Some((s,c))=>response(200,s,c),None=>reply(404)}}
 if method==Method::POST&&path=="/api/reload"{a.m.reload.store(true,Ordering::Relaxed);return reply(202)}
 if method==Method::POST&&(path=="/api/profiles/validate"||path=="/api/profiles"){if path=="/api/profiles"&&!a.profile_write{return error(403,"profile writing disabled")};let body=match tokio::time::timeout(Duration::from_secs(3),to_bytes(req.into_body(),262144)).await{Ok(Ok(b))=>b,_=>return reply(400)};let text=match std::str::from_utf8(&body){Ok(t)=>t,Err(e)=>return error(400,e)};if let Err(e)=config::parse_profiles(&a.c,text){return error(422,e)}if path=="/api/profiles/validate"{return reply(200)}let _lock=a.write_lock.lock().unwrap();if let Err(e)=write_profile(&a.c,text){return error(500,e)}a.m.reload.store(true,Ordering::Relaxed);return reply(202)}
 if method!=Method::POST||path!="/api/connection"{return reply(404)}inc(&a.m.received);
 let body=match tokio::time::timeout(Duration::from_secs(2),to_bytes(req.into_body(),16384)).await{Ok(Ok(b))=>b,_=>{inc(&a.m.rejected);return reply(400)}};
 match serde_json::from_slice::<Event>(&body){Ok(e)=>{a.m.queue_depth.fetch_add(1,Ordering::Relaxed);match a.tx.try_send(Queued{event:e,at:Instant::now()}){Ok(())=>reply(202),Err(TrySendError::Full(_))=>{a.m.queue_depth.fetch_sub(1,Ordering::Relaxed);inc(&a.m.queue_dropped);reply(503)},Err(TrySendError::Disconnected(_))=>{a.m.queue_depth.fetch_sub(1,Ordering::Relaxed);reply(503)}}},Err(_)=>{inc(&a.m.rejected);reply(400)}}
}
// Abstract addresses are scoped to the Linux network namespace. No filesystem entry
// or unlink operation is needed, and bind fails if another listener owns the name.
pub fn bind_events(c:&Config)->anyhow::Result<Option<UnixListener>> {
    if c.event_backend == "http" { return Ok(None); }
    let name=c.unix_socket.strip_prefix('@').context("invalid abstract socket")?;
    let addr=SocketAddr::from_abstract_name(name.as_bytes())?;
    let listener=UnixListener::bind_addr(&addr).with_context(||format!("bind event socket {}",c.unix_socket))?;
    listener.set_nonblocking(true)?;
    Ok(Some(listener))
}
async fn shutdown(stop:Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) { tokio::time::sleep(Duration::from_millis(100)).await; }
}
pub fn serve(listener:TcpListener, events:Option<UnixListener>, tx:SyncSender<Queued>, c:Config, m:Arc<Metrics>, stop:Arc<AtomicBool>, workers:usize,max_http:usize,profile_write:bool)->anyhow::Result<()> {
    let rt=tokio::runtime::Builder::new_multi_thread().worker_threads(workers).enable_all().build()?;
    rt.block_on(async move {
        let listener=tokio::net::TcpListener::from_std(listener)?;
        let access=if events.is_some(){Access::Management}else{Access::Both};
        let base=App{access,c:Arc::new(c),tx,m,slots:Arc::new(tokio::sync::Semaphore::new(max_http)),profile_write,write_lock:Arc::new(Mutex::new(()))};
        let management=Router::new().fallback(handle).with_state(base.clone());
        if let Some(events)=events {
            let events=tokio::net::UnixListener::from_std(events)?;
            let event_app=Router::new().fallback(handle).with_state(App{access:Access::Events,..base});
            let mgmt_stop=stop.clone();
            tokio::try_join!(
                async move {axum::serve(listener,management).with_graceful_shutdown(shutdown(mgmt_stop)).await},
                async move {axum::serve(events,event_app).with_graceful_shutdown(shutdown(stop)).await}
            )?;
        } else {
            axum::serve(listener,management).with_graceful_shutdown(shutdown(stop)).await?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Read,net::TcpStream,os::unix::net::UnixStream,sync::mpsc,thread};
    const TOKEN:&str="synthetic-unit-test-token-123";
    const EVENT:&str=r#"{"email":"test","inboundTag":"DEFAULT","source":"tcp:127.0.0.1:23456","inboundLocal":"tcp:127.0.0.1:11112"}"#;
    fn request(mut stream:impl Read+Write, method:&str,path:&str,token:&str,body:&str)->u16 {
        write!(stream,"{method} {path} HTTP/1.0\r\nHost: localhost\r\nX-API-Key: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        let mut reply=String::new();stream.read_to_string(&mut reply).unwrap();
        reply.split_whitespace().nth(1).unwrap().parse().unwrap()
    }
    fn run_case(mode:&str){
        let name=format!("@shape-test-{}-{mode}",std::process::id());
        let c=Config::parse(&serde_json::json!({"webhook_token":TOKEN,"event_backend":mode,"unix_socket":name}).to_string()).unwrap();
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();
        let addr=listener.local_addr().unwrap();listener.set_nonblocking(true).unwrap();
        let events=bind_events(&c).unwrap();
        assert_eq!(events.is_some(),mode=="unix");
        if events.is_some(){assert!(bind_events(&c).is_err());}
        let stop=Arc::new(AtomicBool::new(false));let m=Arc::new(Metrics::new());
        let (tx,rx)=mpsc::sync_channel(4);let s=stop.clone();let mm=m.clone();
        let thread=thread::spawn(move||serve(listener,events,tx,c,mm,s,2,16,false));
        let tcp=||{let s=TcpStream::connect(addr).unwrap();s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();s.set_write_timeout(Some(Duration::from_secs(5))).unwrap();s};
        assert_eq!(request(tcp(),"GET","/api/status",TOKEN,""),200);
        if mode=="unix" {
            let unix=||{let s=UnixStream::connect_addr(&SocketAddr::from_abstract_name(name[1..].as_bytes()).unwrap()).unwrap();s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();s.set_write_timeout(Some(Duration::from_secs(5))).unwrap();s};
            assert_eq!(request(tcp(),"POST","/api/connection",TOKEN,EVENT),404);
            assert_eq!(request(unix(),"GET","/api/status",TOKEN,""),404);
            assert_eq!(request(unix(),"POST","/api/connection","bad",EVENT),403);
            assert_eq!(request(unix(),"POST","/api/connection",TOKEN,"{"),400);
            assert_eq!(request(unix(),"POST","/api/connection",TOKEN,EVENT),202);
        }else{
            assert_eq!(request(tcp(),"POST","/api/connection","bad",EVENT),403);
            assert_eq!(request(tcp(),"POST","/api/connection",TOKEN,EVENT),202);
        }
        let event=rx.recv_timeout(Duration::from_secs(2)).unwrap();assert_eq!(event.event.email,"test");assert!(rx.try_recv().is_err());
        stop.store(true,Ordering::Relaxed);thread.join().unwrap().unwrap();
        if mode=="unix" {assert!(UnixListener::bind_addr(&SocketAddr::from_abstract_name(name[1..].as_bytes()).unwrap()).is_ok());}
    }
    #[test]fn unix_events_and_tcp_management(){run_case("unix")}
    #[test]fn explicit_http_fallback(){run_case("http")}
}
