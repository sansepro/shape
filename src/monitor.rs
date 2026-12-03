use anyhow::{bail, Result};
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
    cursor::{Hide, Show},
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Gauge, Paragraph, Row, Sparkline, Table, Wrap},
    Frame, Terminal,
};
use serde_json::Value;
use std::{
    io::{self, IsTerminal, Read, Write}, net::{Shutdown, TcpStream},
    sync::{Arc, atomic::{AtomicBool, AtomicU8, Ordering}, mpsc},
    time::{Duration, Instant},
};

const BG: Color = Color::Rgb(15, 20, 28);
const PANEL: Color = Color::Rgb(21, 29, 40);
const BORDER: Color = Color::Rgb(47, 62, 79);
const TEXT: Color = Color::Rgb(226, 234, 243);
const MUTED: Color = Color::Rgb(139, 157, 177);
const MINT: Color = Color::Rgb(85, 220, 173);
const BLUE: Color = Color::Rgb(112, 169, 255);
const AMBER: Color = Color::Rgb(243, 181, 91);
const RED: Color = Color::Rgb(246, 113, 127);
const PAGES: [&str; 5] = ["Overview", "Inbounds", "Accounts", "Diagnostics", "Profiles"];

struct Screen;
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
        let _ = execute!(io::stdout(), Show, LeaveAlternateScreen);
    }
}
fn safe(s: &str) -> String { s.chars().filter(|c| !c.is_control()).take(160).collect() }
fn n(v: &Value, k: &str) -> f64 { v[k].as_f64().unwrap_or(0.0) }
fn u(v: &Value, k: &str) -> u64 { v[k].as_u64().unwrap_or(0) }
fn s<'a>(v: &'a Value, k: &str) -> &'a str { v[k].as_str().unwrap_or("—") }
fn pretty(v: u64) -> String {
    let x = v.to_string(); let mut out = String::new();
    for (i,c) in x.chars().enumerate() { if i > 0 && (x.len()-i)%3 == 0 {out.push(',')} out.push(c); } out
}
fn uptime(v: u64) -> String { format!("{}d {:02}h {:02}m",v/86400,(v%86400)/3600,(v%3600)/60) }
fn mode_color(m: &str) -> Color { match m {"Normal"=>MINT,"Ramp"=>AMBER,"Limited"=>RED,"Recovery"=>BLUE,_=>MUTED} }
fn base() -> Style { Style::default().fg(TEXT).bg(BG) }
fn panel(title: &str) -> Block<'_> { Block::default().borders(Borders::ALL).border_style(Style::default().fg(BORDER)).style(Style::default().bg(PANEL).fg(TEXT)).title(Span::styled(format!(" {title} "),Style::default().fg(MUTED).add_modifier(Modifier::BOLD))) }
fn text<'a>(x: impl Into<String>) -> Span<'a> { Span::styled(x.into(),Style::default().fg(TEXT)) }
fn muted<'a>(x: impl Into<String>) -> Span<'a> { Span::styled(x.into(),Style::default().fg(MUTED)) }
fn color<'a>(x: impl Into<String>,c:Color) -> Span<'a> { Span::styled(x.into(),Style::default().fg(c).add_modifier(Modifier::BOLD)) }
fn api(path: &str) -> Result<Value> { Ok(serde_json::from_str(&super::api_request("GET",path)?)?) }

