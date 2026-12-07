use crate::{http::{self, Result}, monitor::duration};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};

const SOCKET: &str = "/var/run/docker.sock";
pub fn provider(ok: bool, message: impl Into<String>) -> Value {
    json!({"ok":ok,"message":message.into(),"details":{}})
}
fn call(path: &str, method: &str, timeout: u64, limit: usize) -> Result<Vec<u8>> {
    let (code, bytes) = http::request(&format!("http://localhost{path}"), Some(SOCKET), method, None, None, timeout, limit)?;
    if !(200..300).contains(&code) { return Err(format!("Docker HTTP {code}")); }
    Ok(bytes)
}
fn get_json(path: &str) -> Result<Value> {
    serde_json::from_slice(&call(path,"GET",5,http::MAX_RESPONSE)?).map_err(|e| e.to_string())
}
fn inspect(name: &str) -> Result<Value> { get_json(&format!("/containers/{}/json",http::encode(name))) }
pub fn containers() -> Result<Value> {
    let list = get_json("/containers/json?all=1")?;
    let rows = list.as_array().ok_or("invalid Docker list")?;
    let mut result = Vec::with_capacity(rows.len());
    for row in rows {
        let id = row["Id"].as_str().ok_or("missing Docker container ID")?;
        let detail = inspect(id)?;
        let state = &detail["State"];
        let uptime = state["StartedAt"].as_str().filter(|v| !v.starts_with("0001-"))
            .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
            .map(|v| duration(Utc::now().signed_duration_since(v.with_timezone(&Utc)).num_seconds().max(0) as u64))
            .unwrap_or_else(|| "not running".into());
        result.push(json!({"name":detail["Name"].as_str().unwrap_or("").trim_start_matches('/'),
            "status":state["Status"].as_str().unwrap_or("unknown"),"uptime":uptime,"health":state["Health"]["Status"]}));
    }
    Ok(Value::Array(result))
}
pub fn restart(name: &str, self_name: &str) -> Value {
    let result = (|| -> Result<Value> {
        let detail = inspect(name)?;
        let canonical = detail["Name"].as_str().ok_or("missing container name")?.trim_start_matches('/');
        let id = detail["Id"].as_str().ok_or("missing container ID")?;
        let hostname = std::env::var("HOSTNAME").unwrap_or_default();
        if canonical.eq_ignore_ascii_case(self_name.trim_start_matches('/')) ||
            (!hostname.is_empty() && id.starts_with(&hostname)) {
            return Ok(provider(false,"Restart of Smotritel container is blocked."));
        }
        call(&format!("/containers/{}/restart",http::encode(id)),"POST",30,65536)?;
        Ok(provider(true,format!("Container {canonical} restarted.")))
    })();
    result.unwrap_or_else(|e| json!({"ok":false,"message":"Docker restart failed.","details":{"error":e}}))
}
fn demux(bytes: &[u8], tty: bool) -> Result<Vec<u8>> {
    if tty { return Ok(bytes.to_vec()); }
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let header = bytes.get(pos..pos+8).ok_or("truncated Docker log header")?;
        if !matches!(header[0], 0..=2) || header[1..4] != [0,0,0] { return Err("invalid Docker log frame".into()); }
        let length = u32::from_be_bytes(header[4..8].try_into().unwrap()) as usize;
        pos += 8;
        let end = pos.checked_add(length).ok_or("invalid Docker log length")?;
        out.extend_from_slice(bytes.get(pos..end).ok_or("truncated Docker log frame")?);
        pos = end;
    }
    Ok(out)
}
pub fn sanitize(text: &str) -> String {
    let mut chars = text.chars().peekable();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for c in chars.by_ref() { if ('@'..='~').contains(&c) { break; } }
        } else if c != '\0' { out.push(c); }
    }
    let boundary = out.char_indices().rev().nth(3499).map(|(i,_)|i).unwrap_or(0);
    out.drain(..boundary);
    out
}
pub fn logs(name: &str) -> Result<Value> {
    let detail = inspect(name)?;
    let id = detail["Id"].as_str().ok_or("missing container ID")?;
    let tty = detail["Config"]["Tty"].as_bool().unwrap_or(false);
    let bytes = call(&format!("/containers/{}/logs?stdout=1&stderr=1&tail=20",http::encode(id)),"GET",5,262144)?;
    let clean = sanitize(&String::from_utf8_lossy(&demux(&bytes,tty)?));
    Ok(json!({"logs":clean}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn frames() { assert_eq!(demux(&[1,0,0,0,0,0,0,2,b'o',b'k'],false).unwrap(),b"ok"); }
    #[test] fn rejects_truncated_frames() { assert!(demux(&[1,0,0,0,0,0,0,2,b'o'],false).is_err()); }
    #[test] fn strips_terminal_sequences() { assert_eq!(sanitize("\u{1b}[31mabc\u{1b}[0m\0"),"abc"); }
    #[test] fn truncates_unicode() { assert_eq!(sanitize(&"я".repeat(4000)).chars().count(),3500); }
}
