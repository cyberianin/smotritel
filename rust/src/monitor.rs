use crate::http::Result;
use serde_json::{json, Value};
use std::{ffi::CString, fs, mem::MaybeUninit, path::Path, process::Command, thread, time::Duration};

fn read(path: &str) -> Result<String> { fs::read_to_string(path).map_err(|e| format!("{path}: {e}")) }
fn cpu() -> Result<(u64, u64)> {
    let raw = read("/proc/stat")?;
    let first = raw.lines().next().ok_or("missing CPU statistics")?;
    let mut values = [0u64; 8];
    let mut fields = first.split_whitespace();
    if fields.next() != Some("cpu") { return Err("invalid CPU statistics".into()); }
    for (i, field) in fields.take(8).enumerate() { values[i] = field.parse().map_err(|_| "invalid CPU counter")?; }
    Ok((values.iter().sum(), values[3].saturating_add(values[4])))
}
fn percent(used: u64, total: u64) -> f64 {
    if total == 0 { 0.0 } else { ((used as f64 / total as f64) * 1000.0).round() / 10.0 }
}
fn gb(bytes: u64) -> f64 { (bytes as f64 / 1073741824.0 * 100.0).round() / 100.0 }
pub fn duration(seconds: u64) -> String {
    let days = seconds / 86400;
    let tail = format!("{}:{:02}:{:02}", seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    match days { 0 => tail, 1 => format!("1 day, {tail}"), _ => format!("{days} days, {tail}") }
}
fn ram() -> Result<(u64, u64)> {
    let raw = read("/proc/meminfo")?;
    let lookup = |key: &str| raw.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        if k != key { return None; }
        v.split_whitespace().next()?.parse::<u64>().ok().map(|n| n.saturating_mul(1024))
    });
    let total = lookup("MemTotal").ok_or("missing MemTotal")?;
    let available = lookup("MemAvailable").ok_or("missing MemAvailable")?;
    Ok((total, total.saturating_sub(available)))
}
fn disk() -> Result<(u64,u64,u64)> {
    let path = CString::new(if Path::new("/hostfs").is_dir() { "/hostfs" } else { "/" }).unwrap();
    let mut stat = MaybeUninit::<libc::statvfs>::uninit();
    // statvfs initializes the output on success; path remains alive across the call.
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let stat = unsafe { stat.assume_init() };
    let block = stat.f_frsize as u64;
    let total = (stat.f_blocks as u64).saturating_mul(block);
    let used = (stat.f_blocks.saturating_sub(stat.f_bfree) as u64).saturating_mul(block);
    let available = (stat.f_bavail as u64).saturating_mul(block);
    Ok((total, used, available))
}
fn ping() -> String {
    let output = Command::new("ping").env("LC_ALL", "C").args(["-n", "-c", "1", "-W", "2", "-w", "3", "8.8.8.8"]).output();
    if let Ok(output) = output {
        let stdout = String::from_utf8_lossy(&output.stdout);
        for word in stdout.split_whitespace() {
            if let Some(value) = word.strip_prefix("time=").or_else(|| word.strip_prefix("time<")) {
                if value.parse::<f64>().is_ok() { return format!("{value} ms"); }
            }
        }
    }
    "unavailable".into()
}
pub fn status(server_id: &str, server_name: &str) -> Result<Value> {
    let (a, idle_a) = cpu()?;
    thread::sleep(Duration::from_millis(200));
    let (b, idle_b) = cpu()?;
    let elapsed = b.saturating_sub(a);
    let busy = elapsed.saturating_sub(idle_b.saturating_sub(idle_a));
    let (rt, ru) = ram()?;
    let (dt, du, da) = disk()?;
    let uptime = read("/proc/uptime")?.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()).ok_or("invalid uptime")?;
    let mut host = ["/hostfs/etc/hostname", "/etc/hostname"].iter().find_map(|p| fs::read_to_string(p).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())).unwrap_or_default();
    if host.is_empty() || host == "local" || host == server_id { host = server_name.to_owned(); }
    Ok(json!({"host_name":host,"cpu_percent":percent(busy,elapsed),
        "ram_total_gb":gb(rt),"ram_used_gb":gb(ru),"ram_percent":percent(ru,rt),
        "disk_total_gb":gb(dt),"disk_used_gb":gb(du),"disk_percent":percent(du,du.saturating_add(da)),
        "uptime":duration(uptime as u64),"ping":ping()}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn uptime_format() { assert_eq!(duration(90061), "1 day, 1:01:01"); }
    #[test] fn no_nan() { assert_eq!(percent(0,0),0.0); }
}
