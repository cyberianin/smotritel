use serde_yaml::Value;
use std::{env, fs, path::Path};

pub struct Config {
    yaml: Value,
}
impl Config {
    pub fn load() -> Result<Self, String> {
        let explicit = env::var("CONFIG_FILE").unwrap_or_default();
        let paths = if explicit.trim().is_empty() {
            vec!["smotritel.yml".into(), "smotritel.yaml".into()]
        } else { vec![explicit] };
        for path in paths {
            if Path::new(&path).exists() {
                let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
                if meta.len() > 262144 { return Err("configuration too large".into()); }
                let data = fs::read_to_string(path).map_err(|e| e.to_string())?;
                let yaml: Value = serde_yaml::from_str(&data).map_err(|e| e.to_string())?;
                if !yaml.is_mapping() && !yaml.is_null() { return Err("configuration must be a mapping".into()); }
                return Ok(Self { yaml });
            }
        }
        Ok(Self { yaml: Value::Null })
    }
    pub fn yaml(&self) -> &Value { &self.yaml }
    pub fn value(&self, key: &str, env_key: &str, default: &str) -> String {
        if let Ok(v) = env::var(env_key) { if !v.trim().is_empty() { return v; } }
        self.yaml.get(key).and_then(scalar).unwrap_or_else(|| default.to_owned())
    }
    pub fn positive(&self, key: &str, env_key: &str, default: u64) -> u64 {
        self.value(key, env_key, "").parse().ok().filter(|n| *n > 0).unwrap_or(default)
    }
}
pub fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}
