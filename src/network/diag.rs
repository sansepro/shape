//! Linux SOCK_DIAG_BY_FAMILY: established TCP sockets, stable kernel cookie.
use anyhow::{bail, Context, Result};
use std::{collections::HashMap, net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr}, os::fd::{AsRawFd, FromRawFd, OwnedFd}, io};
pub type Key=(SocketAddr,SocketAddr); // local, remote
pub type Cookie=[u32;2];
pub type Snapshot=HashMap<Key,Cookie>;
fn u16n(b:&[u8])->u16{u16::from_ne_bytes(b[..2].try_into().unwrap())}
fn u32n(b:&[u8])->u32{u32::from_ne_bytes(b[..4].try_into().unwrap())}
pub fn normalize(ip:IpAddr)->IpAddr {match ip{IpAddr::V6(v)=>v.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v)),x=>x}}
pub fn endpoint(s:&str)->Result<SocketAddr>{
    let s=s.strip_prefix("tcp:").unwrap_or(s);
    let (a,p)=s.rsplit_once(':').context("missing port separator")?;
    let a=a.trim_start_matches('[').trim_end_matches(']');
    if a.contains('%'){bail!("scoped IPv6 unsupported")}
    let ip=normalize(a.parse().context("invalid IP")?);let port:u16=p.parse().context("invalid port")?;
    if port==0 || ip.is_unspecified(){bail!("zero port or wildcard; check trustedXForwardedFor")}
    Ok(SocketAddr::new(ip,port))
}
fn addr(f:u8,b:&[u8],port:u16)->SocketAddr{
    let ip=if f==libc::AF_INET as u8{IpAddr::V4(Ipv4Addr::new(b[0],b[1],b[2],b[3]))}else{IpAddr::V6(Ipv6Addr::from(<[u8;16]>::try_from(&b[..16]).unwrap()))};SocketAddr::new(normalize(ip),port)
}
fn dump(family:u8,out:&mut Snapshot)->Result<()> {
    let raw=unsafe{libc::socket(libc::AF_NETLINK,libc::SOCK_RAW|libc::SOCK_CLOEXEC,libc::NETLINK_SOCK_DIAG)};
    if raw<0{return Err(io::Error::last_os_error().into())}let fd=unsafe{OwnedFd::from_raw_fd(raw)};let raw=fd.as_raw_fd();
    let timeout=libc::timeval{tv_sec:3,tv_usec:0};
    if unsafe{libc::setsockopt(raw,libc::SOL_SOCKET,libc::SO_RCVTIMEO,&timeout as *const _ as *const libc::c_void,std::mem::size_of_val(&timeout) as libc::socklen_t)}<0{return Err(io::Error::last_os_error().into())}
    let mut kernel:libc::sockaddr_nl=unsafe{std::mem::zeroed()};kernel.nl_family=libc::AF_NETLINK as u16;
    // nlmsghdr (16), inet_diag_req_v2 (56); native endian except network addresses/ports.
    let mut req=[0u8;72];req[0..4].copy_from_slice(&72u32.to_ne_bytes());req[4..6].copy_from_slice(&20u16.to_ne_bytes());req[6..8].copy_from_slice(&0x301u16.to_ne_bytes());req[8..12].copy_from_slice(&1u32.to_ne_bytes());req[16]=family;req[17]=libc::IPPROTO_TCP as u8;req[20..24].copy_from_slice(&2u32.to_ne_bytes());req[64..72].fill(0xff);
    if unsafe{libc::sendto(raw,req.as_ptr().cast(),req.len(),0,&kernel as *const _ as *const libc::sockaddr,std::mem::size_of_val(&kernel) as libc::socklen_t)} != req.len() as isize{return Err(io::Error::last_os_error().into())}
    let mut buf=vec![0u8;1024*1024];
    loop {
        let n=unsafe{libc::recv(raw,buf.as_mut_ptr().cast(),buf.len(),libc::MSG_TRUNC)};
        if n<0{return Err(io::Error::last_os_error().into())}if n==0 || n as usize>buf.len(){bail!("truncated sock_diag response")}
        let mut i=0;let n=n as usize;
        while i+16<=n {
            let len=u32n(&buf[i..]) as usize;if len<16||i+len>n{bail!("invalid netlink frame")}
            let typ=u16n(&buf[i+4..]);let flags=u16n(&buf[i+6..]);let seq=u32n(&buf[i+8..]);let p=&buf[i+16..i+len];
            if seq!=1 || flags&0x10!=0{bail!("interrupted sock_diag dump")}
            match typ {
                3=>{if p.len()>=4 && u32n(p)!=0{bail!("sock_diag dump error")};return Ok(())},
                2=>{if p.len()<4{bail!("short netlink error")};let e=u32n(p) as i32;if e!=0{return Err(io::Error::from_raw_os_error(-e).into())}},
                4=>bail!("sock_diag overrun"),
                20 if p.len()>=72 && p[0]==family && p[1]==1=>{
                    let l=addr(family,&p[8..24],u16::from_be_bytes([p[4],p[5]]));let r=addr(family,&p[24..40],u16::from_be_bytes([p[6],p[7]]));
                    let cookie=[u32n(&p[44..]),u32n(&p[48..])];if cookie!=[u32::MAX;2]{out.insert((l,r),cookie);}
                },_=>{}
            }
            i+=(len+3)&!3;
        }
    }
}
pub fn snapshot()->Result<Snapshot>{let mut out=HashMap::new();dump(libc::AF_INET as u8,&mut out)?;if let Err(e)=dump(libc::AF_INET6 as u8,&mut out){if !matches!(e.downcast_ref::<io::Error>().and_then(io::Error::raw_os_error),Some(libc::EAFNOSUPPORT)|Some(libc::EPROTONOSUPPORT)){return Err(e)}}Ok(out)}
// Exact socket query: no stale cross-batch tuple cache. For IPv4 also try a v4-mapped IPv6 socket.
fn exact_socket()->Result<OwnedFd>{
    let raw=unsafe{libc::socket(libc::AF_NETLINK,libc::SOCK_RAW|libc::SOCK_CLOEXEC,libc::NETLINK_SOCK_DIAG)};if raw<0{return Err(io::Error::last_os_error().into())}let fd=unsafe{OwnedFd::from_raw_fd(raw)};let raw=fd.as_raw_fd();let timeout=libc::timeval{tv_sec:0,tv_usec:250000};if unsafe{libc::setsockopt(raw,libc::SOL_SOCKET,libc::SO_RCVTIMEO,&timeout as *const _ as *const libc::c_void,std::mem::size_of_val(&timeout) as libc::socklen_t)}<0{return Err(io::Error::last_os_error().into())}
    Ok(fd)
}
fn exact(fd:&OwnedFd,k:&Key,family:u8,seq:u32)->Result<Option<Cookie>>{
    let raw=fd.as_raw_fd();
    let mut req=[0u8;72];req[..4].copy_from_slice(&72u32.to_ne_bytes());req[4..6].copy_from_slice(&20u16.to_ne_bytes());req[6..8].copy_from_slice(&1u16.to_ne_bytes());req[8..12].copy_from_slice(&seq.to_ne_bytes());req[16]=family;req[17]=libc::IPPROTO_TCP as u8;req[20..24].copy_from_slice(&2u32.to_ne_bytes());req[24..26].copy_from_slice(&k.0.port().to_be_bytes());req[26..28].copy_from_slice(&k.1.port().to_be_bytes());
    for (a,o) in [(k.0.ip(),28),(k.1.ip(),44)]{match a{IpAddr::V4(v) if family==libc::AF_INET as u8=>req[o..o+4].copy_from_slice(&v.octets()),IpAddr::V4(v)=>req[o..o+16].copy_from_slice(&v.to_ipv6_mapped().octets()),IpAddr::V6(v)=>req[o..o+16].copy_from_slice(&v.octets())}}req[64..72].fill(0xff);
    let mut kernel:libc::sockaddr_nl=unsafe{std::mem::zeroed()};kernel.nl_family=libc::AF_NETLINK as u16;if unsafe{libc::sendto(raw,req.as_ptr().cast(),req.len(),0,&kernel as *const _ as *const libc::sockaddr,std::mem::size_of_val(&kernel) as libc::socklen_t)}!=req.len() as isize{return Err(io::Error::last_os_error().into())}
    let mut buf=[0u8;8192];let n=unsafe{libc::recv(raw,buf.as_mut_ptr().cast(),buf.len(),libc::MSG_TRUNC)};if n<0{return Err(io::Error::last_os_error().into())}if n<16||n as usize>buf.len(){bail!("short exact reply")};let len=u32n(&buf) as usize;if len<16||len>n as usize||u32n(&buf[8..])!=seq{bail!("invalid exact reply")};let p=&buf[16..len];match u16n(&buf[4..]){2 if p.len()>=4=>{let e=u32n(p) as i32;if e== -libc::ENOENT||e== -libc::ESRCH{return Ok(None)}if e!=0{return Err(io::Error::from_raw_os_error(-e).into())}Ok(None)},20 if p.len()>=72=>{if p[0]!=family||p[1]!=1{return Ok(None)}let l=addr(family,&p[8..24],u16::from_be_bytes([p[4],p[5]]));let r=addr(family,&p[24..40],u16::from_be_bytes([p[6],p[7]]));let cookie=[u32n(&p[44..]),u32n(&p[48..])];if (l,r)!=*k||cookie==[u32::MAX;2]{bail!("exact query mismatch")};Ok(Some(cookie))},_=>bail!("unexpected exact reply")}
}
fn parse_ss(text:&str)->Snapshot{let mut out=HashMap::new();for l in text.lines(){let p:Vec<&str>=l.split_whitespace().collect();if p.len()<5{continue}let (Ok(local),Ok(remote))=(endpoint(p[2]),endpoint(p[3]))else{continue};let Some(c)=p[4..].iter().find_map(|s|s.strip_prefix("sk:").and_then(|v|u64::from_str_radix(v,16).ok()))else{continue};out.insert((local,remote),[c as u32,(c>>32) as u32]);}out}
#[derive(Clone,Copy,Debug)]pub enum Backend{Netlink,Ss}
impl Backend{
    pub fn select(mode:&str)->Result<Self>{match mode{"netlink"=>{snapshot()?;Ok(Self::Netlink)},"ss"=>{Self::Ss.read()?;Ok(Self::Ss)},"auto"=>match snapshot(){Ok(_)=>Ok(Self::Netlink),Err(e)=>{eprintln!("SOCK_DIAG unavailable ({e:#}); using batched ss snapshots");Self::Ss.read()?;Ok(Self::Ss)}},_=>bail!("socket_backend must be auto, netlink or ss")}}
    pub fn read_keys(self,keys:&std::collections::HashSet<Key>,threshold:usize)->Result<Snapshot>{if keys.is_empty(){return Ok(HashMap::new())}if matches!(self,Self::Ss)||keys.len()>threshold{return self.read()}let fd=match exact_socket(){Ok(fd)=>fd,Err(_)=>return self.read()};let mut seq=0u32;let mut query=|k:&Key,family:u8|{seq=seq.wrapping_add(1);exact(&fd,k,family,seq)};let mut out=HashMap::new();for k in keys{let result=if k.0.is_ipv4(){match query(k,libc::AF_INET as u8){Ok(None)=>query(k,libc::AF_INET6 as u8),x=>x}}else{query(k,libc::AF_INET6 as u8)};match result{Ok(Some(c))=>{out.insert(*k,c);},Ok(None)=>{},Err(_)=>return self.read()}}// A miss may be a dual-stack or bound-device socket: verify via dump before skipping.
        if out.len()!=keys.len(){return self.read()}Ok(out)}
    pub fn read(self)->Result<Snapshot>{match self{Self::Netlink=>snapshot(),Self::Ss=>{let p=std::process::Command::new("ss").args(["-Htn","-e","state","established"]).output()?;if !p.status.success(){bail!("ss snapshot failed")};Ok(parse_ss(&String::from_utf8(p.stdout)?))}}}
}
#[cfg(test)]mod tests{use super::*;#[test]fn parse(){assert_eq!(endpoint("tcp:127.0.0.1:45000").unwrap().port(),45000);assert_eq!(endpoint("[::ffff:192.0.2.1]:123").unwrap().ip().to_string(),"192.0.2.1");assert!(endpoint("192.0.2.1:0").is_err());assert!(endpoint("0.0.0.0:2").is_err());assert!(endpoint("udp:192.0.2.1:2").is_err());}#[test]fn ss_parse(){let a= parse_ss("0 0 192.0.2.1:11112 192.0.2.2:53124 uid:0 ino:12 sk:123456789ab");assert_eq!(a.values().next(),Some(&[0x456789ab,0x123]));}#[test]fn live(){let l=std::net::TcpListener::bind("127.0.0.1:0").unwrap();let a=std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();let (b,_)=l.accept().unwrap();let s=snapshot().unwrap();assert!(s.contains_key(&(b.local_addr().unwrap(),a.local_addr().unwrap())));}}

