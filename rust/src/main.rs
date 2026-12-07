mod config;
mod hub;
mod docker;
mod fail2ban;
mod http;
mod monitor;
use config::Config;
use serde_json::{json, Value};
use std::io::Read;
use subtle::ConstantTimeEq;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

struct Agent {
    id: String,
    name: String,
    self_name: String,
    socket: String,
    token: String,
}
fn decode_segment(s: &str) -> Option<String> {
    let mut out=Vec::new();
    let mut bytes=s.bytes();
    while let Some(b)=bytes.next() {
        if b==b'%' {
            let a=(bytes.next()? as char).to_digit(16)?;
            let b=(bytes.next()? as char).to_digit(16)?;
            out.push((a*16+b) as u8);
        } else { out.push(b); }
    }
    String::from_utf8(out).ok().filter(|s| !s.is_empty() && !s.contains('/') && !s.contains('\0'))
}
fn route(agent: &Agent, request: &mut Request) -> (u16,Value) {
    let auth = request.headers().iter().find(|h|h.field.equiv("Authorization")).map(|h|h.value.as_str()).unwrap_or("");
    if !bool::from(auth.as_bytes().ct_eq(agent.token.as_bytes())) {
        return (401,json!({"ok":false,"error":"unauthorized"}));
    }
    let raw=request.url().split('?').next().unwrap_or("").to_owned();
    let path=raw.strip_prefix("/v1").filter(|p|p.starts_with('/')).unwrap_or(&raw);
    let method=request.method().clone();
    let result = match (method,path) {
        (Method::Get,"/health") => monitor::status(&agent.id,&agent.name).map(|status|json!({
            "api_version":"v1","agent_version":env!("CARGO_PKG_VERSION"),"server_id":agent.id,"server_name":agent.name,"status":status
        })),
        (Method::Get,"/status") => monitor::status(&agent.id,&agent.name),
        (Method::Get,"/docker") => docker::containers(),
        (Method::Get,"/fail2ban/banned") => Ok(fail2ban::banned(&agent.socket)),
        (Method::Post,"/fail2ban/unban-all") => Ok(fail2ban::unban(&agent.socket,&[],true)),
        (Method::Post,"/fail2ban/unban") => {
            let mut body=Vec::new();
            if request.as_reader().take(16385).read_to_end(&mut body).is_err() || body.len()>16384 {
                return (400,json!({"ok":false,"error":"invalid request body"}));
            }
            let ips=serde_json::from_slice::<Value>(&body).ok().and_then(|v|v.get("ips").cloned())
                .and_then(|v|serde_json::from_value::<Vec<String>>(v).ok());
            match ips {
                Some(ips) => Ok(fail2ban::unban(&agent.socket,&ips,false)),
                None => return (400,json!({"ok":false,"error":"ips must be a list"})),
            }
        }
        (method,path) => {
            let action=path.strip_prefix("/docker/").and_then(|s|s.rsplit_once('/'));
            match action.and_then(|(name,action)|decode_segment(name).map(|name|(name,action))) {
                Some((name,"logs")) if method==Method::Get => docker::logs(&name),
                Some((name,"restart")) if method==Method::Post => Ok(docker::restart(&name,&agent.self_name)),
                _ => return (404,json!({"ok":false,"error":"not found"})),
            }
        }
    };
    match result {
        Ok(data) => (200,json!({"ok":true,"data":data})),
        Err(error) => (if path=="/health" {503}else{500},json!({"ok":false,"error":error})),
    }
}
fn run() -> http::Result<()> {
    let config=Config::load()?;
    let mode=config.value("mode","MODE","hub");
    if mode.trim().to_ascii_lowercase()!="agent" {
        return Err("Rust hub is not yet implemented; use the existing hub image".into());
    }
    let token=config.value("api_token","API_TOKEN","");
    if token.trim().is_empty() { return Err("MODE=agent requires API_TOKEN".into()); }
    let id=config.value("server_id","SERVER_ID","local").trim().to_lowercase();
    let agent=Agent {
        name:config.value("server_name","SERVER_NAME",&id),id,
        self_name:config.value("self_container_name","SMOTRITEL_CONTAINER_NAME","Smotritel"),
        socket:config.value("f2b_sock_path","F2B_SOCK_PATH","/var/run/fail2ban/fail2ban.sock"),
        token:format!("Bearer {token}"),
    };
    let port=config.positive("port","PORT",8799);
    if port>65535 { return Err("PORT out of range".into()); }
    let server=Server::http(format!("0.0.0.0:{port}")).map_err(|e|e.to_string())?;
    eprintln!("Smotritel Rust agent listening on {port}");
    for mut request in server.incoming_requests() {
        let (code,body)=route(&agent,&mut request);
        let response=Response::from_string(body.to_string()).with_status_code(StatusCode(code))
            .with_header(Header::from_bytes(&b"Content-Type"[..],&b"application/json"[..]).unwrap());
        let _=request.respond(response);
    }
    Ok(())
}
fn main() {
    if let Err(e)=run() { eprintln!("Smotritel: {e}"); std::process::exit(1); }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn path_encoding() { assert_eq!(decode_segment("a%2Db").as_deref(),Some("a-b")); assert!(decode_segment("%2F").is_none()); }
}
