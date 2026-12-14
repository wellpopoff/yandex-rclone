use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Status {
    pub path: PathBuf,
    pub data: Map<String, Value>,
}

impl Status {
    pub fn load(path: &Path) -> Self {
        let data = fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        Self {
            path: path.to_path_buf(),
            data,
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Чистим поля, оставшиеся от старых версий/прошлых ошибок:
        // updated больше не используется, lastErrorTime без lastError врёт.
        let mut data = self.data.clone();
        data.remove("updated");
        if data.get("lastError").map(Value::is_null).unwrap_or(false) {
            data.remove("lastErrorTime");
        }
        let mut text = serde_json::to_string_pretty(&data)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        text.push('\n');
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, text)?;
        crate::replace_file(&tmp, &self.path)
    }

    pub fn set(&mut self, key: &str, value: Value) {
        self.data.insert(key.to_string(), value);
    }

    /// Убирает из карты папок записи, которых больше нет в конфиге.
    pub fn retain_folders(&mut self, names: &[String]) {
        if let Some(folders) = self.data.get_mut("folders").and_then(Value::as_object_mut) {
            folders.retain(|name, _| names.contains(name));
        }
    }

    pub fn get_str(&self, key: &str) -> Option<String> {
        self.data
            .get(key)
            .and_then(Value::as_str)
            .map(ToString::to_string)
    }

    pub fn folder(&mut self, name: &str, state: &str, error: Option<&str>, percent: Option<f64>) {
        let folders = self.data.entry("folders").or_insert_with(|| json!({}));
        if !folders.is_object() {
            *folders = json!({});
        }
        let obj = folders.as_object_mut().unwrap();
        let entry = obj.entry(name.to_string()).or_insert_with(|| json!({}));
        if !entry.is_object() {
            *entry = json!({});
        }
        let entry = entry.as_object_mut().unwrap();
        entry.insert("state".into(), json!(state));
        entry.insert(
            "error".into(),
            error.map(|e| json!(e)).unwrap_or(Value::Null),
        );
        entry.insert(
            "percent".into(),
            percent.map(|p| json!(p)).unwrap_or(Value::Null),
        );
        if state == "ok" {
            entry.insert("lastOk".into(), json!(crate::now_iso()));
        }
    }
}