#[derive(Default)]
struct Data { status: Value, inbounds: Value, accounts: Value, history: Value, profiles: Value, error: String, updated: Option<Instant> }
struct Update { page: u8, status: Result<Value>, detail: Option<Result<Value>>, reload: Option<String> }
struct Ui { page: u8, offset: usize, query: String, searching: bool, mode: usize, sort: usize, reverse: bool, paused: bool, help: bool, confirm: bool, notice: String, data: Data }
impl Default for Ui { fn default() -> Self { Self {page:0,offset:0,query:String::new(),searching:false,mode:0,sort:0,reverse:false,paused:false,help:false,confirm:false,notice:String::new(),data:Data::default()} } }
impl Ui {
    fn select(&mut self,page:u8) { self.page=page; self.offset=0; self.query.clear(); self.searching=false; }
    fn update(&mut self, v: Update) {
        match v.status { Ok(status)=>{self.data.status=status;self.data.updated=Some(Instant::now());self.data.error.clear();}, Err(e)=>self.data.error=safe(&e.to_string()) }
        if let Some(detail)=v.detail { match detail {Ok(val)=>match v.page {0=>self.data.history=val,1=>self.data.inbounds=val,2=>self.data.accounts=val,4=>self.data.profiles=val,_=>{}},Err(e)=>self.data.error=safe(&e.to_string())} }
        if let Some(msg)=v.reload {self.notice=msg;}
    }
}
fn metric(f:&mut Frame,area:Rect,label:&str,value:String,sub:&str,accent:Color) {
    f.render_widget(Paragraph::new(vec![Line::from(color(value,accent)),Line::from(muted(sub))]).alignment(Alignment::Center).block(panel(label)),area);
}
fn heading(f:&mut Frame,area:Rect,ui:&Ui) {
    let st=&ui.data.status;
    let (label,c)=if ui.paused{("PAUSED",AMBER)}else if !ui.data.error.is_empty(){("STALE",RED)}else if st.is_null(){("CONNECTING",AMBER)}else if st["dry_run"].as_bool()==Some(true){("DRY RUN",AMBER)}else if st["healthy"].as_bool()==Some(true){("ONLINE",MINT)}else{("DEGRADED",RED)};
    let cols=Layout::horizontal([Constraint::Fill(1),Constraint::Length(25)]).split(area);
    f.render_widget(Paragraph::new(Line::from(vec![color(" shape ",MINT),muted(" / "),text(format!("{} · {}",safe(s(st,"network_backend")),safe(s(st,"classifier_backend"))))])),cols[0]);
    f.render_widget(Paragraph::new(Line::from(color(format!("● {label} "),c))).alignment(Alignment::Right),cols[1]);
}
fn nav(f:&mut Frame,area:Rect,page:u8) {
    let items=PAGES.iter().enumerate().map(|(i,name)| Span::styled(format!(" {} {} ",i+1,name), if i==page as usize {Style::default().fg(BG).bg(MINT).add_modifier(Modifier::BOLD)}else{Style::default().fg(MUTED).bg(BG)})).collect::<Vec<_>>();
    f.render_widget(Paragraph::new(Line::from(items)),area);
}
fn channel(f:&mut Frame,area:Rect,st:&Value,history:&Value,dir:&str,accent:Color) {
    let key=if dir=="Download"{"load_down_pct"}else{"load_up_pct"};
    let hk=if dir=="Download"{"down"}else{"up"};
    let pct=n(st,key).max(0.0); let max=n(st,"max_kbit")/1000.;
    let outer=panel(dir);let inner=outer.inner(area);f.render_widget(outer,area);
    let l=Layout::vertical([Constraint::Length(1),Constraint::Length(1),Constraint::Min(1)]).split(inner);
    f.render_widget(Paragraph::new(Line::from(vec![color(format!("{:>7.2} Mbit/s",max*pct/100.),accent),muted(format!("  / {max:.0} Mbit/s"))])),l[0]);
    f.render_widget(Gauge::default().ratio((pct/100.).clamp(0.,1.)).label(format!("{pct:.1}%")).gauge_style(Style::default().fg(accent).bg(BORDER)),l[1]);
    let data:Vec<u64>=history.as_array().into_iter().flatten().rev().take(l[2].width as usize).map(|p|n(p,hk).max(0.).round() as u64).collect::<Vec<_>>().into_iter().rev().collect();
    if data.is_empty(){f.render_widget(Paragraph::new("No samples").style(Style::default().fg(MUTED)),l[2]);}else{f.render_widget(Sparkline::default().data(&data).max(100).style(Style::default().fg(accent)),l[2]);}
}
fn overview(f:&mut Frame,area:Rect,ui:&Ui) {
    let st=&ui.data.status;
    let rows=Layout::vertical([Constraint::Length(4),Constraint::Min(5),Constraint::Length(6),Constraint::Length(4)]).split(area);
    let cols=Layout::horizontal([Constraint::Fill(1);4]).split(rows[0]);
    metric(f,cols[0],"Accounts",pretty(u(st,"unique_accounts")),"unique",MINT);
    metric(f,cols[1],"Flows",pretty(u(st,"flows")),"active",BLUE);
    metric(f,cols[2],"CPU",format!("{:.1}%",n(st,"process_cpu_pct")),"process",TEXT);
    metric(f,cols[3],"RSS",format!("{:.1} MiB",n(st,"process_rss_bytes")/1048576.),"process",TEXT);
    let c=Layout::horizontal([Constraint::Fill(1),Constraint::Fill(1)]).split(rows[1]);
    channel(f,c[0],st,&ui.data.history,"Download",MINT);channel(f,c[1],st,&ui.data.history,"Upload",BLUE);
    let states=Layout::horizontal([Constraint::Fill(1),Constraint::Fill(1)]).split(rows[2]);
    for (i,dir) in ["down","up"].iter().enumerate(){ let lines=vec![Line::from(vec![muted("Normal     "),color(pretty(u(st,&format!("normal_{dir}"))),MINT)]),Line::from(vec![muted("Ramp       "),color(pretty(u(st,&format!("ramp_{dir}"))),AMBER)]),Line::from(vec![muted("Limited    "),color(pretty(u(st,&format!("limited_{dir}"))),RED)]),Line::from(vec![muted("Recovery   "),color(pretty(u(st,&format!("recovery_{dir}"))),BLUE)])];f.render_widget(Paragraph::new(lines).block(panel(if i==0{"Download shaping"}else{"Upload shaping"})),states[i]);}
    let counters=Layout::horizontal([Constraint::Fill(1);3]).split(rows[3]);
    metric(f,counters[0],"Mapped",pretty(u(st,"mapped")),"since start",TEXT);
    metric(f,counters[1],"Queue",pretty(u(st,"queue_depth")),"pending",BLUE);
    metric(f,counters[2],"Dropped",pretty(u(st,"queue_dropped")),"events",if u(st,"queue_dropped")>0{RED}else{MINT});
}
fn table(f:&mut Frame,area:Rect,title:&str,headers:&[&str],rows:Vec<Row<'static>>,widths:Vec<Constraint>) {
    let header=Row::new(headers.iter().map(|h|Cell::from((*h).to_owned()))).style(Style::default().fg(MUTED).bg(BG).add_modifier(Modifier::BOLD));
    f.render_widget(Table::new(rows,widths).header(header).block(panel(title)).column_spacing(1),area);
}
fn row(cells:Vec<Cell<'static>>,selected:bool,index:usize)->Row<'static>{Row::new(cells).style(Style::default().bg(if selected {BORDER}else if index%2==0{PANEL}else{BG}))}
fn cell(v:impl Into<String>)->Cell<'static>{Cell::from(v.into()).style(Style::default().fg(TEXT))}
fn inbounds(f:&mut Frame,area:Rect,ui:&mut Ui) {
    let mut list=ui.data.inbounds.as_object().into_iter().flat_map(|m|m.iter()).filter(|(k,_)|k.to_lowercase().contains(&ui.query.to_lowercase())).collect::<Vec<_>>();
    list.sort_by(|(a,x),(b,y)|match ui.sort%3{1=>u(y,"users").cmp(&u(x,"users")).then_with(||a.cmp(b)),2=>u(y,"flows").cmp(&u(x,"flows")).then_with(||a.cmp(b)),_=>a.cmp(b)});if ui.reverse{list.reverse();}
    let visible=area.height.saturating_sub(3) as usize;ui.offset=ui.offset.min(list.len().saturating_sub(visible.max(1)));
    let title=format!("Inbounds · {}",list.len());
    let rows=list.iter().skip(ui.offset).take(visible).enumerate().map(|(i,(k,v))|row(vec![cell(safe(k)),cell(pretty(u(v,"users"))),cell(pretty(u(v,"flows")))],false,i)).collect();
    table(f,area,&title,&["Inbound","Classes","Flows"],rows,vec![Constraint::Fill(1),Constraint::Length(12),Constraint::Length(12)]);
}
fn accounts(f:&mut Frame,area:Rect,ui:&mut Ui) {
    let modes=["All","Normal","Ramp","Limited","Recovery"];let mode=modes[ui.mode%modes.len()];let q=ui.query.to_lowercase();
    let mut list=ui.data.accounts["accounts"].as_array().into_iter().flatten().filter(|x| (format!("{} {}",s(x,"inbound"),s(x,"class")).to_lowercase().contains(&q))&&(mode=="All"||s(&x["up"],"mode")==mode||s(&x["down"],"mode")==mode)).collect::<Vec<_>>();
    list.sort_by(|a,b|{let order=match ui.sort%3{1=>n(&b["down"],"measured").total_cmp(&n(&a["down"],"measured")),2=>n(&b["up"],"measured").total_cmp(&n(&a["up"],"measured")),_=>s(a,"inbound").cmp(s(b,"inbound"))};order.then_with(||s(a,"class").cmp(s(b,"class")))});if ui.reverse{list.reverse();}
    let visible=area.height.saturating_sub(3) as usize;ui.offset=ui.offset.min(list.len().saturating_sub(visible.max(1)));
    let title=format!("Accounts · {} / {} · {}{}",list.len(),u(&ui.data.accounts,"total"),mode,if ui.data.accounts["truncated"].as_bool()==Some(true){" · API truncated"}else{""});
    let rows=list.iter().skip(ui.offset).take(visible).enumerate().map(|(i,x)|{let speed=|d:&str|format!("{:.2}/{:.2}",n(&x[d],"measured")/1000.,n(&x[d],"ceil")/1000.);let um=s(&x["up"],"mode");let dm=s(&x["down"],"mode");row(vec![cell(safe(s(x,"inbound"))),cell(safe(s(x,"class"))),cell(speed("down")),cell(speed("up")),Cell::from(safe(dm)).style(Style::default().fg(mode_color(dm))),Cell::from(safe(um)).style(Style::default().fg(mode_color(um)))],false,i)}).collect();
    table(f,area,&title,&["Inbound","Class","Down / cap","Up / cap","Down mode","Up mode"],rows,vec![Constraint::Fill(1),Constraint::Length(7),Constraint::Length(13),Constraint::Length(13),Constraint::Length(10),Constraint::Length(10)]);
}
fn diagnostics(f:&mut Frame,area:Rect,ui:&Ui) {
    let v=&ui.data.status;let items=[("Mapped","mapped"),("Skipped","skipped"),("Duplicates","duplicates"),("Queue depth","queue_depth"),("Queue dropped","queue_dropped"),("HTTP busy","http_busy"),("TC errors","tc_errors"),("Stats errors","stats_errors"),("Snapshot errors","snapshot_errors"),("Missing counters","counter_missing"),("Reconciliations","reconciles"),("Repair errors","repair_errors"),("Closed events","closed_events"),("Reload errors","reload_errors"),("State errors","state_errors")];
    let mut lines=vec![Line::from(vec![muted("Uptime                 "),text(uptime(u(v,"uptime_seconds")))]),Line::from(vec![muted("Classification mean    "),text(format!("{:.2} ms",n(v,"classification_ms_avg")))]),Line::from(vec![muted("Profiles               "),color(if v["profiles_valid"].as_bool()==Some(true){"Valid"}else{"Unknown / invalid"},if v["profiles_valid"].as_bool()==Some(true){MINT}else{AMBER})])];
    lines.push(Line::from(vec![muted("Event transport        "),text(safe(s(v,"event_backend")))]));
    if s(v,"event_backend")=="unix" {lines.push(Line::from(vec![muted("Event socket           "),text(safe(s(v,"unix_socket")))]));}
    for (label,k) in items {let value=u(v,k);lines.push(Line::from(vec![muted(format!("{label:<23}")),color(pretty(value),if (k.contains("errors")||k=="queue_dropped"||k=="http_busy"||k=="counter_missing")&&value>0{RED}else{TEXT})]));}
    f.render_widget(Paragraph::new(lines).block(panel("Diagnostics")).scroll((ui.offset.min(u16::MAX as usize) as u16,0)),area);
}
fn profiles(f:&mut Frame,area:Rect,ui:&Ui){let p=if ui.data.profiles.is_null(){"No profiles loaded".into()}else{serde_json::to_string_pretty(&ui.data.profiles).unwrap_or_default()};f.render_widget(Paragraph::new(p).block(panel("Profiles · read only · R reload")).scroll((ui.offset.min(u16::MAX as usize) as u16,0)).wrap(Wrap{trim:false}),area);}
fn draw(f:&mut Frame,ui:&mut Ui){
    let a=f.area();f.render_widget(Block::default().style(base()),a);
    if a.width<80||a.height<24{f.render_widget(Paragraph::new("shape\nTerminal too small. Resize to 80 × 24 or larger.\nQ · Quit").style(base()).wrap(Wrap{trim:true}),a);return}
    let r=Layout::vertical([Constraint::Length(1),Constraint::Length(1),Constraint::Length(1),Constraint::Min(1),Constraint::Length(1),Constraint::Length(1)]).split(a);
    heading(f,r[0],ui);nav(f,r[1],ui.page);
    let stale=ui.data.updated.map(|t|t.elapsed().as_secs()).map(|x|format!("{x}s ago")).unwrap_or("—".into());
    f.render_widget(Paragraph::new(Line::from(vec![muted(format!(" Uptime {}   ·   Updated {stale}",uptime(u(&ui.data.status,"uptime_seconds")))),if ui.data.error.is_empty(){muted("")}else{color(format!("   {}",ui.data.error),RED)}])),r[2]);
    if ui.help{f.render_widget(Paragraph::new(vec![Line::from(color("Keyboard",MINT)),Line::from("1–5  Pages     Tab / Shift+Tab  Switch"),Line::from("↑ ↓ / PgUp PgDn  Scroll    Home / End"),Line::from("/  Search     Esc  Clear / cancel"),Line::from("S  Sort      D  Reverse     M  Mode filter"),Line::from("Space  Pause   R  Reload profiles   ?  Help"),Line::from("Q  Quit")]).block(panel("Help")),r[3]);}
    else{match ui.page{0=>overview(f,r[3],ui),1=>inbounds(f,r[3],ui),2=>accounts(f,r[3],ui),3=>diagnostics(f,r[3],ui),_=>profiles(f,r[3],ui)}}
    let info=if ui.confirm{"Reload profiles? [Y] Confirm  [N] Cancel".into()}else if ui.searching{format!("Search: {}▏",ui.query)}else if !ui.notice.is_empty(){ui.notice.clone()}else if ui.page==1||ui.page==2{let sort=if ui.page==1{["Inbound","Classes","Flows"][ui.sort%3]}else{["Inbound","Download","Upload"][ui.sort%3]};format!("Filter: {}   Sort: {} {}",if ui.query.is_empty(){"all"}else{&ui.query},sort,if ui.reverse{"↑"}else{"↓"})}else{" ".into()};
    f.render_widget(Paragraph::new(info).style(Style::default().fg(if ui.confirm{AMBER}else{MUTED})),r[4]);
    f.render_widget(Paragraph::new(" 1–5 Pages  / Search  S Sort  M Mode  Space Pause  R Reload  ? Help  Q Quit ").style(Style::default().fg(TEXT).bg(BORDER)),r[5]);
}

pub fn top()->Result<()> {
    if !io::stdout().is_terminal()||!io::stdin().is_terminal(){bail!("top requires a TTY: docker exec -it shape shape top")}
    terminal::enable_raw_mode()?;let _guard=Screen;execute!(io::stdout(),EnterAlternateScreen,Hide)?;
    let mut terminal=Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let page=Arc::new(AtomicU8::new(0));let paused=Arc::new(AtomicBool::new(false));let reload=Arc::new(AtomicBool::new(false));let stop=Arc::new(AtomicBool::new(false));let (tx,rx)=mpsc::sync_channel(2);
    {let(page,paused,reload,stop)=(page.clone(),paused.clone(),reload.clone(),stop.clone());std::thread::spawn(move||{let mut last=Instant::now()-Duration::from_secs(3);let mut last_page=255;while !stop.load(Ordering::Relaxed){let p=page.load(Ordering::Relaxed);let r=reload.swap(false,Ordering::Relaxed);if r||(!paused.load(Ordering::Relaxed)&&(last.elapsed()>=Duration::from_secs(2)||p!=last_page)){let msg=if r{Some(match super::api_request("POST","/api/reload"){Ok(_)=>"Reload requested; check profile status".into(),Err(e)=>format!("Reload failed: {}",safe(&e.to_string()))})}else{None};let status=api("/api/status");let detail=if status.is_ok(){match p{0=>Some(api("/api/history")),1=>Some(api("/api/flows")),2=>Some(api("/api/users")),4=>Some(api("/api/profiles")),_=>None}}else{None};let _=tx.try_send(Update{page:p,status,detail,reload:msg});last=Instant::now();last_page=p;}std::thread::sleep(Duration::from_millis(100));}});}
    let mut ui=Ui::default();let result=(||->Result<()> {loop{while let Ok(update)=rx.try_recv(){ui.update(update)}terminal.draw(|f|draw(f,&mut ui))?;if !event::poll(Duration::from_millis(250))?{continue}let Event::Key(k)=event::read()? else{continue};if k.kind==KeyEventKind::Release{continue}if k.code==KeyCode::Char('c')&&k.modifiers.contains(KeyModifiers::CONTROL){break}
        if ui.confirm{match k.code{KeyCode::Char('y')|KeyCode::Char('Y')=>{reload.store(true,Ordering::Relaxed);ui.confirm=false;ui.notice="Reload pending…".into()},KeyCode::Char('n')|KeyCode::Char('N')|KeyCode::Esc=>ui.confirm=false,_=>{}}continue}
        if ui.searching{match k.code{KeyCode::Enter=>ui.searching=false,KeyCode::Esc=>{ui.searching=false;ui.query.clear()},KeyCode::Backspace=>{ui.query.pop();},KeyCode::Char(c) if !c.is_control()&&ui.query.chars().count()<80=>ui.query.push(c),_=>{}}ui.offset=0;continue}
        ui.notice.clear();match k.code{KeyCode::Char('q')|KeyCode::Char('Q')=>break,KeyCode::Esc=>{if ui.help{ui.help=false}else{ui.query.clear();ui.offset=0}},KeyCode::Char('1'..='5')=>if let KeyCode::Char(c)=k.code{ui.select(c as u8-b'1');ui.help=false},KeyCode::Tab=>ui.select((ui.page+1)%5),KeyCode::BackTab=>ui.select((ui.page+4)%5),KeyCode::Down=>ui.offset=ui.offset.saturating_add(1),KeyCode::Up=>ui.offset=ui.offset.saturating_sub(1),KeyCode::PageDown=>ui.offset=ui.offset.saturating_add(10),KeyCode::PageUp=>ui.offset=ui.offset.saturating_sub(10),KeyCode::Home=>ui.offset=0,KeyCode::End=>ui.offset=100000,KeyCode::Char('/') if ui.page==1||ui.page==2=>ui.searching=true,KeyCode::Char('s')|KeyCode::Char('S')=>{ui.sort=(ui.sort+1)%3;ui.offset=0},KeyCode::Char('d')|KeyCode::Char('D')=>{ui.reverse=!ui.reverse;ui.offset=0},KeyCode::Char('m')|KeyCode::Char('M')=>{ui.mode=(ui.mode+1)%5;ui.offset=0},KeyCode::Char(' ')=>{ui.paused=!ui.paused;paused.store(ui.paused,Ordering::Relaxed)},KeyCode::Char('r')|KeyCode::Char('R')=>ui.confirm=true,KeyCode::Char('?')=>ui.help=!ui.help,_=>{}}page.store(ui.page,Ordering::Relaxed);
    }Ok(())})();stop.store(true,Ordering::Relaxed);result
}

pub fn stdio_proxy()->Result<()> {let port=crate::config::Config::load()?.port;let mut s=TcpStream::connect_timeout(&([127,0,0,1],port).into(),Duration::from_secs(3))?;let mut w=s.try_clone()?;std::thread::spawn(move||{let _=io::copy(&mut io::stdin().lock(),&mut w);let _=w.shutdown(Shutdown::Write);});let mut out=io::stdout().lock();let mut buf=[0u8;65536];loop{let n=s.read(&mut buf)?;if n==0{break}out.write_all(&buf[..n])?;out.flush()?;}Ok(())}

#[cfg(test)]mod tests{use super::*;use ratatui::backend::TestBackend;#[test]fn all_pages(){for (w,h) in [(100,30),(80,24),(40,12)]{let mut t=Terminal::new(TestBackend::new(w,h)).unwrap();let mut ui=Ui::default();ui.data.status=serde_json::json!({"healthy":true,"users":1,"unique_accounts":1,"max_kbit":100000,"load_down_pct":42.0,"network_backend":"netlink","classifier_backend":"flower"});for p in 0..5{ui.select(p);t.draw(|f|draw(f,&mut ui)).unwrap();}}}#[test]fn formatting(){assert_eq!(pretty(1234567),"1,234,567");assert_eq!(safe("a\x1bb"),"ab");assert_eq!(uptime(90061),"1d 01h 01m");}}
