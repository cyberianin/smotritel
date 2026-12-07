use crate::{docker::provider, http::Result};
use serde_json::{json, Map, Value};
use serde_pickle::{DeOptions, SerOptions, Value as Pickle};
use std::{io::{Read,Write}, net::IpAddr, os::unix::net::UnixStream, time::{Duration,Instant}};

const END: &[u8] = b"<F2B_END_COMMAND>";
const CLOSE: &[u8] = b"<F2B_CLOSE_COMMAND>";
fn send(path: &str, command: &[String]) -> Result<Pickle> {
    let mut socket = UnixStream::connect(path).map_err(|e| e.to_string())?;
    let timeout = Duration::from_secs(5);
    socket.set_write_timeout(Some(timeout)).map_err(|e|e.to_string())?;
    let payload = serde_pickle::to_vec(&command.to_vec(),SerOptions::new()).map_err(|e|e.to_string())?;
    socket.write_all(&payload).and_then(|_|socket.write_all(END)).map_err(|e|e.to_string())?;
    let start = Instant::now();
    let mut bytes = Vec::new();
    let mut chunk = [0;4096];
    loop {
        let remaining = timeout.checked_sub(start.elapsed()).filter(|v| !v.is_zero()).ok_or("Fail2Ban read deadline")?;
        socket.set_read_timeout(Some(remaining)).map_err(|e|e.to_string())?;
        let n = socket.read(&mut chunk).map_err(|e|e.to_string())?;
        if n == 0 { return Err("truncated Fail2Ban response".into()); }
        if n > 262144usize.saturating_sub(bytes.len()) { return Err("Fail2Ban response too large".into()); }
        let search = bytes.len().saturating_sub(END.len()-1);
        bytes.extend_from_slice(&chunk[..n]);
        if let Some(pos) = bytes[search..].windows(END.len()).position(|v| v == END) {
            bytes.truncate(search+pos);
            break;
        }
    }
    let _ = socket.write_all(CLOSE).and_then(|_|socket.write_all(END));
    serde_pickle::value_from_slice(&bytes,DeOptions::new()).map_err(|e|e.to_string())
}
fn command(path: &str, args: &[String]) -> Result<Pickle> {
    match send(path,args)? {
        Pickle::Tuple(mut v) if v.len()==2 => {
            let payload = v.pop().unwrap();
            match v.pop() {
                Some(Pickle::I64(0)) => Ok(payload),
                _ => Err(format!("Fail2Ban command failed: {payload:?}")),
            }
        }
        v => Ok(v),
    }
}
fn text(v: &Pickle) -> String {
    match v { Pickle::String(s) => s.clone(), _ => format!("{v:?}") }
}
fn jail_list(v: &Pickle) -> Option<String> {
    match v {
        Pickle::List(items) | Pickle::Tuple(items) => {
            if items.len()==2 && matches!(&items[0],Pickle::String(s) if s=="Jail list") { return Some(text(&items[1])); }
            items.iter().find_map(jail_list)
        }
        Pickle::String(s) => s.lines().find_map(|l|l.split_once("Jail list:").map(|(_,v)|v.trim().to_owned())),
        _ => None,
    }
}
fn failure(e: String) -> Value { json!({"ok":false,"message":"Fail2Ban is unavailable.","details":{"error":e}}) }
pub fn banned(path: &str) -> Value {
    let result = (|| -> Result<Value> {
        let status = command(path,&["status".into()])?;
        let jails = jail_list(&status).unwrap_or_default();
        let mut details = Map::new();
        for jail in jails.split(',').map(str::trim).filter(|v|!v.is_empty()) {
            let value = command(path,&["status".into(),jail.into()]).map(|v|text(&v)).unwrap_or_else(|e|e);
            details.insert(jail.into(),Value::String(value));
        }
        Ok(json!({"ok":true,"message":"Fail2Ban banned IPs.","details":details}))
    })();
    result.unwrap_or_else(failure)
}
pub fn unban(path: &str, ips: &[String], all: bool) -> Value {
    let mut args = vec!["unban".into()];
    if all { args.push("--all".into()); }
    else {
        for ip in ips {
            match ip.parse::<IpAddr>() {
                Ok(ip) => { let ip=ip.to_string(); if !args.contains(&ip) { args.push(ip); } }
                Err(_) => return provider(false,"Invalid IP address."),
            }
        }
        if args.len()==1 { return provider(false,"No valid IP addresses found."); }
    }
    command(path,&args).map(|v|provider(true,text(&v))).unwrap_or_else(failure)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn structured_jails() {
        let v=Pickle::List(vec![Pickle::Tuple(vec![Pickle::String("Jail list".into()),Pickle::String("sshd, nginx".into())])]);
        assert_eq!(jail_list(&v).as_deref(),Some("sshd, nginx"));
    }
    #[test] fn rejects_invalid_before_socket() { assert_eq!(unban("/no/socket",&["bad".into()],false)["ok"],false); }
}
