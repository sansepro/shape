use crate::{config::Config,metrics::{Metrics,inc},Event,Queued};
use axum::{body::{Body,to_bytes},extract::{State,Request},http::{Method,header},response::Response};
use std::{sync::{Arc,atomic::{AtomicBool,Ordering},mpsc::{SyncSender,TrySendError}},time::{Duration,Instant},net::TcpListener};
use subtle::ConstantTimeEq;
use std::os::{linux::net::SocketAddrExt, unix::net::{UnixListener, SocketAddr}};
use anyhow::Context;
use hyper::{server::conn::http1,service::service_fn};
use hyper_util::rt::{TokioIo,TokioTimer};
use tokio::io::{AsyncRead,AsyncWrite};
use std::convert::Infallible;
#[derive(Clone, Copy)]enum Access { Management, Events, Both }
#[derive(Clone)]struct App{access:Access,c:Arc<Config>,tx:SyncSender<Queued>,m:Arc<Metrics>,slots:Arc<tokio::sync::Semaphore>}
fn response(code:u16,body:String,content:&str)->Response{Response::builder().status(code).header(header::CONTENT_TYPE,content).header(header::CACHE_CONTROL,"no-store").header("X-Content-Type-Options","nosniff").header("Referrer-Policy","no-referrer").body(Body::from(body)).unwrap()}
fn reply(code:u16)->Response{response(code,if code<300{"{\"ok\":true}"}else{"{\"ok\":false}"}.into(),"application/json")}
fn error(code:u16,e:impl std::fmt::Display)->Response{response(code,serde_json::json!({"error":e.to_string()}).to_string(),"application/json")}
fn authorized(req:&Request,token:&str)->bool{[req.headers().get("x-api-key").and_then(|v|v.to_str().ok()),req.headers().get(header::AUTHORIZATION).and_then(|v|v.to_str().ok()).and_then(|v|v.strip_prefix("Bearer "))].into_iter().flatten().any(|v|bool::from(v.as_bytes().ct_eq(token.as_bytes())))}
async fn handle(State(a):State<App>,req:Request)->Response{let method=req.method().clone();let path=req.uri().path().to_owned();
 // In Unix mode the TCP management listener never accepts connection events.
 let event_path=path=="/api/connection";
 if (matches!(a.access,Access::Management)&&event_path)||(matches!(a.access,Access::Events)&&!event_path){return reply(404)}
 if method==Method::GET&&path=="/health"{return reply(if a.m.health(){200}else{503})}if path=="/"{return reply(404)}
 if !authorized(&req,&a.c.token){inc(&a.m.rejected);return reply(403)}
 let Ok(_slot)=a.slots.clone().try_acquire_owned()else{inc(&a.m.http_busy);return reply(503)};
 if method==Method::GET{if path=="/api/users"{a.m.local_accounts_until.store(crate::state::now()+10,Ordering::Relaxed);let deadline=Instant::now()+Duration::from_secs(8);loop{let data={let r=a.m.report.lock().unwrap();if r.accounts_ready{Some(r.users_json())}else{None}};if let Some(s)=data{return response(200,s,"application/json")}if Instant::now()>=deadline{return reply(503)}tokio::time::sleep(Duration::from_millis(50)).await;}}if path=="/api/history"{return response(200,a.m.history_json(),"application/json")}if path=="/api/profiles"{return response(200,a.m.profiles.lock().unwrap().clone(),"application/json")}let data={let r=a.m.report.lock().unwrap();match path.as_str(){"/metrics" if a.c.metrics=>Some((r.prometheus.clone(),"text/plain; version=0.0.4")),"/api/status"=>Some((r.status.clone(),"application/json")),"/api/flows"=>Some((r.flows.clone(),"application/json")),_=>None}};return match data{Some((s,c))=>response(200,s,c),None=>reply(404)}}
 if method==Method::POST&&(path=="/api/reload"||path.starts_with("/api/profiles")){return error(403,"configuration is managed by Controller")}
 if method!=Method::POST||path!="/api/connection"{return reply(404)}inc(&a.m.received);
 let body=match tokio::time::timeout(Duration::from_secs(2),to_bytes(req.into_body(),16384)).await{Ok(Ok(b))=>b,_=>{inc(&a.m.rejected);return reply(400)}};
 match serde_json::from_slice::<Event>(&body){Ok(e)=>{let key=match e.key(){Ok(key)=>key,Err(_)=>{inc(&a.m.rejected);return reply(400)}};let depth=a.m.queue_depth.fetch_add(1,Ordering::Relaxed)+1;match a.tx.try_send(Queued{event:e,key,at:Instant::now()}){Ok(())=>{a.m.queue_high_water.fetch_max(depth.min(a.c.queue_size as u64),Ordering::Relaxed);reply(202)},Err(TrySendError::Full(_))=>{a.m.queue_depth.fetch_sub(1,Ordering::Relaxed);inc(&a.m.queue_dropped);reply(503)},Err(TrySendError::Disconnected(_))=>{a.m.queue_depth.fetch_sub(1,Ordering::Relaxed);reply(503)}}},Err(_)=>{inc(&a.m.rejected);reply(400)}}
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
// Limit accepted sockets before Hyper reads a single byte. Each listener has
// an independent connection and request budget in Unix mode.
const HEADER_TIMEOUT:Duration=Duration::from_secs(5);
const CONNECTION_TIMEOUT:Duration=Duration::from_secs(30);
fn spawn_connection<I>(io:I,base:App,connections:&Arc<tokio::sync::Semaphore>)
where I:AsyncRead+AsyncWrite+Unpin+Send+'static {
    let Ok(permit)=connections.clone().try_acquire_owned()else{inc(&base.m.http_busy);return};
    tokio::spawn(async move {
        let _permit=permit;
        let service=service_fn(move |req:hyper::Request<hyper::body::Incoming>|{
            let a=base.clone();async move{Ok::<Response,Infallible>(handle(State(a),req.map(Body::new)).await)}
        });
        let mut builder=http1::Builder::new();
        builder.timer(TokioTimer::new()).header_read_timeout(HEADER_TIMEOUT).max_headers(64).max_buf_size(32*1024);
        let _=tokio::time::timeout(CONNECTION_TIMEOUT,builder.serve_connection(TokioIo::new(io),service)).await;
    });
}
async fn tcp_loop(listener:tokio::net::TcpListener,base:App,stop:Arc<AtomicBool>,max:usize)->anyhow::Result<()> {
    let connections=Arc::new(tokio::sync::Semaphore::new(max));
    let halt=shutdown(stop);tokio::pin!(halt);
    loop{tokio::select!{_=&mut halt=>return Ok(()),accepted=listener.accept()=>{let (io,_)=accepted?;spawn_connection(io,base.clone(),&connections);}}}
}
async fn unix_loop(listener:tokio::net::UnixListener,base:App,stop:Arc<AtomicBool>,max:usize)->anyhow::Result<()> {
    let connections=Arc::new(tokio::sync::Semaphore::new(max));
    let halt=shutdown(stop);tokio::pin!(halt);
    loop{tokio::select!{_=&mut halt=>return Ok(()),accepted=listener.accept()=>{let (io,_)=accepted?;spawn_connection(io,base.clone(),&connections);}}}
}
pub fn serve(listener:TcpListener, events:Option<UnixListener>, tx:SyncSender<Queued>, c:Config, m:Arc<Metrics>, stop:Arc<AtomicBool>, workers:usize,max_http:usize)->anyhow::Result<()> {
    let rt=tokio::runtime::Builder::new_multi_thread().worker_threads(workers).enable_all().build()?;
    rt.block_on(async move {
        let listener=tokio::net::TcpListener::from_std(listener)?;
        let access=if events.is_some(){Access::Management}else{Access::Both};
        let base=App{access,c:Arc::new(c),tx,m,slots:Arc::new(tokio::sync::Semaphore::new(max_http))};
        if let Some(events)=events {
            let events=tokio::net::UnixListener::from_std(events)?;
            let event_app=App{access:Access::Events,slots:Arc::new(tokio::sync::Semaphore::new(max_http)),..base.clone()};
            tokio::try_join!(tcp_loop(listener,base,stop.clone(),max_http),unix_loop(events,event_app,stop,max_http))?;
        } else {tcp_loop(listener,base,stop,max_http).await?;}
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{Read,Write},net::TcpStream,os::unix::net::UnixStream,sync::mpsc,thread};
    const TOKEN:&str="synthetic-unit-test-token-123";
    const EVENT:&str=r#"{"email":"test","inboundTag":"DEFAULT","source":"tcp:127.0.0.1:23456","inboundLocal":"tcp:127.0.0.1:11112"}"#;
    fn request_raw(mut stream:impl Read+Write, method:&str,path:&str,token:&str,body:&str)->String {
        write!(stream,"{method} {path} HTTP/1.0\r\nHost: localhost\r\nX-API-Key: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        let mut reply=String::new();stream.read_to_string(&mut reply).unwrap();
        reply
    }
    fn status(reply:&str)->u16 {reply.split_whitespace().nth(1).unwrap().parse().unwrap()}
    fn request(stream:impl Read+Write,method:&str,path:&str,token:&str,body:&str)->u16 {
        status(&request_raw(stream,method,path,token,body))
    }
    fn run_case(mode:&str){
        let name=format!("@shape-test-{}-{mode}",std::process::id());
        let c=Config::parse(&serde_json::json!({"webhook_token":TOKEN,"event_backend":mode,"unix_socket":name,"dry_run":true}).to_string()).unwrap();
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();
        let addr=listener.local_addr().unwrap();listener.set_nonblocking(true).unwrap();
        let events=bind_events(&c).unwrap();
        assert_eq!(events.is_some(),mode=="unix");
        if events.is_some(){assert!(bind_events(&c).is_err());}
        let stop=Arc::new(AtomicBool::new(false));let m=Arc::new(Metrics::new());
        let (tx,rx)=mpsc::sync_channel(4);let s=stop.clone();let mm=m.clone();
        // The HTTP listener does not publish account snapshots itself. Exercise
        // the real publisher, without installing TC rules or reading live sockets.
        let producer_config=c.clone();
        let thread=thread::spawn(move||serve(listener,events,tx,c,mm,s,2,16));
        let tcp=||{let s=TcpStream::connect(addr).unwrap();s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();s.set_write_timeout(Some(Duration::from_secs(5))).unwrap();s};
        assert_eq!(request(tcp(),"GET","/api/status",TOKEN,""),200);
        assert_eq!(request(tcp(),"GET","/","", ""),404);
        assert_eq!(request(tcp(),"GET","/",TOKEN,""),404);
        assert_eq!(request(tcp(),"GET","/api/users","bad",""),403);
        assert_eq!(m.local_accounts_until.load(Ordering::Relaxed),0);
        assert!(!m.report.lock().unwrap().accounts_ready);
        let publisher_metrics=m.clone();
        let (ready_tx,ready_rx)=mpsc::sync_channel(1);
        let publisher=std::thread::spawn(move||{
            let profiles=crate::config::parse_profiles(&producer_config,"{}").unwrap();
            let p=profiles["DEFAULT"].clone();
            let mut ctl=crate::Controller::new(producer_config,profiles,"{}".into(),publisher_metrics.clone());
            ctl.users.insert(crate::state::Account{tag:"DEFAULT".into(),email:"000123".into()},crate::User{id:16,shape:[crate::adaptive::Shape::new(p.peak),crate::adaptive::Shape::new(p.peak)],rate:p.min,policy:p,connections:0});
            // No snapshot should be exposed before an authenticated request.
            ctl.publish();
            assert!(!publisher_metrics.report.lock().unwrap().accounts_ready);
            ready_tx.send(()).unwrap();
            let deadline=Instant::now()+Duration::from_secs(5);
            while publisher_metrics.local_accounts_until.load(Ordering::Relaxed)<=crate::state::now(){
                assert!(Instant::now()<deadline,"authenticated account request did not request publication");
                std::thread::sleep(Duration::from_millis(10));
            }
            ctl.publish();
        });
        ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let reply=request_raw(tcp(),"GET","/api/users",TOKEN,"");
        publisher.join().unwrap();
        assert_eq!(status(&reply),200);
        let (_,body)=reply.split_once("\r\n\r\n").unwrap();
        let users:serde_json::Value=serde_json::from_str(body).unwrap();
        assert_eq!(users["total"].as_u64(),Some(1));
        assert_eq!(users["truncated"].as_bool(),Some(false));
        assert_eq!(users["accounts"][0]["email"].as_str(),Some("000123"));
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
        // Xray's email is an opaque account identifier, not a mail address.
        let send=|body:&str|{
            if mode=="unix" {
                let stream=UnixStream::connect_addr(&SocketAddr::from_abstract_name(name[1..].as_bytes()).unwrap()).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                request(stream,"POST","/api/connection",TOKEN,body)
            }else{request(tcp(),"POST","/api/connection",TOKEN,body)}
        };
        let mut body:serde_json::Value=serde_json::from_str(EVENT).unwrap();
        for id in ["123","000123","AbC","user-42","пользователь","user@example.test"] {
            body["email"]=serde_json::json!(id);
            assert_eq!(send(&body.to_string()),202);
            assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap().event.email,id);
        }
        for id in [serde_json::json!(""),serde_json::json!("a\u{0000}b"),serde_json::json!("x".repeat(257)),serde_json::json!(123)] {
            body["email"]=id;
            assert_eq!(send(&body.to_string()),400);
            assert!(rx.try_recv().is_err());
        }
        stop.store(true,Ordering::Relaxed);thread.join().unwrap().unwrap();
        if mode=="unix" {assert!(UnixListener::bind_addr(&SocketAddr::from_abstract_name(name[1..].as_bytes()).unwrap()).is_ok());}
    }
    #[test]fn unix_events_and_tcp_management(){run_case("unix")}
    #[test]fn explicit_http_fallback(){run_case("http")}
    #[test]fn users_without_publisher_returns_503(){
        let c=Config::parse(&serde_json::json!({"webhook_token":TOKEN,"event_backend":"http","dry_run":true}).to_string()).unwrap();
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();
        let addr=listener.local_addr().unwrap();listener.set_nonblocking(true).unwrap();
        let stop=Arc::new(AtomicBool::new(false));let m=Arc::new(Metrics::new());
        let (tx,_rx)=mpsc::sync_channel(4);let s=stop.clone();let mm=m.clone();
        let worker=thread::spawn(move||serve(listener,None,tx,c,mm,s,2,16));
        let client=TcpStream::connect(addr).unwrap();client.set_read_timeout(Some(Duration::from_secs(12))).unwrap();client.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
        let result=request(client,"GET","/api/users",TOKEN,"");
        stop.store(true,Ordering::Relaxed);worker.join().unwrap().unwrap();
        assert_eq!(result,503);assert!(!m.report.lock().unwrap().accounts_ready);
    }
    #[test]fn slow_headers_bounded_on_both_listeners(){
        let name=format!("@shape-test-slow-{}",std::process::id());
        let c=Config::parse(&serde_json::json!({"webhook_token":TOKEN,"event_backend":"unix","unix_socket":name}).to_string()).unwrap();
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();let addr=listener.local_addr().unwrap();listener.set_nonblocking(true).unwrap();let events=bind_events(&c).unwrap();
        let stop=Arc::new(AtomicBool::new(false));let m=Arc::new(Metrics::new());let (tx,_rx)=mpsc::sync_channel(4);let s=stop.clone();let mm=m.clone();
        let worker=thread::spawn(move||serve(listener,events,tx,c,mm,s,2,1));
        let tcp=||{let s=TcpStream::connect(addr).unwrap();s.set_read_timeout(Some(Duration::from_secs(8))).unwrap();s};
        let unix=||{let s=UnixStream::connect_addr(&SocketAddr::from_abstract_name(name[1..].as_bytes()).unwrap()).unwrap();s.set_read_timeout(Some(Duration::from_secs(8))).unwrap();s};
        let mut a=tcp();a.write_all(b"GET /health HTTP/1.1\r\nHost: local").unwrap();
        let mut b=unix();b.write_all(b"POST /api/connection HTTP/1.1\r\nHost: local").unwrap();
        let mut excess=tcp();let mut excess_unix=unix();let mut byte=[0];
        fn closed(r:std::io::Result<usize>)->bool{matches!(r,Ok(0))||r.as_ref().err().is_some_and(|e|matches!(e.kind(),std::io::ErrorKind::ConnectionReset|std::io::ErrorKind::BrokenPipe))}
        assert!(closed(excess.read(&mut byte)));assert!(closed(excess_unix.read(&mut byte)));
        assert!(m.http_busy.load(Ordering::Relaxed)>=2);
        let mut response=Vec::new();let end=a.read_to_end(&mut response);assert!(end.is_ok()||end.as_ref().err().is_some_and(|e|e.kind()==std::io::ErrorKind::ConnectionReset));let mut response=Vec::new();let end=b.read_to_end(&mut response);assert!(end.is_ok()||end.as_ref().err().is_some_and(|e|e.kind()==std::io::ErrorKind::ConnectionReset));
        // Timeout closes the session (Hyper may first send 408).
        thread::sleep(Duration::from_millis(100));
        assert_eq!(request(tcp(),"GET","/api/status",TOKEN,""),200);
        assert_eq!(request(unix(),"POST","/api/connection",TOKEN,EVENT),202);
        stop.store(true,Ordering::Relaxed);worker.join().unwrap().unwrap();
    }

}
