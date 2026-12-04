//! Terminal client. Rendering and input never perform network or file I/O.
use crate::config::{self, Config, Policy, ShapeMode};
use anyhow::{bail, Result};
use crossterm::{
    cursor::{Hide, Show},
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table, Wrap},
    Frame, Terminal,
};
use serde_json::Value;
use std::{
    io::{self, IsTerminal},
    sync::{atomic::{AtomicBool, AtomicU8, Ordering}, mpsc, Arc},
    time::{Duration, Instant},
};

// Respect the user's terminal theme. Accent and errors only.
const TEXT:Color=Color::Reset;
const MUTED:Color=Color::Reset;
const ACCENT:Color=Color::Cyan;
const DOWN:Color=Color::Reset;
const UP:Color=Color::Reset;
const WARN:Color=Color::Yellow;
const BAD:Color=Color::Red;
const PAGES: [&str; 5] = ["Обзор", "Входы", "Аккаунты", "Диагностика", "Профили"];
const MODES: [&str; 5] = ["", "Normal", "Ramp", "Limited", "Recovery"];

struct Screen;
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
        let _ = execute!(io::stdout(), Show, LeaveAlternateScreen);
    }
}
fn printable(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
fn safe(s: &str) -> String { s.chars().filter(|c| printable(*c)).take(256).collect() }
fn n(v: &Value, k: &str) -> f64 { v[k].as_f64().unwrap_or(0.0) }
fn u(v: &Value, k: &str) -> u64 { v[k].as_u64().unwrap_or(0) }
fn s<'a>(v: &'a Value, k: &str) -> &'a str { v[k].as_str().unwrap_or("—") }
fn grouped(v: u64) -> String {
    let x = v.to_string(); let mut out = String::new();
    for (i,c) in x.chars().enumerate() {
        if i > 0 && (x.len()-i)%3 == 0 { out.push(' '); } out.push(c);
    }
    out
}
fn dec(v: f64, places: usize) -> String { format!("{v:.places$}").replace('.', ",") }
fn compact(v: f64) -> String {
    let x = format!("{v:.3}"); x.trim_end_matches('0').trim_end_matches('.').replace('.', ",")
}
fn uptime(v: u64) -> String { format!("{}д {:02}ч {:02}м",v/86400,(v%86400)/3600,(v%3600)/60) }
fn state(m: &str) -> (&'static str, Color) {
    match m { "Normal" => ("Норма", DOWN), "Ramp" => ("Снижение", WARN),
        "Limited" => ("Ограничен", BAD), "Recovery" => ("Возврат", UP), _ => ("—", MUTED) }
}
fn filter_name(i: usize) -> &'static str { if i%5==0 { "Все" } else { state(MODES[i%5]).0 } }
fn policy_mode(m: ShapeMode) -> &'static str {
    match m { ShapeMode::Fixed=>"Фиксированный",ShapeMode::Adaptive=>"Адаптивный",
        ShapeMode::Congestion=>"Перегрузка",ShapeMode::Hybrid=>"Гибридный",ShapeMode::Quota=>"Квота" }
}
fn style(c: Color) -> Style { Style::default().fg(c) }
fn label<'a>(v: impl Into<String>) -> Span<'a> { Span::styled(v.into(), style(MUTED)) }
fn plain<'a>(v: impl Into<String>) -> Span<'a> { Span::styled(v.into(), style(TEXT)) }
fn bold<'a>(v: impl Into<String>, c: Color) -> Span<'a> { Span::styled(v.into(),style(c).add_modifier(Modifier::BOLD)) }
fn inset(a: Rect, x:u16,y:u16) -> Rect {
    let x=x.min(a.width/2);let y=y.min(a.height/2);
    Rect::new(a.x+x,a.y+y,a.width-2*x,a.height-2*y)
}
fn line(f:&mut Frame,a:Rect,spans:Vec<Span<'_>>) { f.render_widget(Paragraph::new(Line::from(spans)),a); }
fn api(path:&str)->Result<Value> { Ok(serde_json::from_str(&super::api_request("GET",path)?)?) }

// Profiles are resolved with the same validator used by the daemon. The view
// deliberately describes the files on disk, not a claim about applied rules.
#[derive(Clone)]
struct ProfileRow { tag:String, policy:Policy, overrides:Value, is_default:bool }
impl ProfileRow {
    fn origin(&self,k:&str)->&'static str {
        if self.is_default {"config.json"} else if !self.overrides[k].is_null() {"Профиль"} else {"По умолчанию"}
    }
    fn custom(&self)->usize { self.overrides.as_object().map(|m|m.values().filter(|v|!v.is_null()).count()).unwrap_or(0) }
    fn parameters(&self)->Vec<(&'static str,String,&'static str)> {
        let p=&self.policy;
        vec![
            ("Режим",policy_mode(p.mode).into(),self.origin("mode")),
            ("Максимум",format!("{} Мбит/с",compact(p.peak as f64/1000.)),self.origin("speed_client")),
            ("Минимум",format!("{} Мбит/с",compact(p.min as f64/1000.)),self.origin("speed_client_min")),
            ("До снижения",format!("{} с",compact(p.trigger)),self.origin("shape")),
            ("Плавное снижение",format!("{} с",compact(p.ramp)),self.origin("ramp")),
            ("До восстановления",format!("{} с",compact(p.recovery)),self.origin("recovery")),
            ("Порог нагрузки",format!("{} %",compact(p.threshold*100.)),self.origin("threshold")),
            ("Порог простоя",format!("{} %",compact(p.idle*100.)),self.origin("idle_pct")),
            ("Окно усреднения",format!("{} с",compact(p.average)),self.origin("average_window")),
            ("Спад таймера",compact(p.decay),self.origin("decay")),
            ("Плавный возврат",format!("{} с",compact(p.recovery_ramp)),self.origin("recovery_ramp")),
            ("Порог канала",format!("{} %",compact(p.congestion*100.)),self.origin("congestion_threshold")),
            ("Квота",format!("{} МБ",grouped(p.quota_bytes/1_000_000)),self.origin("quota_mb")),
        ]
    }
}
fn profile_rows(c:&Config,raw:&str)->Result<Vec<ProfileRow>> {
    let p=config::parse_profiles(c,raw)?;
    let raw:Value=serde_json::from_str(raw)?;
    let mut list=vec![ProfileRow{tag:"По умолчанию".into(),policy:c.default.clone(),overrides:Value::Null,is_default:true}];
    let mut items:Vec<_>=p.into_iter().collect(); items.sort_by(|a,b|a.0.cmp(&b.0));
    for (tag,policy) in items {
        let overrides=raw["inbounds"][tag.as_str()].clone();
        list.push(ProfileRow{tag,policy,overrides,is_default:false});
    }
    Ok(list)
}
fn read_profiles()->Result<Vec<ProfileRow>> {
    let c=Config::load()?;let (raw,_)=config::load_profiles(&c)?;profile_rows(&c,&raw)
}

