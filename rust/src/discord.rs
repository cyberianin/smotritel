use crate::{config::Config,hub::{self,Hub},http::{self,Result}};
use serde_json::{json,Value};
use std::{collections::HashMap,io::ErrorKind,net::TcpStream,sync::mpsc::{self,Receiver,SyncSender,TrySendError},thread,time::{Duration,Instant}};
use tungstenite::{client::connect_with_config,stream::MaybeTlsStream,protocol::WebSocketConfig,Message,WebSocket,Error as WsError};

type Socket=WebSocket<MaybeTlsStream<TcpStream>>;
const API:&str="https://discord.com/api/v10";
struct Interaction {id:String,token:String,app:String,user:i64,data:Value}
pub struct Discord {token:String,admins:Vec<i64>,rx:Receiver<Interaction>,hits:HashMap<(i64,String),Instant>}
fn api(token:Option<&str>,method:&str,path:&str,body:Option<&Value>,timeout:u64)->Result<Value>{
    let auth=token.map(|t|format!("Bot {t}"));
    let data=body.map(|b|b.to_string());
    let (code,bytes)=http::request_auth(&format!("{API}{path}"),None,method,auth.as_deref(),data.as_deref().map(str::as_bytes),timeout,262144)
        .map_err(|_|"Discord transport error")?;
    if !(200..300).contains(&code){return Err(format!("Discord HTTP {code}"));}
    if bytes.is_empty(){return Ok(Value::Null);}
    serde_json::from_slice(&bytes).map_err(|_|"Discord invalid JSON".into())
}
fn safe_id(s:&str)->bool{!s.is_empty()&&s.len()<=24&&s.bytes().all(|c|c.is_ascii_digit())}
fn safe_token(s:&str)->bool{!s.is_empty()&&s.len()<=512&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'_'|b'-'))}
fn content(text:&str)->String{
    let mut out=String::new();
    let mut len=0;
    for c in text.chars(){if len+c.len_utf16()>1900{break;}len+=c.len_utf16();out.push(c);}
    if out.is_empty(){"—".into()}else{out}
}
fn message(text:&str)->Value{json!({"content":content(text),"allowed_mentions":{"parse":[]}})}
fn reply(i:&Interaction,text:&str)->Result<()>{
    api(None,"PATCH",&format!("/webhooks/{}/{}/messages/@original",i.app,i.token),Some(&message(text)),10)?;
    Ok(())
}
fn callback(i:&Interaction,payload:&Value)->Result<()>{
    api(None,"POST",&format!("/interactions/{}/{}/callback",i.id,i.token),Some(payload),2)?;
    Ok(())
}
fn command(name:&str,desc:&str,options:Vec<Value>)->Value{json!({"name":name,"description":desc,"type":1,"options":options})}
fn option(name:&str,desc:&str,kind:u8,required:bool)->Value{json!({"name":name,"description":desc,"type":kind,"required":required})}
fn commands()->Value{
    let sub=|name:&str,desc:&str,opts:Vec<Value>|json!({"type":1,"name":name,"description":desc,"options":opts});
    json!([
        command("server","Server selection",vec![sub("select","Select active server",vec![option("server_id","Server ID",3,true)])]),
        command("servers","Show node health",vec![]),
        command("status","Show server status",vec![]),
        command("docker","Docker commands",vec![
            sub("list","Show Docker containers",vec![]),sub("restart","Restart Docker container",vec![option("name","Container name",3,true)]),
            sub("logs","Read Docker logs",vec![option("name","Container name",3,true)])]),
        command("unban_all","Unban all Fail2Ban IPs",vec![]),
        command("unban_ips","Unban specific Fail2Ban IPs",vec![option("ips","IPv4/IPv6 addresses",3,true)]),
        command("banned","Show banned IPs",vec![]),
        command("panic","Enable or disable panic alerts",vec![option("enabled","Enable panic",5,false)])
    ])
}
fn send(ws:&mut Socket,v:&Value)->Result<()>{ws.send(Message::Text(v.to_string().into())).map_err(|_|"Discord gateway write failed".into())}
fn dispatch(v:&Value,admins:&[i64],tx:&SyncSender<Interaction>){
    if v["type"]!=2{return;}
    let (Some(id),Some(token),Some(app))=(v["id"].as_str(),v["token"].as_str(),v["application_id"].as_str())else{return};
    if !safe_id(id)||!safe_id(app)||!safe_token(token){return;}
    let user=v["member"]["user"]["id"].as_str().or_else(||v["user"]["id"].as_str()).and_then(|s|s.parse::<i64>().ok()).unwrap_or(0);
    let i=Interaction{id:id.into(),token:token.into(),app:app.into(),user,data:v["data"].clone()};
    if !admins.contains(&user){let _=callback(&i,&json!({"type":4,"data":{"content":"Access denied.","flags":64,"allowed_mentions":{"parse":[]}}}));return;}
    // Acknowledge before enqueueing; no privileged action executes if the ack fails.
    if callback(&i,&json!({"type":5,"data":{"flags":64}})).is_err(){return;}
    match tx.try_send(i){
        Ok(())=>{},
        Err(TrySendError::Full(i))=>{let _=reply(&i,"Server busy; try again.");},
        Err(TrySendError::Disconnected(_))=>{}
    }
}
fn session(token:&str,admins:&[i64],tx:&SyncSender<Interaction>,registered:&mut bool)->Result<()>{
    let cfg=WebSocketConfig::default().read_buffer_size(8192).write_buffer_size(8192)
        .max_message_size(Some(262144)).max_frame_size(Some(262144)).max_write_buffer_size(65536);
    let (mut ws,_)=connect_with_config("wss://gateway.discord.gg/?v=10&encoding=json",Some(cfg),0).map_err(|_|"Discord gateway connect failed")?;
    match ws.get_mut(){
        MaybeTlsStream::Plain(s)=>{s.set_read_timeout(Some(Duration::from_secs(1))).map_err(|e|e.to_string())?;s.set_write_timeout(Some(Duration::from_secs(3))).map_err(|e|e.to_string())?;},
        MaybeTlsStream::NativeTls(s)=>{s.get_mut().set_read_timeout(Some(Duration::from_secs(1))).map_err(|e|e.to_string())?;s.get_mut().set_write_timeout(Some(Duration::from_secs(3))).map_err(|e|e.to_string())?;},
        _=>return Err("unsupported Discord transport".into())
    }
    let mut seq=Value::Null;
    let mut heartbeat=None;
    let mut interval=Duration::from_secs(45);
    let mut awaiting=false;
    let hello_deadline=Instant::now()+Duration::from_secs(15);
    loop{
        let now=Instant::now();
        if heartbeat.is_none()&&now>=hello_deadline{return Err("Discord gateway hello timeout".into());}
        if heartbeat.is_some_and(|t|now>=t){
            if awaiting{return Err("Discord heartbeat acknowledgement timeout".into());}
            send(&mut ws,&json!({"op":1,"d":seq}))?;
            awaiting=true;heartbeat=Some(now+interval);
        }
        let msg=match ws.read(){
            Ok(m)=>m,
            Err(WsError::Io(e)) if matches!(e.kind(),ErrorKind::WouldBlock|ErrorKind::TimedOut)=>continue,
            Err(_)=>return Err("Discord gateway disconnected".into())
        };
        let raw=match msg{Message::Text(s)=>s,Message::Close(_)=>return Err("Discord gateway closed".into()),Message::Ping(_)=>{let _=ws.flush();continue;},_=>continue};
        let v:Value=serde_json::from_str(raw.as_str()).map_err(|_|"invalid Discord gateway event")?;
        if v["s"].is_number(){seq=v["s"].clone();}
        match v["op"].as_u64(){
            Some(10)=>{
                let ms=v["d"]["heartbeat_interval"].as_u64().filter(|n|*n>=1000&&*n<=300000).ok_or("invalid heartbeat interval")?;
                interval=Duration::from_millis(ms);
                heartbeat=Some(Instant::now()+interval/2);
                send(&mut ws,&json!({"op":2,"d":{"token":token,"intents":0,"properties":{"os":"linux","browser":"smotritel","device":"smotritel"}}}))?;
            }
            Some(11)=>awaiting=false,
            Some(1)=>{send(&mut ws,&json!({"op":1,"d":seq}))?;awaiting=true;},
            Some(7|9)=>return Err("Discord gateway reconnect requested".into()),
            Some(0)=>{
                match v["t"].as_str(){
                    Some("READY")=>{
                        if !*registered{
                            let app=v["d"]["application"]["id"].as_str().filter(|s|safe_id(s)).ok_or("missing Discord application ID")?;
                            api(Some(token),"PUT",&format!("/applications/{app}/commands"),Some(&commands()),10)?;
                            *registered=true;
                        }
                        eprintln!("Smotritel Discord gateway ready");
                    }
                    Some("INTERACTION_CREATE")=>dispatch(&v["d"],admins,tx),
                    _=>{}
                }
            }
            _=>{}
        }
    }
}
impl Discord {
    pub fn new(c:&Config)->Result<Self>{
        let token=hub::token(c,"discord_bot_token",&["DISCORD_BOT_TOKEN"]);
        if !safe_token(&token){return Err("invalid Discord bot token".into());}
        let admins=hub::admins(c,"discord_admin_ids",&["DISCORD_ADMIN_IDS"])?;
        if admins.is_empty(){return Err("Discord requires explicit administrator IDs".into());}
        let (tx,rx)=mpsc::sync_channel(4);
        let t=token.clone();let a=admins.clone();
        thread::Builder::new().name("discord-gateway".into()).stack_size(512*1024).spawn(move||{
            let mut registered=false;
            loop{
                if let Err(e)=session(&t,&a,&tx,&mut registered){eprintln!("Discord: {e}");}
                thread::sleep(Duration::from_secs(10));
            }
        }).map_err(|e|e.to_string())?;
        Ok(Self{token,admins,rx,hits:HashMap::new()})
    }
    pub fn broadcast(&self,text:&str){
        for id in &self.admins{
            let result=(||->Result<()>{
                let channel=api(Some(&self.token),"POST","/users/@me/channels",Some(&json!({"recipient_id":id.to_string()})),10)?;
                let id=channel["id"].as_str().filter(|s|safe_id(s)).ok_or("invalid Discord DM channel")?;
                // Avoid dropping later server data at Discord's 2000-character limit.
                let mut part=String::new();let mut units=0;
                for c in text.chars(){
                    if units+c.len_utf16()>1900{api(Some(&self.token),"POST",&format!("/channels/{id}/messages"),Some(&message(&part)),10)?;part.clear();units=0;}
                    part.push(c);units+=c.len_utf16();
                }
                if !part.is_empty(){api(Some(&self.token),"POST",&format!("/channels/{id}/messages"),Some(&message(&part)),10)?;}
                Ok(())
            })();
            if let Err(e)=result{eprintln!("Discord delivery: {e}");}
        }
    }
    pub fn drain(&mut self,hub:&mut Hub){
        for _ in 0..4{
            let Ok(i)=self.rx.try_recv()else{break};
            let text=self.execute(hub,&i).unwrap_or_else(|e|format!("Error: {e}"));
            if let Err(e)=reply(&i,&text){eprintln!("Discord reply: {e}");}
        }
    }
    fn execute(&mut self,hub:&mut Hub,i:&Interaction)->Result<String>{
        if !self.admins.contains(&i.user){return Err("Access denied.".into());}
        let name=i.data["name"].as_str().ok_or("invalid command")?;
        let root=&i.data["options"];
        let group=root.get(0).and_then(|v|v["name"].as_str()).unwrap_or("");
        let (action,opts)=if matches!(name,"server"|"docker"){(format!("{name}/{group}"),&root[0]["options"])}else{(name.to_owned(),root)};
        let arg=|key:&str|opts.as_array().and_then(|v|v.iter().find(|x|x["name"]==key)).map(|v|&v["value"]);
        let string=|key:&str|arg(key).and_then(Value::as_str).ok_or("missing command argument");
        if !matches!(action.as_str(),"server/select"|"servers"|"status"|"docker/list"|"docker/restart"|"docker/logs"|"unban_all"|"unban_ips"|"banned"|"panic"){return Err("unknown command".into());}
        let now=Instant::now();
        self.hits.retain(|_,t|now.duration_since(*t)<Duration::from_secs(2));
        if self.hits.insert((i.user,action.clone()),now).is_some(){return Err("Slow down a little.".into());}
        let actor=format!("discord:{}",i.user);
        let id=hub.selected(&actor);
        match action.as_str(){
            "server/select"=>{let id=string("server_id")?;hub.select(&actor,id)?;Ok(format!("Server: {}",hub.selected(&actor)))},
            "servers"=>Ok(hub.servers()),
            "status"=>Ok(hub::format_status(&hub.status(&id)?)),
            "docker/list"=>Ok(hub::container_lines(&hub.call(&id,"containers","",&[])?)),
            "docker/logs"=>Ok(hub.call(&id,"logs",string("name")?,&[])?["logs"].as_str().unwrap_or("").to_owned()),
            "docker/restart"=>Ok(hub::format_result(&hub.mutate(&actor,&id,"restart",string("name")?,&[])?)),
            "banned"=>Ok(hub::format_result(&hub.call(&id,"banned","",&[])?)),
            "unban_all"=>Ok(hub::format_result(&hub.mutate(&actor,&id,"unban_all","",&[])?)),
            "unban_ips"=>{let ips=hub::parse_ips(string("ips")?);if ips.is_empty(){return Err("No valid IP addresses found.".into());}Ok(hub::format_result(&hub.mutate(&actor,&id,"unban_ips","",&ips)?))},
            "panic"=>{if let Some(enabled)=arg("enabled").and_then(Value::as_bool){hub.set_panic(enabled);}Ok(format!("Panic mode {}",if hub.panic{"enabled"}else{"disabled"}))},
            _=>Err("unknown command".into())
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn command_contract(){let v=commands();assert!(v.as_array().unwrap().iter().any(|c|c["name"]=="docker"));}
    #[test]fn mention_safety(){assert_eq!(message("@everyone")["allowed_mentions"]["parse"],json!([]));}
    #[test]fn unicode_bound(){assert_eq!(content(&"😀".repeat(2000)).encode_utf16().count(),1900);}
}