/// Destruction multicast is a hint, not the authority: periodic cookie snapshots
/// are retained to handle missed events, closed-but-not-destroyed sockets and queue loss.
const DESTROY_RCVBUF_REQUEST: libc::c_int = 4 * 1024 * 1024;
const DESTROY_MAX_DATAGRAMS: usize = 4096;
const DESTROY_MAX_EVENTS: usize = 16384;
const DESTROY_MAX_TIME: std::time::Duration = std::time::Duration::from_millis(10);

#[derive(Default)]
pub struct DestroyBatch {
    pub closed: Vec<(Key,Cookie)>,
    // These count indications of loss, not the number of lost kernel messages.
    pub overruns: u64,
    pub errors: u64,
    pub budget_exhausted: bool,
}

// Keep valid frames already parsed even if a subsequent frame is malformed.
// A malformed frame stops parsing that datagram; the next datagram is independent.
fn parse_destroy(buf: &[u8], batch: &mut DestroyBatch) {
    let mut i = 0;
    while i < buf.len() {
        if buf.len()-i < 16 { batch.errors += 1; break; }
        let len = u32n(&buf[i..]) as usize;
        if len < 16 || len > buf.len()-i { batch.errors += 1; break; }
        let p = &buf[i+16..i+len];
        match u16n(&buf[i+4..]) {
            4 => batch.overruns += 1, // NLMSG_OVERRUN
            2 => { // NLMSG_ERROR
                if p.len() < 4 { batch.errors += 1; }
                else { match u32n(p) as i32 {
                    0 => {},
                    e if e == -libc::ENOBUFS => batch.overruns += 1,
                    _ => batch.errors += 1,
                }}
            },
            20 => {
                if p.len() < 72 { batch.errors += 1; }
                else if p[0] == libc::AF_INET as u8 || p[0] == libc::AF_INET6 as u8 {
                    let l = addr(p[0], &p[8..24], u16::from_be_bytes([p[4],p[5]]));
                    let r = addr(p[0], &p[24..40], u16::from_be_bytes([p[6],p[7]]));
                    let c = [u32n(&p[44..]),u32n(&p[48..])];
                    if c != [u32::MAX;2] { batch.closed.push(((l,r),c)); }
                } else { batch.errors += 1; }
            },
            _ => {},
        }
        if len == buf.len()-i { break; }
        i += (len+3)&!3;
        if i > buf.len() { batch.errors += 1; break; }
    }
}