#[derive(Default)]
struct Data {
    status:Value, inbounds:Value, accounts:Value, profiles:Vec<ProfileRow>,
    updated:Option<Instant>, page_updated:[Option<Instant>;5], error:String, page_errors:[String;5],
}
enum Detail { Json(Value), Profiles(Vec<ProfileRow>) }
struct Update { page:u8, status:Result<Value>, detail:Option<Result<Detail>>, reload:Option<String> }
#[derive(Default)]
struct Ui {
    page:u8, selected:usize, detail_scroll:usize, search:String, searching:bool,
    mode:usize, sort:usize, reverse:bool, paused:bool, help:bool, confirm:bool,
    details:bool, notice:String, data:Data,
}
impl Ui {
    fn select_page(&mut self,page:u8) {
        self.page=page;self.selected=0;self.detail_scroll=0;self.search.clear();self.searching=false;
        self.mode=0;self.sort=0;self.reverse=false;self.details=false;self.help=false;self.notice.clear();
    }
    fn profiles(&self)->Vec<&ProfileRow> {
        let q=self.search.to_lowercase();self.data.profiles.iter().filter(|p|p.tag.to_lowercase().contains(&q)).collect()
    }
    fn accounts(&self)->Vec<&Value> { account_list(&self.data.accounts,&self.search,self.mode,self.sort,self.reverse) }
    fn inbounds(&self)->Vec<(&String,&Value)> {
        let q=self.search.to_lowercase();let mut list:Vec<_>=self.data.inbounds.as_object().into_iter().flatten().filter(|(k,_)|k.to_lowercase().contains(&q)).collect();
        list.sort_by(|(a,x),(b,y)|match self.sort%3 {1=>u(y,"users").cmp(&u(x,"users")).then_with(||a.cmp(b)),2=>u(y,"flows").cmp(&u(x,"flows")).then_with(||a.cmp(b)),_=>a.cmp(b)});
        if self.reverse {list.reverse()}list
    }
    fn count(&self)->usize {match self.page{1=>self.inbounds().len(),2=>self.accounts().len(),3=>DIAGNOSTICS.len(),4=>self.profiles().len(),_=>0}}
    fn move_by(&mut self,delta:isize) {
        if self.details {self.detail_scroll=self.detail_scroll.saturating_add_signed(delta);}
        else {self.selected=self.selected.saturating_add_signed(delta).min(self.count().saturating_sub(1));}
    }
    fn update(&mut self,v:Update) {
        let account=if self.page==2 {self.accounts().get(self.selected).map(|a|(s(a,"email").to_owned(),s(a,"inbound").to_owned()))}else{None};
        let profile=if self.page==4 {self.profiles().get(self.selected).map(|p|(p.tag.clone(),p.is_default))}else{None};
        let inbound=if self.page==1 {self.inbounds().get(self.selected).map(|(k,_)|k.to_string())}else{None};
        match v.status {Ok(st)=>{self.data.status=st;self.data.updated=Some(Instant::now());self.data.error.clear();},Err(e)=>self.data.error=safe(&e.to_string())}
        if let Some(result)=v.detail {
            match result {
                Ok(detail)=>{
                    match (v.page,detail) {(1,Detail::Json(x))=>self.data.inbounds=x,(2,Detail::Json(x))=>self.data.accounts=x,(4,Detail::Profiles(x))=>self.data.profiles=x,_=>{}}
                    self.data.page_updated[v.page as usize]=Some(Instant::now());self.data.page_errors[v.page as usize].clear();
                    if v.page==self.page {
                        let found=match self.page{
                            1=>inbound.as_ref().and_then(|k|self.inbounds().iter().position(|(tag,_)|*tag==k)),
                            2=>account.as_ref().and_then(|(email,tag)|self.accounts().iter().position(|a|s(a,"email")==email.as_str()&&s(a,"inbound")==tag.as_str())),
                            4=>profile.as_ref().and_then(|(tag,is_default)|self.profiles().iter().position(|p|p.tag.as_str()==tag.as_str()&&p.is_default==*is_default)),_=>None};
                        if let Some(i)=found {self.selected=i;}
                        else if account.is_some()||profile.is_some()||inbound.is_some(){self.details=false;self.detail_scroll=0;}
                        self.selected=self.selected.min(self.count().saturating_sub(1));
                    }
                },Err(e)=>self.data.page_errors[v.page as usize]=safe(&e.to_string()),
            }
        }
        if let Some(msg)=v.reload{self.notice=msg;}
    }
}
fn account_list<'a>(data:&'a Value,q:&str,mode:usize,sort:usize,reverse:bool)->Vec<&'a Value> {
    let m=MODES[mode%5];let q=q.to_lowercase();
    let mut rows:Vec<_>=data["accounts"].as_array().into_iter().flatten().filter(|x|
        ["email","inbound","class"].iter().any(|k|s(x,k).to_lowercase().contains(&q)) &&
        (m.is_empty()||s(&x["up"],"mode")==m||s(&x["down"],"mode")==m)).collect();
    rows.sort_by(|a,b|{let order=match sort%3{1=>n(&b["down"],"measured").total_cmp(&n(&a["down"],"measured")),2=>n(&b["up"],"measured").total_cmp(&n(&a["up"],"measured")),_=>s(a,"email").cmp(s(b,"email"))};order.then_with(||s(a,"inbound").cmp(s(b,"inbound"))).then_with(||s(a,"class").cmp(s(b,"class")))});
    if reverse{rows.reverse()}rows
}
fn badge(ui:&Ui)->(&'static str,Color) {
    let st=&ui.data.status;
    if ui.paused {("ПАУЗА",WARN)} else if !ui.data.error.is_empty(){("НЕТ СВЯЗИ",BAD)}
    else if st["healthy"].is_null(){("ПОДКЛЮЧЕНИЕ",WARN)} else if st["healthy"].as_bool()!=Some(true){("СБОЙ",BAD)}
    else if st["dry_run"].as_bool()==Some(true){("ТЕСТОВЫЙ РЕЖИМ",WARN)} else {("РАБОТАЕТ",DOWN)}
}
// One screen, one table, terminal-native colors. No sidebars or panels.
fn header(f:&mut Frame,a:Rect,ui:&Ui) {
    let (status,c)=badge(ui);let st=&ui.data.status;
    let h=Layout::horizontal([Constraint::Fill(1),Constraint::Length(22)]).split(a);
    line(f,h[0],vec![bold("shape",ACCENT),label(format!("  ·  {}  ·  {}",PAGES[ui.page as usize],uptime(u(st,"uptime_seconds"))))]);
    f.render_widget(Paragraph::new(Line::from(bold(status,c))).alignment(Alignment::Right),h[1]);
}
fn nav(f:&mut Frame,a:Rect,ui:&Ui){
    line(f,a,PAGES.iter().enumerate().map(|(i,p)|Span::styled(format!(" {} {} ",i+1,p),if i==ui.page as usize{Style::default().add_modifier(Modifier::REVERSED|Modifier::BOLD)}else{style(MUTED)})).collect());
}
fn cell(v:impl Into<String>)->Cell<'static>{Cell::from(v.into())}
fn colored(v:impl Into<String>,c:Color)->Cell<'static>{Cell::from(v.into()).style(style(c))}
fn row(cells:Vec<Cell<'static>>,selected:bool,_index:usize)->Row<'static>{Row::new(cells).style(if selected{Style::default().add_modifier(Modifier::REVERSED)}else{Style::default()})}
fn table(f:&mut Frame,a:Rect,headers:&[&str],rows:Vec<Row<'static>>,widths:Vec<Constraint>){let head=Row::new(headers.iter().map(|h|Cell::from((*h).to_owned()))).style(Style::default().add_modifier(Modifier::BOLD|Modifier::UNDERLINED));f.render_widget(Table::new(rows,widths).header(head).column_spacing(2),a);}
fn window(len:usize,selected:usize,height:u16)->(usize,usize){let visible=usize::from(height.saturating_sub(1)).max(1);let index=selected.min(len.saturating_sub(1));(index.saturating_sub(visible/2).min(len.saturating_sub(visible)),visible)}
fn position(len:usize,selected:usize)->String{format!("{} / {}",if len==0{0}else{selected.min(len-1)+1},len)}
fn empty(f:&mut Frame,a:Rect,msg:&str){f.render_widget(Paragraph::new(msg).style(style(MUTED)),a);}
fn simple_table(f:&mut Frame,a:Rect,values:Vec<(&str,String)>){let rows=values.into_iter().map(|(k,v)|row(vec![cell(k),cell(v)],false,0)).collect();table(f,a,&["Показатель","Значение"],rows,vec![Constraint::Length(29),Constraint::Fill(1)]);}
fn overview(f:&mut Frame,a:Rect,ui:&Ui){
    let st=&ui.data.status;if st.is_null(){empty(f,a,"Ожидание данных…");return}
    let cap=n(st,"max_kbit")/1000.;let down=n(st,"load_down_pct");let up=n(st,"load_up_pct");
    let r=Layout::vertical([Constraint::Length(4),Constraint::Min(1)]).split(a);
    let mut lines=Vec::new();for (name,pct) in [("Загрузка",down),("Отдача  ",up)]{let width=usize::from(a.width.saturating_sub(38).min(28));let done=(pct.clamp(0.,100.)/100.*width as f64).round() as usize;lines.push(Line::from(vec![plain(format!("{name}  {:>7} / {} Мбит/с  ",dec(cap*pct/100.,1),compact(cap))),Span::styled("━".repeat(done),style(ACCENT)),label("─".repeat(width-done))]));}lines.push(Line::default());
    f.render_widget(Paragraph::new(lines),r[0]);
    simple_table(f,r[1],vec![("Аккаунты",grouped(u(st,"unique_accounts"))),("Классы",grouped(u(st,"users"))),("Соединения",grouped(u(st,"flows"))),("ЦП процесса",format!("{} %",dec(n(st,"process_cpu_pct"),1))),("Память процесса",format!("{} МиБ",dec(n(st,"process_rss_bytes")/1048576.,1))),("Ограничены (↓ / ↑)",format!("{} / {}",u(st,"limited_down"),u(st,"limited_up"))),("Снижение (↓ / ↑)",format!("{} / {}",u(st,"ramp_down"),u(st,"ramp_up"))),("Регистрации",grouped(u(st,"mapped"))),("Очередь / потери",format!("{} / {}",u(st,"queue_depth"),u(st,"queue_dropped"))),("Задержка классификации",format!("{} мс",dec(n(st,"classification_ms_avg"),2)))]);
}
fn inbounds(f:&mut Frame,a:Rect,ui:&Ui){let list=ui.inbounds();if list.is_empty(){empty(f,a,"Нет входов");return}let (start,visible)=window(list.len(),ui.selected,a.height);let rows=list.iter().skip(start).take(visible).enumerate().map(|(i,(tag,v))|row(vec![cell(safe(tag)),cell(grouped(u(v,"users"))),cell(grouped(u(v,"flows")))],start+i==ui.selected,i)).collect();table(f,a,&["Тег входа","Классы","Соединения"],rows,vec![Constraint::Fill(1),Constraint::Length(12),Constraint::Length(14)]);}
fn speed(x:&Value,d:&str)->String{format!("{} / {}",dec(n(&x[d],"measured")/1000.,1),dec(n(&x[d],"ceil")/1000.,1))}
fn accounts(f:&mut Frame,a:Rect,ui:&Ui){let list=ui.accounts();if list.is_empty(){empty(f,a,"Нет аккаунтов");return}let (start,visible)=window(list.len(),ui.selected,a.height);let wide=a.width>=106;
    let rows=list.iter().skip(start).take(visible).enumerate().map(|(i,x)|{let (dm,dc)=state(s(&x["down"],"mode"));let (um,uc)=state(s(&x["up"],"mode"));let mut v=vec![cell(safe(s(x,"email"))),cell(safe(s(x,"inbound"))),colored(speed(x,"down"),dc),colored(speed(x,"up"),uc)];if wide{v.extend([cell(safe(s(x,"class"))),cell(dm),cell(um)]);}row(v,start+i==ui.selected,i)}).collect();
    let mut heads=vec!["Email","Вход","↓ / лимит","↑ / лимит"];let mut widths=vec![Constraint::Fill(3),Constraint::Fill(2),Constraint::Length(13),Constraint::Length(13)];if wide{heads.extend(["HTB","Сост. ↓","Сост. ↑"]);widths.extend([Constraint::Length(7),Constraint::Length(11),Constraint::Length(11)]);}table(f,a,&heads,rows,widths);
}
const DIAGNOSTICS:[(&str,&str,bool);16]=[("Регистрации","mapped",false),("Пропуски","skipped",true),("Дубликаты","duplicates",false),("Очередь событий","queue_depth",false),("Потери очереди","queue_dropped",true),("Перегрузка HTTP","http_busy",true),("Ошибки сетевых правил","tc_errors",true),("Ошибки статистики","stats_errors",true),("Ошибки снимков сокетов","snapshot_errors",true),("Отсутствующие счётчики","counter_missing",true),("Сверки и восстановления","reconciles",false),("Ошибки восстановления","repair_errors",true),("Закрытые сокеты","closed_events",false),("Ошибки профилей","reload_errors",true),("Ошибки состояния","state_errors",true),("Классы аккаунтов","users",false)];
fn diagnostics(f:&mut Frame,a:Rect,ui:&Ui){let st=&ui.data.status;let r=Layout::vertical([Constraint::Length(3),Constraint::Min(1)]).split(a);f.render_widget(Paragraph::new(vec![Line::from(format!("Сеть: {} / {}",safe(s(st,"network_backend")),safe(s(st,"classifier_backend")))),Line::from(format!("События: {}  {}  ·  Профили: {}",safe(s(st,"event_backend")),if s(st,"event_backend")=="unix"{safe(s(st,"unix_socket"))}else{String::new()},if st["profiles_valid"].as_bool()==Some(true){"корректны"}else{"нет подтверждения"})),Line::default()]),r[0]);let (start,visible)=window(DIAGNOSTICS.len(),ui.selected,r[1].height);let rows=DIAGNOSTICS.iter().skip(start).take(visible).enumerate().map(|(i,(name,k,alert))|{let v=u(st,k);row(vec![cell(*name),colored(grouped(v),if *alert&&v>0{BAD}else{TEXT})],start+i==ui.selected,i)}).collect();table(f,r[1],&["Показатель","Значение"],rows,vec![Constraint::Fill(1),Constraint::Length(18)]);}
fn profiles(f:&mut Frame,a:Rect,ui:&Ui){let list=ui.profiles();if list.is_empty(){empty(f,a,"Нет профилей");return}let (start,visible)=window(list.len(),ui.selected,a.height);let rows=list.iter().skip(start).take(visible).enumerate().map(|(i,p)|row(vec![cell(safe(&p.tag)),cell(policy_mode(p.policy.mode)),cell(compact(p.policy.peak as f64/1000.)),cell(compact(p.policy.min as f64/1000.)),cell(if p.is_default{"Базовый".into()}else{format!("{} задано",p.custom())})],start+i==ui.selected,i)).collect();table(f,a,&["Тег входа","Режим","Макс.","Мин.","Источник"],rows,vec![Constraint::Fill(1),Constraint::Length(17),Constraint::Length(7),Constraint::Length(7),Constraint::Length(12)]);}
fn profile_parameters(f:&mut Frame,a:Rect,p:&ProfileRow,scroll:usize){let r=Layout::vertical([Constraint::Length(2),Constraint::Min(1)]).split(a);line(f,r[0],vec![bold(safe(&p.tag),ACCENT),label("  ·  настройки на диске")]);let values=p.parameters();let visible=usize::from(r[1].height.saturating_sub(1)).max(1);let start=scroll.min(values.len().saturating_sub(visible));let rows=values.iter().skip(start).take(visible).map(|(k,v,origin)|row(vec![cell(*k),cell(v.clone()),cell(*origin)],false,0)).collect();table(f,r[1],&["Параметр","Значение","Источник"],rows,vec![Constraint::Fill(2),Constraint::Fill(2),Constraint::Fill(2)]);}
fn account_detail(f:&mut Frame,a:Rect,x:&Value,scroll:usize){let mut lines=vec![Line::from(vec![bold(safe(s(x,"email")),ACCENT)]),Line::from(format!("Вход: {}  ·  HTB: {}",safe(s(x,"inbound")),safe(s(x,"class")))),Line::from(format!("Гарантия: {} Мбит/с",dec(n(x,"rate_kbit")/1000.,2))),Line::default()];for (d,name) in [("down","Загрузка"),("up","Отдача")]{let v=&x[d];let (m,c)=state(s(v,"mode"));lines.push(Line::from(vec![bold(name,TEXT),label("  ·  "),bold(m,c)]));lines.push(Line::from(format!("Скорость / лимит: {} Мбит/с",speed(x,d))));lines.push(Line::from(format!("Средняя: {} Мбит/с  ·  Нагрузка: {} с",dec(n(v,"average")/1000.,2),dec(n(v,"hot"),1))));lines.push(Line::default());}let offset=scroll.min(lines.len().saturating_sub(usize::from(a.height))).min(u16::MAX as usize) as u16;f.render_widget(Paragraph::new(lines).wrap(Wrap{trim:false}).scroll((offset,0)),a);}
fn draw(f:&mut Frame,ui:&Ui){
    let a=inset(f.area(),1,0);if a.width<78||a.height<18{empty(f,a,"shape · Терминал не менее 80 × 18. Q — выход");return}
    let r=Layout::vertical([Constraint::Length(1),Constraint::Length(1),Constraint::Length(1),Constraint::Min(1),Constraint::Length(1),Constraint::Length(1)]).split(a);header(f,r[0],ui);nav(f,r[1],ui);
    let content=r[3];let error=if !ui.data.error.is_empty(){&ui.data.error}else{&ui.data.page_errors[ui.page as usize]};
    let mut info=String::new();if ui.help{info="Управление".into();simple_table(f,content,vec![("1–5 / Tab","Вкладки".into()),("↑ ↓ / PgUp PgDn","Выбор / прокрутка".into()),("Home / End","Начало / конец".into()),("/","Поиск".into()),("Enter","Подробности".into()),("S / D","Сортировка / порядок".into()),("M","Фильтр состояния".into()),("Пробел","Пауза".into()),("R","Перечитать профили".into()),("Esc / ?","Закрыть помощь".into()),("Q / Ctrl+C","Выход".into())]);}
    else if ui.confirm{info="Перечитать профили".into();f.render_widget(Paragraph::new("Отправить запрос на перечитывание?\n\nEnter — да     Esc — отмена"),content);}
    else if ui.details{info="Подробности  ·  Esc — назад".into();match ui.page{2=>{if let Some(x)=ui.accounts().get(ui.selected){account_detail(f,content,x,ui.detail_scroll);}},4=>{if let Some(p)=ui.profiles().get(ui.selected){profile_parameters(f,content,p,ui.detail_scroll);}},_=>{}}}
    else{match ui.page{0=>overview(f,content,ui),1=>inbounds(f,content,ui),2=>accounts(f,content,ui),3=>diagnostics(f,content,ui),_=>profiles(f,content,ui)};if ui.page==2{info=format!("Мбит/с  ·  Фильтр: {}",filter_name(ui.mode));if ui.data.accounts["truncated"].as_bool()==Some(true){info+="  ·  Выдача API усечена";}}else if ui.page==4{info="Мбит/с  ·  Итоговые настройки на диске".into();}}
    if ui.searching{info=format!("Поиск: {}_",ui.search);}else if !ui.search.is_empty(){info+=&format!("  ·  Поиск: {}",ui.search);}
    if !ui.details&&!ui.help&&!ui.confirm&&ui.page!=0{if matches!(ui.page,1|2)&&!ui.searching{let order=if ui.page==1{["тег","классы","соединения"][ui.sort%3]}else{["email","загрузка","отдача"][ui.sort%3]};info+=&format!("  ·  {} {}",order,if ui.reverse{"↑"}else{"↓"});}info+=&format!("  ·  {}",position(ui.count(),ui.selected));}
    line(f,r[2],vec![label(info)]);
    let stale=ui.data.page_updated[ui.page as usize].is_some_and(|t|t.elapsed()>Duration::from_secs(8));let msg=if !error.is_empty(){format!("Ошибка: {error}")}else if !ui.notice.is_empty(){ui.notice.clone()}else if ui.paused||stale{"Данные не обновляются".into()}else{String::new()};line(f,r[4],vec![Span::styled(msg,style(if error.is_empty(){MUTED}else{BAD}))]);
    line(f,r[5],vec![label(if ui.help||ui.details||ui.confirm{"Esc Назад   Q Выход"}else{"1–5 Вкладки   / Поиск   Enter Детали   ? Помощь   Q Выход"})]);
}

fn normal_key(c:char)->char {match c.to_lowercase().next().unwrap_or(c){'й'=>'q','ы'=>'s','в'=>'d','ь'=>'m','к'=>'r','н'=>'y','т'=>'n',c=>c}}
fn handle_key(ui:&mut Ui,k:KeyEvent,reload:&AtomicBool)->bool {
    if k.kind==KeyEventKind::Release{return true;}
    if k.modifiers.contains(KeyModifiers::CONTROL)&&matches!(k.code,KeyCode::Char('c'|'C'|'с'|'С')){return false;}
    let code=if ui.searching{k.code}else if let KeyCode::Char(c)=k.code{KeyCode::Char(normal_key(c))}else{k.code};
    if ui.searching {match code{KeyCode::Enter=>ui.searching=false,KeyCode::Esc=>{ui.searching=false;ui.search.clear();},KeyCode::Backspace=>{ui.search.pop();},KeyCode::Char(c) if printable(c)&&ui.search.chars().count()<100=>ui.search.push(c),_=>{}}ui.selected=0;return true;}
    if code==KeyCode::Char('q'){return false;}
    if ui.confirm {match code {KeyCode::Enter|KeyCode::Char('y')=>{reload.store(true,Ordering::Relaxed);ui.confirm=false;ui.notice="Запрос на перечитывание отправляется…".into();},KeyCode::Esc|KeyCode::Char('n')=>ui.confirm=false,_=>{}}return true;}
    if ui.help {if matches!(code,KeyCode::Esc|KeyCode::Char('?')){ui.help=false;}return true;}
    if ui.details {match code {KeyCode::Esc|KeyCode::Enter=>{ui.details=false;ui.detail_scroll=0;},KeyCode::Down=>ui.move_by(1),KeyCode::Up=>ui.move_by(-1),KeyCode::PageDown=>ui.move_by(10),KeyCode::PageUp=>ui.move_by(-10),KeyCode::Home=>ui.detail_scroll=0,KeyCode::End=>ui.detail_scroll=100,_=>{}}return true;}
    ui.notice.clear();match code {
        KeyCode::Char(c @ '1'..='5')=>ui.select_page(c as u8-b'1'),KeyCode::Tab=>ui.select_page((ui.page+1)%5),KeyCode::BackTab=>ui.select_page((ui.page+4)%5),
        KeyCode::Down=>ui.move_by(1),KeyCode::Up=>ui.move_by(-1),KeyCode::PageDown=>ui.move_by(10),KeyCode::PageUp=>ui.move_by(-10),KeyCode::Home=>ui.selected=0,KeyCode::End=>ui.selected=ui.count().saturating_sub(1),
        KeyCode::Char('/') if matches!(ui.page,1|2|4)=>ui.searching=true,
        KeyCode::Enter if matches!(ui.page,2|4)&&ui.count()>0=>{ui.details=true;ui.detail_scroll=0;},
        KeyCode::Char('s') if matches!(ui.page,1|2)=>{ui.sort=(ui.sort+1)%3;ui.selected=0;},
        KeyCode::Char('d') if matches!(ui.page,1|2)=>{ui.reverse=!ui.reverse;ui.selected=0;},
        KeyCode::Char('m') if ui.page==2=>{ui.mode=(ui.mode+1)%5;ui.selected=0;},
        KeyCode::Char(' ')=>ui.paused=!ui.paused,KeyCode::Char('r')=>ui.confirm=true,KeyCode::Char('?')=>ui.help=true,
        KeyCode::Esc=>{ui.search.clear();ui.selected=0;ui.mode=0;},_=>{}
    }true
}
fn worker(page:Arc<AtomicU8>,paused:Arc<AtomicBool>,reload:Arc<AtomicBool>,stop:Arc<AtomicBool>,tx:mpsc::SyncSender<Update>) {
    let mut last=Instant::now()-Duration::from_secs(3);let mut last_page=255;
    while !stop.load(Ordering::Relaxed) {
        let p=page.load(Ordering::Relaxed);let r=reload.swap(false,Ordering::Relaxed);
        if r||(!paused.load(Ordering::Relaxed)&&(last.elapsed()>=Duration::from_secs(2)||p!=last_page)){
            let msg=if r {Some(match super::api_request("POST","/api/reload"){Ok(_)=>"Запрос принят. Проверьте состояние профилей.".into(),Err(e)=>format!("Ошибка перечитывания: {}",safe(&e.to_string()))})}else{None};
            let status=api("/api/status");let detail=if p==4{Some(read_profiles().map(Detail::Profiles))}else if status.is_ok(){match p{0=>None,1=>Some(api("/api/flows").map(Detail::Json)),2=>Some(api("/api/users").map(Detail::Json)),_=>None}}else{None};
            if let Err(mpsc::TrySendError::Disconnected(_))=tx.try_send(Update{page:p,status,detail,reload:msg}){break;}
            last=Instant::now();last_page=p;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
pub fn top()->Result<()> {
    if !io::stdout().is_terminal()||!io::stdin().is_terminal(){bail!("Для TUI нужен терминал: docker exec -it shape shape top");}
    terminal::enable_raw_mode()?;let _guard=Screen;execute!(io::stdout(),EnterAlternateScreen,Hide)?;
    let mut terminal=Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let page=Arc::new(AtomicU8::new(0));let paused=Arc::new(AtomicBool::new(false));let reload=Arc::new(AtomicBool::new(false));let stop=Arc::new(AtomicBool::new(false));let (tx,rx)=mpsc::sync_channel(4);
    {let(page,paused,reload,stop)=(page.clone(),paused.clone(),reload.clone(),stop.clone());std::thread::spawn(move||worker(page,paused,reload,stop,tx));}
    let mut ui=Ui::default();let result=(||->Result<()> {
        loop {
            while let Ok(update)=rx.try_recv(){ui.update(update);}
            terminal.draw(|f|draw(f,&ui))?;
            if !event::poll(Duration::from_millis(250))?{continue;}
            if let Event::Key(k)=event::read()? {if !handle_key(&mut ui,k,&reload){break;}page.store(ui.page,Ordering::Relaxed);paused.store(ui.paused,Ordering::Relaxed);}
        }Ok(())
    })();stop.store(true,Ordering::Relaxed);result
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use serde_json::json;
    fn fixture()->Value {json!({"total":2,"truncated":false,"accounts":[
        {"email":"alex@example.test","inbound":"DEFAULT","class":"1:10","rate_kbit":2000,"up":{"mode":"Normal","measured":3000,"ceil":10000},"down":{"mode":"Limited","measured":1900,"ceil":2000}},
        {"email":"zeta@example.test","inbound":"FAST","class":"1:11","rate_kbit":2000,"up":{"mode":"Normal","measured":1000,"ceil":10000},"down":{"mode":"Normal","measured":9000,"ceil":10000}}
    ]})}
    fn fixture_profiles()->Vec<ProfileRow> {
        let c=Config::parse(r#"{"webhook_token":"0123456789abcdef0123456789abcdef","inbound_tags":["DEFAULT","FAST"]}"#).unwrap();
        profile_rows(&c,r#"{"inbounds":{"FAST":{"speed_client":30,"mode":"fixed","threshold":null}}}"#).unwrap()
    }
    fn fixture_ui()->Ui {
        let mut ui=Ui::default();ui.data.status=json!({"healthy":true,"users":2,"unique_accounts":2,"max_kbit":100000,"load_down_pct":42.0,"network_backend":"netlink","classifier_backend":"flower"});
        ui.data.accounts=fixture();ui.data.profiles=fixture_profiles();ui.data.inbounds=json!({"DEFAULT":{"users":1,"flows":7}});ui
    }
    fn contents(t:&Terminal<TestBackend>)->String {t.backend().buffer().content.iter().map(|c|c.symbol()).collect::<Vec<_>>().join("")}
    #[test] fn all_pages_render() {
        for (w,h) in [(160,44),(140,40),(120,32),(100,30),(80,24),(40,12)] {
            let mut t=Terminal::new(TestBackend::new(w,h)).unwrap();let mut ui=fixture_ui();
            for page in 0..5 {ui.select_page(page);t.draw(|f|draw(f,&ui)).unwrap();if w>=80{assert!(contents(&t).contains(PAGES[page as usize]));}}
            for page in [2,4]{ui.select_page(page);ui.details=true;t.draw(|f|draw(f,&ui)).unwrap();}
        }
    }
    #[test] fn profiles_are_resolved_and_render_as_table() {
        let mut ui=fixture_ui();assert_eq!(ui.data.profiles.len(),3);let fast=&ui.data.profiles[2];
        assert_eq!(fast.tag,"FAST");assert_eq!(fast.policy.peak,30000);assert_eq!(fast.policy.min,2000);assert_eq!(fast.origin("speed_client"),"Профиль");assert_eq!(fast.origin("threshold"),"По умолчанию");assert_eq!(fast.custom(),2);assert_eq!(fast.parameters().len(),13);
        ui.select_page(4);ui.selected=2;ui.details=true;
        let mut t=Terminal::new(TestBackend::new(120,32)).unwrap();t.draw(|f|draw(f,&ui)).unwrap();let out=contents(&t);
        for s in ["Параметр","Значение","Источник","30 Мбит/с","По умолчанию","Фиксированный"] {assert!(out.contains(s),"missing {s}");}
        assert!(!out.contains("speed_client"));
    }
    #[test] fn email_filter_sort_and_selection() {
        let data=fixture();assert_eq!(s(account_list(&data,"ALEX",0,0,false)[0],"email"),"alex@example.test");assert_eq!(account_list(&data,"",3,0,false).len(),1);assert_eq!(s(account_list(&data,"",0,1,false)[0],"email"),"zeta@example.test");
        let mut ui=fixture_ui();ui.select_page(2);ui.sort=1;ui.details=true;let mut next=fixture();next["accounts"][0]["down"]["measured"]=json!(15000);
        ui.update(Update{page:2,status:Ok(json!({})),detail:Some(Ok(Detail::Json(next))),reload:None});assert_eq!(ui.selected,1);assert!(ui.details);
        ui.update(Update{page:2,status:Ok(json!({})),detail:Some(Ok(Detail::Json(json!({"accounts":[]})))),reload:None});assert!(!ui.details);
    }
    #[test] fn russian_keyboard_and_search() {
        let mut ui=fixture_ui();let reload=AtomicBool::new(false);let key=|c|KeyEvent::new(c,KeyModifiers::NONE);
        handle_key(&mut ui,key(KeyCode::Char('5')),&reload);handle_key(&mut ui,key(KeyCode::Char('/')),&reload);
        handle_key(&mut ui,key(KeyCode::Char('у')),&reload);assert_eq!(ui.search,"у");handle_key(&mut ui,key(KeyCode::Esc),&reload);assert!(ui.search.is_empty());
        handle_key(&mut ui,key(KeyCode::Char('к')),&reload);assert!(ui.confirm);handle_key(&mut ui,key(KeyCode::Enter),&reload);assert!(reload.load(Ordering::Relaxed));
        assert!(!handle_key(&mut ui,key(KeyCode::Char('й')),&reload));
    }
    #[test] fn formatting(){assert_eq!(grouped(1234567),"1 234 567");assert_eq!(safe("a\x1bb"),"ab");assert_eq!(uptime(90061),"1д 01ч 01м");assert_eq!(compact(21.25),"21,25");}
}
