use super::*;

fn local_api(action:&str)->Result<()> {let (method,path)=match action{"--status"|"status"=>("GET","/api/status"),"--users"|"users"=>("GET","/api/users"),"--flows"|"flows"=>("GET","/api/flows"),"--metrics"|"metrics"=>("GET","/metrics"),"--history"|"history"=>("GET","/api/history"),"--profiles"|"profiles"=>("GET","/api/profiles"),_=>bail!("unknown argument {action}")};println!("{}",api_request(method,path)?);Ok(())}
fn api_request(method:&str,path:&str)->Result<String>{let c=current_config()?;let port=c.port;let token=c.token;let mut s=TcpStream::connect_timeout(&([127,0,0,1],port).into(),Duration::from_secs(2))?;s.set_read_timeout(Some(Duration::from_secs(10)))?;s.set_write_timeout(Some(Duration::from_secs(2)))?;write!(s,"{method} {path} HTTP/1.0\r\nHost: localhost\r\nX-API-Key: {token}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;let mut r=String::new();s.take(32*1024*1024).read_to_string(&mut r)?;let (head,body)=r.split_once("\r\n\r\n").context("invalid HTTP reply")?;if !head.starts_with("HTTP/1.1 200")&&!head.starts_with("HTTP/1.0 200")&&!head.starts_with("HTTP/1.1 202")&&!head.starts_with("HTTP/1.0 202"){bail!("API status: {}",head.lines().next().unwrap_or("unknown"))}Ok(body.to_owned())}
fn health()->Result<()> {let port=current_config()?.port;let mut s=TcpStream::connect_timeout(&([127,0,0,1],port).into(),Duration::from_secs(2))?;s.set_read_timeout(Some(Duration::from_secs(2)))?;s.set_write_timeout(Some(Duration::from_secs(2)))?;s.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;let mut r=String::new();std::io::BufRead::read_line(&mut std::io::BufReader::new(s),&mut r)?;if !r.starts_with("HTTP/1.1 200")&&!r.starts_with("HTTP/1.0 200"){bail!("health HTTP failure")};Ok(())}
pub(super) struct Ingress {pub(super) rx:Receiver<Queued>,stop:Arc<AtomicBool>,thread:Option<thread::JoinHandle<Result<()>>>,m:Arc<Metrics>}
impl Ingress {
    fn start(c:&Config,m:Arc<Metrics>)->Result<Self>{
        let socket=socket2::Socket::new(socket2::Domain::IPV4,socket2::Type::STREAM,Some(socket2::Protocol::TCP))?;socket.set_reuse_address(true)?;socket.bind(&std::net::SocketAddr::from(([127,0,0,1],c.port)).into()).context("bind management API")?;socket.listen(128)?;socket.set_nonblocking(true)?;let listener:std::net::TcpListener=socket.into();
        let events=http::bind_events(c)?;let (tx,rx)=mpsc::sync_channel(c.queue_size);let stop=Arc::new(AtomicBool::new(false));let s=stop.clone();let cfg=c.clone();let mm=m.clone();
        let thread=thread::spawn(move||{let workers=cfg.workers;let max_http=cfg.max_http;http::serve(listener,events,tx,cfg,mm,s,workers,max_http)});
        Ok(Self{rx,stop,thread:Some(thread),m})
    }
    pub(super) fn different(a:&Config,b:&Config)->bool{a.port!=b.port||a.event_backend!=b.event_backend||a.unix_socket!=b.unix_socket||a.token!=b.token||a.queue_size!=b.queue_size||a.workers!=b.workers||a.max_http!=b.max_http||a.metrics!=b.metrics}
    fn halt(&mut self){self.stop.store(true,Ordering::Relaxed);if let Some(t)=self.thread.take(){let _=t.join();}let n=self.rx.try_iter().count() as u64;self.m.queue_depth.fetch_sub(n,Ordering::Relaxed);self.m.queue_dropped.fetch_add(n,Ordering::Relaxed);}
    pub(super) fn replace(&mut self,c:&Config,m:Arc<Metrics>)->Result<()> {self.halt();*self=Self::start(c,m)?;Ok(())}
}
impl Drop for Ingress{fn drop(&mut self){self.halt();}}
fn current_config()->Result<Config>{let url=managed::controller_url()?;Ok(managed::cached(&url)?.context("configuration not synchronized")?.validate()?.0)}
pub(crate) fn run()->Result<()> {
    if let Some(action)=std::env::args().nth(1){if action=="--help"||action=="help"{println!("shape-agent\nCommands: status users flows history profiles metrics health check");return Ok(())}if action=="check"{current_config()?;println!("OK");return Ok(())}if action=="--health"||action=="health"{return health()}return local_api(&action)}
    let _lock=state::lock()?;let url=managed::controller_url()?;let stop=Arc::new(AtomicBool::new(false));signal_hook::flag::register(signal_hook::consts::SIGTERM,stop.clone())?;signal_hook::flag::register(signal_hook::consts::SIGINT,stop.clone())?;
    let m=Arc::new(Metrics::new());let (tx,updates)=mpsc::sync_channel(2);let cache=managed::cached(&url)?;managed::start(url.clone(),m.clone(),stop.clone(),tx);
    let mut cached=cache;
    let (mut ctl,mut ingress,backend)=loop{
        if stop.load(Ordering::Relaxed){return Ok(())}
        let (snapshot,reply)=if let Some(s)=cached.take(){(s,None)}else{match updates.recv_timeout(Duration::from_millis(200)){Ok(u)=>(u.snapshot,Some(u.result)),Err(mpsc::RecvTimeoutError::Timeout)=>continue,Err(_)=>bail!("control worker stopped")}};
        let initial=(||->Result<(Controller,Ingress,diag::Backend)>{let(c,p,text)=snapshot.validate()?;let backend=diag::Backend::select(&c.socket_backend)?;let ingress=Ingress::start(&c,m.clone())?;let mut ctl=Controller::new(c.clone(),p,text,m.clone());if let Err(e)=ctl.tc.setup(&c){let _=ctl.tc.cleanup();return Err(e)}ctl.restore();if let Err(e)=snapshot.save(&url){let _=ctl.tc.cleanup();return Err(e)}Ok((ctl,ingress,backend))})();
        match initial{Ok((mut ctl,ingress,backend))=>{m.revision.store(snapshot.revision,Ordering::Release);*m.profiles.lock().unwrap()=ctl.profile_text.clone();ctl.publish();if let Some(r)=reply{let _=r.send(Ok(()));}println!("shape-agent revision={} backend={} classifier={}",snapshot.revision,ctl.tc.backend(),ctl.tc.classifier());break (ctl,ingress,backend)},Err(e)=>{if let Some(r)=reply{let _=r.send(Err(format!("{e:#}")));eprintln!("initial configuration rejected: {e:#}");}else{return Err(e)}}}
    };
    let result=ctl.work(&mut ingress,&stop,backend,&updates,&url);stop.store(true,Ordering::Relaxed);ingress.halt();if result.is_ok(){ctl.capture_all_quota();ctl.save();}let cleanup=ctl.tc.cleanup();if let Err(e)=cleanup{eprintln!("cleanup failed: {e:#}");if result.is_ok(){return Err(e)}}result
}