fn receive_buffer(raw: libc::c_int) -> u64 {
    let mut value: libc::c_int = 0;
    let mut len = std::mem::size_of_val(&value) as libc::socklen_t;
    if unsafe { libc::getsockopt(raw, libc::SOL_SOCKET, libc::SO_RCVBUF,
        (&mut value as *mut libc::c_int).cast(), &mut len) } == 0 && value > 0 {
        value as u64
    } else { 0 }
}

fn tune_destroy_buffer(raw: libc::c_int) -> u64 {
    let target = 2 * DESTROY_RCVBUF_REQUEST as u64; // Linux reports the doubled size.
    let current = receive_buffer(raw);
    // Do not shrink an administrator's existing larger buffer.
    if current >= target { return current; }
    let set = |opt| unsafe { libc::setsockopt(raw, libc::SOL_SOCKET, opt,
        (&DESTROY_RCVBUF_REQUEST as *const libc::c_int).cast(),
        std::mem::size_of::<libc::c_int>() as libc::socklen_t) };
    let _ = set(libc::SO_RCVBUF);
    if receive_buffer(raw) < target {
        // Already uses CAP_NET_ADMIN for TC. No new capability or sysctl is needed;
        // if denied, continue with the actual available buffer.
        let _ = set(libc::SO_RCVBUFFORCE);
    }
    receive_buffer(raw)
}

