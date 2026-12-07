use crate::{config::Config,hub::{self,Hub},http::{self,Result}};
use serde_json::{json,Value};
use std::{collections::HashMap,time::{Duration,Instant}};

const PAGE:usize=10;
const MAX_CONTAINERS:usize=512;
struct Menu {
    nonce:u64,chat:i64,server:String,items:Vec<(String,String)>,logs_only:bool,
    expires:Instant,
}
pub struct Telegram {
    token:String, base:String, admins:Vec<i64>,offset:i64,nonce:u64,
    menus:HashMap<i64,Menu>, pending:HashMap<i64,(i64,String,Instant)>,
}
fn button(text:impl Into<String>,data:impl Into<String>)->Value {
    json!({"text":text.into(),"callback_data":data.into()})
}
fn inline(rows:Vec<Vec<Value>>)->Value{json!({"inline_keyboard":rows})}
fn chunks(text:&str,max:usize)->Vec<&str>{
    let mut out=Vec::new();
    let mut start=0;
    let mut count=0;
    for (i,c) in text.char_indices(){
        let n=c.len_utf16();
        if count+n>max {out.push(&text[start..i]);start=i;count=0;}
        count+=n;
    }
    if start<text.len(){out.push(&text[start..]);}
    out
}
fn escape(s:&str)->String{
    let mut out=String::with_capacity(s.len());
    for c in s.chars(){
        match c{'&'=>out.push_str("&amp;"),'<'=>out.push_str("&lt;"),'>'=>out.push_str("&gt;"),'"'=>out.push_str("&quot;"),_=>out.push(c)}
    }
    out
}
fn status_html(title:&str,v:&Value)->String{
    let field=|k:&str|escape(v[k].as_str().unwrap_or("—"));
    let number=|k:&str|v[k].as_f64().map(|n|format!("{n:.1}")).unwrap_or_else(||"—".into());
    format!("<h2>{}</h2><p><b>{}</b></p><table><tr><th>Metric</th><th>Value</th></tr><tr><td>Uptime</td><td>{}</td></tr><tr><td>CPU</td><td>{}%</td></tr><tr><td>RAM</td><td>{} / {} GiB ({}%)</td></tr><tr><td>Disk</td><td>{} / {} GiB ({}%)</td></tr><tr><td>Ping</td><td>{}</td></tr></table>",
        escape(title),field("host_name"),field("uptime"),number("cpu_percent"),number("ram_used_gb"),number("ram_total_gb"),number("ram_percent"),
        number("disk_used_gb"),number("disk_total_gb"),number("disk_percent"),field("ping"))
}
impl Telegram {
    pub fn new(c:&Config)->Result<Self>{
        let token=hub::token(c,"bot_token",&["BOT_TOKEN","TG_BOT_TOKEN"]);
        if token.is_empty(){return Err("MODE=hub requires BOT_TOKEN/TG_BOT_TOKEN".into());}
        if !token.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b':'|b'_'|b'-')){return Err("invalid Telegram token format".into());}
        let admins=hub::admins(c,"bot_admin_ids",&["BOT_ADMIN_IDS","TG_ADMIN_IDS"])?;
        if admins.is_empty(){return Err("Telegram requires explicit administrator IDs".into());}
        let base=std::env::var("TELEGRAM_API_BASE").unwrap_or_else(|_|"https://api.telegram.org".into());
        let base=base.trim_end_matches('/').to_owned();
        if base!="https://api.telegram.org" && !base.strip_prefix("https://127.0.0.1:").is_some_and(|p|p.parse::<u16>().is_ok_and(|n|n>0)){
            return Err("TELEGRAM_API_BASE must be Telegram or an explicit loopback HTTPS endpoint".into());
        }
        let nonce=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_|"invalid system clock")?.as_nanos() as u64;
        Ok(Self{token,base,admins,offset:0,nonce,menus:HashMap::new(),pending:HashMap::new()})
    }
    fn api(&self,method:&str,body:&Value,timeout:u64)->Result<Value>{
        let payload=serde_json::to_vec(body).map_err(|_|"invalid Telegram payload")?;
        // Never log the full curl error: the URL embeds the bot credential.
        let (status,bytes)=http::request(&format!("{}/bot{}/{}",self.base,self.token,method),None,"POST",None,Some(&payload),timeout,262144)
            .map_err(|_|format!("Telegram {method} transport error"))?;
        let mut v:Value=serde_json::from_slice(&bytes).map_err(|_|format!("Telegram {method}: invalid JSON"))?;
        if status!=200||v["ok"]!=true{return Err(format!("Telegram {method}: HTTP {status}, error {}",v["error_code"]));}
        Ok(v["result"].take())
    }
    pub fn start(&self)->Result<()> {
        self.api("deleteWebhook",&json!({"drop_pending_updates":false}),10)?;
        eprintln!("Smotritel Telegram frontend ready");
        Ok(())
    }
    fn send(&self,chat:i64,text:&str,keyboard:Option<Value>)->Result<()>{
        let text=if text.is_empty(){"—"}else{text};
        let parts=chunks(text,3900);
        let last=parts.len().saturating_sub(1);
        for (i,part) in parts.into_iter().enumerate(){
            let mut payload=json!({"chat_id":chat,"text":part});
            if i==last{if let Some(k)=&keyboard{payload["reply_markup"]=k.clone();}}
            self.api("sendMessage",&payload,10)?;
        }
        Ok(())
    }
    fn rich(&self,chat:i64,html:&str,keyboard:Option<Value>)->Result<()>{
        if html.chars().count()>30000{return Err("Rich message exceeds local size bound".into());}
        let mut payload=json!({"chat_id":chat,"rich_message":{"html":html,"skip_entity_detection":true}});
        if let Some(k)=keyboard{payload["reply_markup"]=k;}
        self.api("sendRichMessage",&payload,10)?;
        Ok(())
    }
    pub fn report(&self,hub:&Hub,id:&str,status:&Result<Value>){
        let title=hub.tr("Scheduled report","Плановый отчёт");
        let (html,plain)=match status{
            Ok(v)=>(status_html(title,v),format!("{title}: {}",hub::format_status(v))),
            Err(_)=>(format!("<h2>{}</h2><p>{}: unavailable</p>",escape(title),escape(id)),format!("{title}: {id}: unavailable"))
        };
        for &admin in &self.admins{
            if let Err(e)=self.rich(admin,&html,None){
                // Retry using plain text only on a definite API rejection, not an
                // ambiguous transport failure that may already have delivered.
                if e.contains("HTTP 400,")||e.contains("HTTP 404,"){let _=self.send(admin,&plain,None);}
                else{eprintln!("Telegram rich report: {e}");}
            }
        }
    }
    pub fn broadcast(&self,text:&str,keyboard:Option<Value>){
        for &id in &self.admins{
            if let Err(e)=self.send(id,text,keyboard.clone()){eprintln!("Telegram delivery: {e}");}
        }
    }
    pub fn alert(&self,id:&str,text:&str){
        // Use the short stable target index only in an acknowledgement; mutating
        // container operations are bound to a menu snapshot instead.
        let data=format!("alert:ack:{id}");
        let mut rows=vec![vec![button("Disable panic","panic:disable")]];
        if data.len()<=64{rows.insert(0,vec![button("Seen",data)]);}
        self.broadcast(text,Some(inline(rows)));
    }
    fn keyboard(hub:&Hub,actor:&str)->Value{
        let mut rows=vec![vec!["📊 Status".to_owned(),"🖥 Servers".to_owned()],vec!["📦 Docker".to_owned(),"🔓 Unban F2B".to_owned()],vec!["📋 Logs".to_owned()]];
        if hub.targets.len()>1{rows.push(vec![format!("Server: {}",hub.selected(actor)),"Select server".to_owned()]);}
        json!({"keyboard":rows,"resize_keyboard":true})
    }
    fn open_menu(&mut self,hub:&Hub,user:i64,chat:i64,server:String,logs_only:bool)->Result<()> {
        let v=hub.call(&server,"containers","",&[])?;
        let rows=v.as_array().ok_or("invalid container list")?;
        if rows.len()>MAX_CONTAINERS{return Err("container list exceeds menu bound".into());}
        let mut items=Vec::with_capacity(rows.len());
        for r in rows{
            if let Some(name)=r["name"].as_str(){
                if name.len()>255 {return Err("container name too long".into());}
                items.push((name.to_owned(),r["status"].as_str().unwrap_or("unknown").to_owned()));
            }
        }
        items.sort_unstable_by(|a,b|a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
        if items.is_empty(){return self.send(chat,hub.tr("No containers found.","Контейнеры не найдены."),None);}
        self.nonce=self.nonce.checked_add(1).ok_or("menu sequence exhausted")?;
        self.menus.insert(user,Menu{nonce:self.nonce,chat,server,items,logs_only,expires:Instant::now()+Duration::from_secs(600)});
        self.page(user,chat,self.nonce,0)
    }
    fn menu(&self,user:i64,chat:i64,nonce:u64)->Result<&Menu>{
        self.menus.get(&user).filter(|m|m.nonce==nonce&&m.chat==chat&&m.expires>Instant::now()).ok_or("Menu expired; open Docker again".into())
    }
    fn page(&self,user:i64,chat:i64,nonce:u64,page:usize)->Result<()> {
        let m=self.menu(user,chat,nonce)?;
        let pages=m.items.len().div_ceil(PAGE);
        let page=page.min(pages.saturating_sub(1));
        let mut buttons=Vec::new();
        let mut text=format!("Docker: {} ({}/{})",m.server,page+1,pages);
        for (i,(name,status)) in m.items.iter().enumerate().skip(page*PAGE).take(PAGE){
            text.push_str(&format!("\n{name} | {status}"));
            buttons.push(vec![button(format!("{name} ({status})"),format!("d:{nonce}:s:{i}"))]);
        }
        if pages>1{buttons.push(vec![button("<",format!("d:{nonce}:p:{}",page.saturating_sub(1))),button(">",format!("d:{nonce}:p:{}",(page+1).min(pages-1)))]);}
        self.send(chat,&text,Some(inline(buttons)))
    }
    fn message(&mut self,hub:&mut Hub,user:i64,chat:i64,text:&str)->Result<()> {
        let actor=format!("telegram:{user}");
        let server=hub.selected(&actor);
        if let Some((bound_chat,bound_server,expires))=self.pending.remove(&user){
            if bound_chat==chat&&expires>Instant::now()&&!text.starts_with('/')&&!matches!(text,"📊 Status"|"🖥 Servers"|"📦 Docker"|"📋 Logs"|"🔓 Unban F2B"|"Select server")&&!text.starts_with("Server:"){
                let ips=hub::parse_ips(text);
                if ips.is_empty(){self.pending.insert(user,(bound_chat,bound_server,expires));return self.send(chat,hub.tr("No valid IP addresses found.","Валидные IP-адреса не найдены."),None);}
                let v=hub.mutate(&actor,&bound_server,"unban_ips","",&ips)?;
                return self.send(chat,&hub::format_result(&v),None);
            }
        }
        match text{
            "/start"=>self.send(chat,hub.tr("Smotritel is online. Server control panel is active.","Смотритель на связи. Пульт управления сервером активирован."),Some(Self::keyboard(hub,&actor))),
            "/status"|"📊 Status"=>{let v=hub.status(&server)?;let html=status_html(hub.tr("Server status","Статус сервера"),&v);self.rich(chat,&html,None)},
            "/servers"|"🖥 Servers"=>self.send(chat,&hub.servers(),None),
            "/docker"|"📦 Docker"=>self.open_menu(hub,user,chat,server,false),
            "/logs"|"📋 Logs"=>self.open_menu(hub,user,chat,server,true),
            "/banned"=>self.send(chat,&hub::format_result(&hub.call(&server,"banned","",&[])?),None),
            "🔓 Unban F2B"=> {
                self.nonce=self.nonce.checked_add(1).ok_or("menu sequence exhausted")?;
                let n=self.nonce;
                self.menus.insert(user,Menu{nonce:n,chat,server,items:vec![],logs_only:false,expires:Instant::now()+Duration::from_secs(600)});
                self.send(chat,hub.tr("Choose Fail2Ban unban mode.","Выбери режим разбана Fail2Ban."),Some(inline(vec![vec![button(hub.tr("Unban all","Разбанить всех"),format!("f:{n}:all"))],vec![button(hub.tr("Unban IPs","Разбанить IP"),format!("f:{n}:ips"))]])))
            }
            "/panic on"|"/panic enable"=>{hub.set_panic(true);self.send(chat,"Panic mode enabled",None)}
            "/panic off"|"/panic disable"=>{hub.set_panic(false);self.send(chat,"Panic mode disabled",None)}
            "/panic"=>self.send(chat,if hub.panic{"Panic mode is enabled"}else{"Panic mode is disabled"},None),
            "Select server"=>self.select_menu(hub,chat),
            _ if text.starts_with("Server:")=>self.select_menu(hub,chat),
            _=>Ok(())
        }
    }
    fn select_menu(&self,hub:&Hub,chat:i64)->Result<()>{
        let rows=hub.targets.iter().enumerate().map(|(i,t)|vec![button(&t.id,format!("server:index:{i}"))]).collect();
        self.send(chat,"Select server",Some(inline(rows)))
    }
    fn callback(&mut self,hub:&mut Hub,user:i64,chat:i64,data:&str)->Result<()>{
        let actor=format!("telegram:{user}");
        if let Some(id)=data.strip_prefix("alert:ack:"){hub.acknowledge(id);return self.send(chat,&format!("Alert acknowledged: {id}"),None);}
        if data=="panic:disable"{hub.set_panic(false);return self.send(chat,"Panic mode disabled",None);}
        if let Some(i)=data.strip_prefix("server:index:"){
            let i=i.parse::<usize>().map_err(|_|"invalid target index")?;
            let id=hub.targets.get(i).ok_or("Unknown server")?.id.clone();
            hub.select(&actor,&id)?;
            self.menus.remove(&user);self.pending.remove(&user);
            return self.send(chat,&format!("Server: {id}"),Some(Self::keyboard(hub,&actor)));
        }
        let p:Vec<&str>=data.split(':').collect();
        match p.as_slice(){
            ["f",n,action]=>{
                let n=n.parse::<u64>().map_err(|_|"invalid menu")?;
                let server=self.menu(user,chat,n)?.server.clone();
                self.menus.remove(&user);
                match *action{
                    "all"=>self.send(chat,&hub::format_result(&hub.mutate(&actor,&server,"unban_all","",&[])?),None),
                    "ips"=>{self.pending.insert(user,(chat,server,Instant::now()+Duration::from_secs(600)));self.send(chat,hub.tr("Send IPv4/IPv6 addresses separated by whitespace or commas.","Отправь IPv4/IPv6 адреса через пробел или запятую."),None)}
                    _=>Err("Unknown action".into())
                }
            }
            ["d",n,action,i]=>{
                let n=n.parse::<u64>().map_err(|_|"invalid menu")?;
                let i=i.parse::<usize>().map_err(|_|"invalid index")?;
                if *action=="p"{return self.page(user,chat,n,i);}
                let m=self.menu(user,chat,n)?;
                let (name,status)=m.items.get(i).ok_or("Unknown container")?.clone();
                let server=m.server.clone();
                let logs_only=m.logs_only;
                match *action{
                    "s" if !logs_only=>self.send(chat,&format!("{name} | {status}"),Some(inline(vec![vec![button("Logs",format!("d:{n}:l:{i}")),button("Restart",format!("d:{n}:r:{i}"))],vec![button("Back",format!("d:{n}:p:{}",i/PAGE))]]))),
                    "s"|"l"=>{let v=hub.call(&server,"logs",&name,&[])?;self.rich(chat,&format!("<h3>{}</h3><pre>{}</pre>",escape(&name),escape(v["logs"].as_str().filter(|s|!s.is_empty()).unwrap_or("No logs returned."))),None)}
                    "r" if !logs_only=>{
                        self.menus.remove(&user);
                        self.send(chat,&hub::format_result(&hub.mutate(&actor,&server,"restart",&name,&[])?),None)
                    }
                    _=>Err("Unknown action".into())
                }
            }
            _=>Err("Menu expired; reopen the control panel".into())
        }
    }
    pub fn poll(&mut self,hub:&mut Hub,wait:u64)->Result<()>{
        self.menus.retain(|_,m|m.expires>Instant::now());
        self.pending.retain(|_,(_,_,expires)|*expires>Instant::now());
        let v=self.api("getUpdates",&json!({"offset":self.offset,"timeout":wait,"limit":8,"allowed_updates":["message","callback_query"]}),wait+10)?;
        let updates=v.as_array().ok_or("invalid Telegram updates")?;
        for update in updates{
            if let Some(id)=update["update_id"].as_i64(){self.offset=self.offset.max(id.saturating_add(1));}
            let callback=&update["callback_query"];
            let (user,chat,result)=if callback.is_object(){
                let Some(user)=callback["from"]["id"].as_i64()else{continue};
                let Some(chat)=callback["message"]["chat"]["id"].as_i64()else{continue};
                if !self.admins.contains(&user)||chat!=user{continue;}
                if let Some(id)=callback["id"].as_str(){let _=self.api("answerCallbackQuery",&json!({"callback_query_id":id}),5);}
                (user,chat,self.callback(hub,user,chat,callback["data"].as_str().unwrap_or("")))
            }else{
                let m=&update["message"];
                let Some(user)=m["from"]["id"].as_i64()else{continue};
                let Some(chat)=m["chat"]["id"].as_i64()else{continue};
                if !self.admins.contains(&user)||chat!=user{continue;}
                (user,chat,self.message(hub,user,chat,m["text"].as_str().unwrap_or("")))
            };
            let _=user;
            if let Err(e)=result{let _=self.send(chat,&format!("Error: {e}"),None);}
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn escapes_untrusted_content(){assert_eq!(escape("<a>&\""),"&lt;a&gt;&amp;&quot;");}
    #[test]fn status_uses_table(){let v=json!({"host_name":"<host>","cpu_percent":1.0});let s=status_html("Status",&v);assert!(s.contains("<table>")&&s.contains("&lt;host&gt;")&&!s.contains("<host>"));}
    #[test]fn chunks_utf16(){assert_eq!(chunks("a😀б",2),vec!["a","😀","б"]);}
    #[test]fn callback_lengths(){assert!(format!("d:{}:r:{}",u64::MAX,MAX_CONTAINERS).len()<=64);}
}
