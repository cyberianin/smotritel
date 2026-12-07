use curl::easy::{Easy, List};
use std::time::Duration;
pub type Result<T> = std::result::Result<T, String>;
pub const MAX_RESPONSE: usize = 1024 * 1024;

pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { out.push(b as char); }
        else { use std::fmt::Write; let _ = write!(out, "%{b:02X}"); }
    }
    out
}
pub fn request(url: &str, socket: Option<&str>, method: &str, token: Option<&str>,
               body: Option<&[u8]>, seconds: u64, limit: usize) -> Result<(u32, Vec<u8>)> {
    request_auth(url,socket,method,token.map(|t|format!("Bearer {t}")).as_deref(),body,seconds,limit)
}
pub fn request_auth(url: &str, socket: Option<&str>, method: &str, authorization: Option<&str>,
                    body: Option<&[u8]>, seconds: u64, limit: usize) -> Result<(u32, Vec<u8>)> {
    let mut easy = Easy::new();
    let err = |e: curl::Error| e.to_string();
    easy.url(url).map_err(err)?;
    easy.connect_timeout(Duration::from_secs(3)).map_err(err)?;
    easy.timeout(Duration::from_secs(seconds)).map_err(err)?;
    easy.follow_location(false).map_err(err)?;
    easy.signal(false).map_err(err)?;
    if url.starts_with("https://127.0.0.1:") {
        if let Ok(path)=std::env::var("SMOTRITEL_LOOPBACK_CA_FILE") { easy.cainfo(&path).map_err(err)?; }
    }
    easy.useragent("Smotritel (https://github.com/cyberianin/smotritel, 0.3.0)").map_err(err)?;
    if let Some(path) = socket {
        easy.proxy("").map_err(err)?;
        easy.unix_socket_path(Some(path)).map_err(err)?;
    }
    let mut headers = List::new();
    if let Some(auth) = authorization { headers.append(&format!("Authorization: {auth}")).map_err(err)?; }
    if method == "POST" {
        easy.post(true).map_err(err)?;
        easy.post_fields_copy(body.unwrap_or(b"")).map_err(err)?;
        if body.is_some() { headers.append("Content-Type: application/json").map_err(err)?; }
    } else if matches!(method,"PUT"|"PATCH") {
        easy.post_fields_copy(body.unwrap_or(b"")).map_err(err)?;
        easy.custom_request(method).map_err(err)?;
        headers.append("Content-Type: application/json").map_err(err)?;
    } else if method != "GET" { return Err("unsupported HTTP method".into()); }
    easy.http_headers(headers).map_err(err)?;
    let mut bytes = Vec::new();
    let mut overflow = false;
    let transfer_result = {
        let mut transfer = easy.transfer();
        transfer.write_function(|chunk| {
            if chunk.len() > limit.saturating_sub(bytes.len()) {
                overflow = true;
                return Ok(0);
            }
            bytes.extend_from_slice(chunk);
            Ok(chunk.len())
        }).map_err(err)?;
        transfer.perform()
    };
    if overflow { return Err("HTTP response exceeds configured bound".into()); }
    transfer_result.map_err(err)?;
    Ok((easy.response_code().map_err(err)?, bytes))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn encodes_path_segments() { assert_eq!(encode("a/b ?"), "a%2Fb%20%3F"); }
}