// Injectable receive loop: tests can model ENOBUFS without kernel privileges.
// A loss indication never discards valid events from previous datagrams.
fn drain_destroy(buf: &mut [u8], max_datagrams: usize, max_time: std::time::Duration,
    mut receive: impl FnMut(&mut [u8]) -> io::Result<usize>) -> DestroyBatch {
    let mut batch = DestroyBatch::default();
    let start = std::time::Instant::now();
    for _ in 0..max_datagrams {
        match receive(buf) {
            Ok(0) => return batch,
            Ok(n) if n <= buf.len() => parse_destroy(&buf[..n], &mut batch),
            Ok(_) => batch.errors += 1, // MSG_TRUNC: do not parse a partial datagram
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return batch,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {},
            Err(e) if e.raw_os_error() == Some(libc::ENOBUFS) => batch.overruns += 1,
            Err(_) => { batch.errors += 1; return batch; },
        }
        if batch.closed.len() >= DESTROY_MAX_EVENTS || start.elapsed() >= max_time {
            batch.budget_exhausted = true;
            return batch;
        }
    }
    batch.budget_exhausted = true;
    batch
}

pub struct DestroyEvents { fd: OwnedFd, buf: Vec<u8>, receive_buffer: u64 }
impl DestroyEvents {
    pub fn open() -> Result<Self> {
        let raw = unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, libc::NETLINK_SOCK_DIAG) };
        if raw < 0 { return Err(io::Error::last_os_error().into()); }
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        let receive_buffer = tune_destroy_buffer(raw);
        let mut sa: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        sa.nl_family = libc::AF_NETLINK as u16;
        sa.nl_groups = 1 | 4;
        if unsafe { libc::bind(raw, (&sa as *const libc::sockaddr_nl).cast(), std::mem::size_of_val(&sa) as _) } < 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self { fd, buf: vec![0;65536], receive_buffer })
    }
    pub fn receive_buffer(&self) -> u64 { self.receive_buffer }
    pub fn drain(&mut self) -> DestroyBatch {
        let raw = self.fd.as_raw_fd();
        drain_destroy(&mut self.buf, DESTROY_MAX_DATAGRAMS, DESTROY_MAX_TIME, |buf| {
            let mut peer: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
            let mut len = std::mem::size_of_val(&peer) as libc::socklen_t;
            let n = unsafe { libc::recvfrom(raw, buf.as_mut_ptr().cast(), buf.len(), libc::MSG_TRUNC,
                (&mut peer as *mut libc::sockaddr_nl).cast(), &mut len) };
            if n < 0 { return Err(io::Error::last_os_error()); }
            // Never interpret a userspace netlink sender as a kernel destroy hint.
            if len as usize != std::mem::size_of_val(&peer) || peer.nl_family != libc::AF_NETLINK as u16 || peer.nl_pid != 0 {
                // Count as an invalid datagram and continue without touching any flow.
                return Ok(buf.len()+1);
            }
            Ok(n as usize)
        })
    }
}

