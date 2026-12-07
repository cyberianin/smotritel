use crate::{config::{Config,scalar},docker,fail2ban,http::{self,Result},monitor};
use chrono::Utc;
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::{json,Value};
use std::{collections::{HashSet,HashMap},env,net::IpAddr,path::Path,time::{Duration,Instant}};
use serde_yaml::Value as Yaml;

#[derive(Clone)]
pub struct Target { pub id:String,pub name:String,url:Option<String>,token:Option<String> }
fn server_key(id:&str,suffix:&str)->String {
    let mut name=String::new();
    for c in id.chars() {
        if c.is_ascii_alphanumeric(){name.push(c.to_ascii_uppercase());}
        else if !name.ends_with('_'){name.push('_');}
    }
    format!("SERVER_{}_{suffix}",name.trim_matches('_'))
}
fn target_value(id:&str,key:&str,yaml:&Yaml,legacy:bool)->Option<String> {
    let old=if legacy {env::var(format!("SERVER_{id}_{key}")).ok()}else{None};
    old.filter(|s|!s.trim().is_empty())
        .or_else(||env::var(server_key(id,key)).ok().filter(|s|!s.trim().is_empty()))
        .or_else(||yaml.get(key.to_ascii_lowercase().as_str()).and_then(scalar).filter(|s|!s.trim().is_empty()))
}
fn targets(c:&Config)->Result<Vec<Target>> {
    let yaml=c.yaml().get("servers").and_then(Yaml::as_sequence).filter(|v|!v.is_empty());
    let items:Vec<Yaml>=if let Some(y)=yaml {y.clone()}else{
        env::var("SERVERS").unwrap_or_default().split(',').map(|s|Yaml::String(s.trim().to_owned())).collect()
    };
    let mut seen=HashSet::new();
    let mut out=Vec::new();
    for item in items {
        let id=item.as_str().map(str::to_owned).or_else(||item.get("id").and_then(scalar)).unwrap_or_default().trim().to_lowercase();
        if id.is_empty() || !seen.insert(id.clone()){continue;}
        if id.len()>128 || out.len()>=128 {return Err("too many servers or server ID too long".into());}
        let url=target_value(&id,"URL",&item,yaml.is_none());
        let token=target_value(&id,"TOKEN",&item,yaml.is_none());
        if let Some(u)=&url {
            if !(u.starts_with("https://")||u.starts_with("http://"))||token.is_none(){return Err(format!("invalid remote target {id}"));}
        }
        let name=target_value(&id,"NAME",&item,yaml.is_none()).unwrap_or_else(||id.clone());
        out.push(Target{id,name,url,token});
    }
    if out.is_empty() {
        let id=c.value("server_id","SERVER_ID","local").trim().to_lowercase();
        out.push(Target{name:c.value("server_name","SERVER_NAME",&id),id,url:None,token:None});
    }
    Ok(out)
}
pub fn parse_ips(s:&str)->Vec<String>{
    let mut seen=HashSet::new();
    s.split(|c:char|c.is_whitespace()||c==','||c==';').filter_map(|s|s.parse::<IpAddr>().ok())
        .map(|ip|ip.to_string()).filter(|ip|seen.insert(ip.clone())).collect()
}
pub fn admins(c:&Config,key:&str,env_keys:&[&str])->Result<Vec<i64>> {
    let raw=env_keys.iter().find_map(|k|env::var(k).ok().filter(|v|!v.trim().is_empty()));
    let raw=raw.or_else(||c.yaml().get(key).and_then(|v|if let Some(a)=v.as_sequence(){
        Some(a.iter().filter_map(scalar).collect::<Vec<_>>().join(","))
    }else{scalar(v)})).unwrap_or_default();
    let mut ids=Vec::new();
    for s in raw.split(',').map(str::trim).filter(|s|!s.is_empty()){
        let id=s.parse::<i64>().map_err(|_|format!("invalid {key}"))?;
        if id<=0 {return Err(format!("invalid {key}"));}
        if !ids.contains(&id){ids.push(id);}
    }
    if ids.len()>128{return Err("too many administrators".into());}
    Ok(ids)
}
pub fn token(c:&Config,key:&str,env_keys:&[&str])->String {
    env_keys.iter().find_map(|k|env::var(k).ok().filter(|v|!v.trim().is_empty()))
        .or_else(||c.yaml().get(key).and_then(scalar)).unwrap_or_default()
}
fn alert_setting(c:&Config,key:&str,env_key:&str,default:u64)->u64 {
    env::var(env_key).ok().filter(|v|!v.trim().is_empty())
        .or_else(||c.yaml().get("alerts").and_then(|v|v.get(key)).and_then(scalar))
        .and_then(|v|v.parse::<u64>().ok()).filter(|n|*n>0).unwrap_or(default)
}
#[derive(Default)]
struct Alert {failures:u32,next:Option<Instant>,ack:bool}
pub struct Hub {
    pub targets:Vec<Target>,pub lang:String,pub panic:bool,
    db:Connection,alerts:HashMap<String,Alert>,self_name:String,socket:String,
    pub report_every:Duration,pub check_every:Option<Duration>,
    fast_attempts:u64,fast_interval:Duration,slow_interval:Duration,
}
fn db_err(e:rusqlite::Error)->String {e.to_string()}
impl Hub {
    pub fn new(c:&Config)->Result<Self>{
        let path=c.value("db_path","DB_PATH","/data/smotritel.sqlite3");
        if path!=":memory:" {if let Some(p)=Path::new(&path).parent().filter(|p|!p.as_os_str().is_empty()){
            std::fs::create_dir_all(p).map_err(|e|e.to_string())?;
        }}
        let db=Connection::open(path).map_err(db_err)?;
        db.busy_timeout(Duration::from_secs(3)).map_err(db_err)?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA cache_size=-256;
            CREATE TABLE IF NOT EXISTS user_selections (user_key TEXT PRIMARY KEY, server_id TEXT NOT NULL, updated_at TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS node_state (server_id TEXT PRIMARY KEY, online INTEGER NOT NULL DEFAULT 0, last_seen TEXT, latency_ms REAL, agent_version TEXT, error TEXT, updated_at TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS audit_log (id INTEGER PRIMARY KEY AUTOINCREMENT, created_at TEXT NOT NULL, actor TEXT NOT NULL, server_id TEXT NOT NULL, action TEXT NOT NULL, resource TEXT, success INTEGER NOT NULL, details TEXT);").map_err(db_err)?;
        let enabled=env::var("ALERTS_ENABLED").ok().filter(|v|!v.is_empty())
            .or_else(||c.yaml().get("alerts").and_then(|v|v.get("enabled")).and_then(scalar)).unwrap_or("true".into());
        Ok(Self{targets:targets(c)?,lang:c.value("app_lang","APP_LANG","en"),panic:true,db,alerts:HashMap::new(),
            self_name:c.value("self_container_name","SMOTRITEL_CONTAINER_NAME","Smotritel"),
            socket:c.value("f2b_sock_path","F2B_SOCK_PATH","/var/run/fail2ban/fail2ban.sock"),
            report_every:Duration::from_secs(c.positive("monitor_interval_seconds","MONITOR_INTERVAL_SECONDS",c.positive("monitor_interval_hours","MONITOR_INTERVAL_HOURS",1).min(8760)*3600).clamp(5,31536000)),
            check_every:if matches!(enabled.to_lowercase().as_str(),"1"|"true"|"yes"|"on"){Some(Duration::from_secs(alert_setting(c,"check_interval_seconds","ALERT_CHECK_INTERVAL_SECONDS",60)))}else{None},
            fast_attempts:alert_setting(c,"fast_attempts","ALERT_FAST_ATTEMPTS",3),
            fast_interval:Duration::from_secs(alert_setting(c,"fast_interval_seconds","ALERT_FAST_INTERVAL_SECONDS",60)),
            slow_interval:Duration::from_secs(alert_setting(c,"slow_interval_seconds","ALERT_SLOW_INTERVAL_SECONDS",300))})
    }
    pub fn tr<'a>(&self,en:&'a str,ru:&'a str)->&'a str{if self.lang.eq_ignore_ascii_case("ru"){ru}else{en}}
    pub fn selected(&self,actor:&str)->String {
        let saved:Option<String>=self.db.query_row("SELECT server_id FROM user_selections WHERE user_key=?1",[actor],|r|r.get(0)).optional().ok().flatten();
        saved.filter(|id|self.targets.iter().any(|t|t.id==*id)).unwrap_or_else(||self.targets[0].id.clone())
    }
    pub fn select(&self,actor:&str,id:&str)->Result<()> {
        let id=id.trim().to_lowercase();
        if !self.targets.iter().any(|t|t.id==id){return Err("Unknown server".into());}
        self.db.execute("INSERT INTO user_selections VALUES (?1,?2,?3) ON CONFLICT(user_key) DO UPDATE SET server_id=excluded.server_id,updated_at=excluded.updated_at",
            params![actor,id,Utc::now().to_rfc3339()]).map_err(db_err)?;
        Ok(())
    }
    pub fn target(&self,id:&str)->Result<&Target>{self.targets.iter().find(|t|t.id==id).ok_or("Unknown server".into())}
    pub fn call(&self,id:&str,action:&str,name:&str,ips:&[String])->Result<Value> {
        let t=self.target(id)?;
        if let Some(url)=&t.url {
            let (method,path,body)=match action{
                "status"=>("GET","/v1/status".to_owned(),None),
                "containers"=>("GET","/v1/docker".to_owned(),None),
                "logs"=>("GET",format!("/v1/docker/{}/logs",http::encode(name)),None),
                "restart"=>("POST",format!("/v1/docker/{}/restart",http::encode(name)),None),
                "banned"=>("GET","/v1/fail2ban/banned".into(),None),
                "unban_all"=>("POST","/v1/fail2ban/unban-all".into(),None),
                "unban_ips"=>("POST","/v1/fail2ban/unban".into(),Some(json!({"ips":ips}).to_string())),
                _=>return Err("unknown action".into())
            };
            let (code,bytes)=http::request(&format!("{}{path}",url.trim_end_matches('/')),None,method,t.token.as_deref(),body.as_deref().map(str::as_bytes),if action=="restart"{35}else{8},http::MAX_RESPONSE)?;
            let mut payload:Value=serde_json::from_slice(&bytes).map_err(|_|format!("Agent HTTP {code}: invalid JSON"))?;
            if !(200..300).contains(&code)||payload["ok"]!=true{return Err(format!("Agent HTTP {code}: {}",payload["error"].as_str().unwrap_or("request failed")));}
            return Ok(payload["data"].take());
        }
        match action {
            "status"=>monitor::status(&t.id,&t.name),
            "containers"=>docker::containers(),
            "logs"=>docker::logs(name),
            "restart"=>Ok(docker::restart(name,&self.self_name)),
            "banned"=>Ok(fail2ban::banned(&self.socket)),
            "unban_all"=>Ok(fail2ban::unban(&self.socket,&[],true)),
            "unban_ips"=>Ok(fail2ban::unban(&self.socket,ips,false)),
            _=>Err("unknown action".into())
        }
    }
    pub fn mutate(&self,actor:&str,id:&str,action:&str,name:&str,ips:&[String])->Result<Value>{
        // Persist intent before touching privileged sockets. A failed final write
        // leaves an explicit unknown outcome rather than an invisible action.
        let resource=if action=="unban_ips"{ips.join(",")}else{name.to_owned()};
        let action_name=if action=="restart"{"restart_container"}else{action};
        self.db.execute("INSERT INTO audit_log(created_at,actor,server_id,action,resource,success,details) VALUES (?1,?2,?3,?4,?5,0,'pending: outcome unknown')",
            params![Utc::now().to_rfc3339(),actor,id,action_name,resource]).map_err(db_err)?;
        let row=self.db.last_insert_rowid();
        let result=self.call(id,action,name,ips);
        let (ok,details)=match &result{Ok(v)=>(v["ok"]==true,v["message"].as_str().unwrap_or("unknown")),Err(e)=>(false,e.as_str())};
        self.db.execute("UPDATE audit_log SET success=?1,details=?2 WHERE id=?3",params![ok,details,row]).map_err(|e|format!("action outcome may be committed; audit update failed: {e}"))?;
        result
    }
    pub fn status(&self,id:&str)->Result<Value>{
        let start=Instant::now();
        let result=self.call(id,"status","",&[]);
        let now=Utc::now().to_rfc3339();
        let (online,last,latency,error)=match &result{
            Ok(_)=>(true,Some(now.as_str()),Some(start.elapsed().as_secs_f64()*1000.0),None),
            Err(e)=>(false,None,None,Some(e.as_str()))
        };
        if let Err(e)=self.db.execute("INSERT INTO node_state(server_id,online,last_seen,latency_ms,error,updated_at) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(server_id) DO UPDATE SET online=excluded.online,last_seen=CASE WHEN excluded.online THEN excluded.last_seen ELSE node_state.last_seen END,latency_ms=excluded.latency_ms,error=excluded.error,updated_at=excluded.updated_at",params![id,online,last,latency,error,now]){eprintln!("node state persistence failed: {e}");}
        result
    }
    pub fn servers(&self)->String{
        let mut lines=String::new();
        for t in &self.targets{
            let state=self.db.query_row("SELECT online,latency_ms,error FROM node_state WHERE server_id=?1",[&t.id],|r|Ok((r.get::<_,bool>(0)?,r.get::<_,Option<f64>>(1)?,r.get::<_,Option<String>>(2)?))).optional().ok().flatten();
            let line=match state{
                Some((true,latency,_))=>format!("✅ {}: {:.0} ms",t.id,latency.unwrap_or(0.0)),
                Some((false,_,error))=>format!("❌ {}: {}",t.id,error.unwrap_or_default()),
                None=>format!("❔ {}: not checked yet",t.id)
            };
            lines.push_str(&line);lines.push('\n');
        }
        lines
    }
    pub fn acknowledge(&mut self,id:&str){if self.target(id).is_ok(){self.alerts.entry(id.to_owned()).or_default().ack=true;}}
    pub fn set_panic(&mut self,enabled:bool){self.panic=enabled;if enabled{for state in self.alerts.values_mut(){state.ack=false;}}}
    pub fn check(&mut self,id:&str)->Option<String>{
        let up=self.status(id).is_ok();
        let state=self.alerts.entry(id.to_owned()).or_default();
        if up{*state=Alert::default();return None;}
        state.failures=state.failures.saturating_add(1);
        let now=Instant::now();
        if !self.panic||state.ack||state.next.is_some_and(|n|n>now){return None;}
        let interval=if u64::from(state.failures)<=self.fast_attempts{self.fast_interval}else{self.slow_interval};
        state.next=now.checked_add(interval);
        Some(format!("❌ {id} {}",if self.lang.eq_ignore_ascii_case("ru"){"недоступен"}else{"unavailable"}))
    }
}
pub fn format_status(v:&Value)->String {
    let s=|k:&str|v[k].as_str().unwrap_or("—");
    let n=|k:&str|v[k].as_f64().unwrap_or(0.0);
    format!("{}\n\nUptime: {}\nCPU: {}%\nRAM: {} GiB / {} GiB ({}%)\nDisk: {} GiB / {} GiB ({}%)\nPing: {}",
        s("host_name"),s("uptime"),n("cpu_percent"),n("ram_used_gb"),n("ram_total_gb"),n("ram_percent"),
        n("disk_used_gb"),n("disk_total_gb"),n("disk_percent"),s("ping"))
}
pub fn format_result(v:&Value)->String{
    let mut s=v["message"].as_str().unwrap_or("Unknown result").to_owned();
    if let Some(details)=v["details"].as_object(){for(k,v)in details{s.push_str(&format!("\n{k}: {}",v.as_str().unwrap_or("—")));}}
    s
}
pub fn container_lines(v:&Value)->String {
    let Some(rows)=v.as_array() else{return "Invalid container list".into()};
    let mut rows:Vec<_>=rows.iter().collect();
    rows.sort_unstable_by_key(|r|r["name"].as_str().unwrap_or("").to_ascii_lowercase());
    rows.iter().map(|r|format!("{} | {} | {}",r["name"].as_str().unwrap_or(""),r["status"].as_str().unwrap_or(""),r["uptime"].as_str().unwrap_or(""))).collect::<Vec<_>>().join("\n")
}
pub fn report(hub:&Hub,id:&str)->String{
    let title=hub.tr("Scheduled report","Плановый отчёт");
    match hub.status(id){Ok(v)=>format!("{title}: {}",format_status(&v)),Err(_)=>format!("{title}: {id}\nserver unavailable")}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn ips(){assert_eq!(parse_ips("127.0.0.1; ::1, invalid 127.0.0.1"),vec!["127.0.0.1","::1"]);}
    #[test]fn key(){assert_eq!(server_key("agent--one","URL"),"SERVER_AGENT_ONE_URL");}
}