#[cfg(test)]
mod destroy_tests {
    use super::*;
    fn frame(cookie: u32) -> Vec<u8> {
        let mut v = vec![0u8;88];
        v[..4].copy_from_slice(&88u32.to_ne_bytes());
        v[4..6].copy_from_slice(&20u16.to_ne_bytes());
        v[16] = libc::AF_INET as u8;
        v[20..22].copy_from_slice(&443u16.to_be_bytes());
        v[22..24].copy_from_slice(&12345u16.to_be_bytes());
        v[24..28].copy_from_slice(&[192,0,2,1]);
        v[40..44].copy_from_slice(&[192,0,2,2]);
        v[60..64].copy_from_slice(&cookie.to_ne_bytes());
        v[64..68].copy_from_slice(&7u32.to_ne_bytes());
        v
    }
    #[test]
    fn loss_keeps_both_valid_datagrams() {
        let mut reads = 0;
        let mut buf = [0;256];
        let batch = drain_destroy(&mut buf, 10, std::time::Duration::from_secs(1), |buf| {
            reads += 1;
            match reads {
                1|3 => { buf[..88].copy_from_slice(&frame(reads)); Ok(88) },
                2 => Err(io::Error::from_raw_os_error(libc::ENOBUFS)),
                _ => Err(io::Error::from(io::ErrorKind::WouldBlock)),
            }
        });
        assert_eq!(batch.overruns,1);
        assert_eq!(batch.errors,0);
        assert_eq!(batch.closed.iter().map(|(_,c)| *c).collect::<Vec<_>>(),vec![[1,7],[3,7]]);
        assert!(!batch.budget_exhausted);
    }
    #[test]
    fn malformed_suffix_preserves_prefix() {
        let mut v = frame(5); v.extend_from_slice(&[0;16]);
        let mut batch = DestroyBatch::default(); parse_destroy(&v,&mut batch);
        assert_eq!(batch.closed.len(),1); assert_eq!(batch.closed[0].1,[5,7]); assert_eq!(batch.errors,1);
    }
    #[test]
    fn truncation_and_receive_error_preserve_prefix() {
        let mut reads = 0;
        let mut buf = [0;128];
        let batch = drain_destroy(&mut buf,10,std::time::Duration::from_secs(1),|buf| {
            reads += 1;
            match reads {
                1 => {buf[..88].copy_from_slice(&frame(9)); Ok(88)},
                2 => Ok(200),
                _ => Err(io::Error::from_raw_os_error(libc::EIO)),
            }
        });
        assert_eq!(batch.closed.len(),1); assert_eq!(batch.errors,2);
    }
    #[test]
    fn bounded_drain_and_interrupt() {
        let mut reads = 0;
        let mut buf = [0;128];
        let batch = drain_destroy(&mut buf,3,std::time::Duration::from_secs(1),|buf| {
            reads += 1;
            if reads==1 { return Err(io::Error::from(io::ErrorKind::Interrupted)); }
            buf[..88].copy_from_slice(&frame(9)); Ok(88)
        });
        assert_eq!(reads,3); assert_eq!(batch.closed.len(),2); assert!(batch.budget_exhausted); assert_eq!(batch.errors,0);
    }
    #[test]
    fn explicit_overrun_and_invalid_cookie() {
        let mut v = vec![0;16]; v[..4].copy_from_slice(&16u32.to_ne_bytes()); v[4..6].copy_from_slice(&4u16.to_ne_bytes());
        let mut invalid = frame(0); invalid[60..68].fill(0xff); v.extend(invalid); v.extend(frame(11));
        let mut batch=DestroyBatch::default(); parse_destroy(&v,&mut batch);
        assert_eq!(batch.overruns,1); assert_eq!(batch.closed.len(),1); assert_eq!(batch.closed[0].1,[11,7]);
    }
}
