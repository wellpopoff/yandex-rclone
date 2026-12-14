use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

const NTFS_INVALID: &str = "<>:\"/\\|?*";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SkipEntry {
    pub path: String,
    pub count: i64,
    pub last_error: Option<String>,
    pub last_seen: Option<String>,
    pub permanent: bool,
}

pub type SkipFile = BTreeMap<String, Vec<SkipEntry>>;

pub fn load(path: &Path) -> SkipFile {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save(path: &Path, data: &SkipFile) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut text) = serde_json::to_string_pretty(data) {
        text.push('\n');
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = crate::replace_file(&tmp, path);
        }
    }
}

/// Файлы, которые действительно исключаем из прохода:
/// permanent — недопустимое имя; остальные — после threshold неудач.
pub fn skipped_paths(data: &SkipFile, folder: &str, threshold: i64) -> Vec<String> {
    data.get(folder)
        .map(|entries| {
            entries
                .iter()
                .filter(|entry| entry.permanent || entry.count >= threshold)
                .map(|entry| entry.path.clone())
                .collect()
        })
        .unwrap_or_default()
}

pub fn record_failures(
    data: &mut SkipFile,
    folder: &str,
    paths: &[String],
    error: &str,
    threshold: i64,
) -> Vec<SkipEntry> {
    let entries = data.entry(folder.to_string()).or_default();
    for path in paths {
        let entry = if let Some(found) = entries.iter_mut().find(|e| e.path == *path) {
            found
        } else {
            entries.push(SkipEntry {
                path: path.clone(),
                ..Default::default()
            });
            entries.last_mut().unwrap()
        };
        entry.count += 1;
        entry.last_error = Some(error.chars().take(300).collect());
        entry.last_seen = Some(crate::now_iso());
    }
    entries
        .iter()
        .filter(|entry| entry.count >= threshold)
        .cloned()
        .collect()
}

pub fn record_invalid(data: &mut SkipFile, folder: &str, relative: &str, reason: &str) {
    let entries = data.entry(folder.to_string()).or_default();
    let entry = if let Some(found) = entries.iter_mut().find(|e| e.path == relative) {
        found
    } else {
        entries.push(SkipEntry {
            path: relative.to_string(),
            ..Default::default()
        });
        entries.last_mut().unwrap()
    };
    entry.last_error = Some(reason.to_string());
    entry.last_seen = Some(crate::now_iso());
    entry.permanent = true;
}

/// Первый компонент пути, который нельзя создать на NTFS.
pub fn invalid_component(relative: &str) -> Option<(usize, String)> {
    for (index, part) in relative.split('/').enumerate() {
        if part.is_empty() {
            continue;
        }
        if let Some(ch) = part
            .chars()
            .find(|ch| NTFS_INVALID.contains(*ch) || (*ch as u32) < 32)
        {
            return Some((index, format!("символ «{ch}» недопустим на NTFS")));
        }
        if part.ends_with(' ') || part.ends_with('.') {
            return Some((
                index,
                "имя не может заканчиваться пробелом или точкой на NTFS".to_string(),
            ));
        }
    }
    None
}

pub fn escape_filter(pattern: &str) -> String {
    let mut out = String::new();
    for ch in pattern.chars() {
        if "*?[]\\".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

pub fn skip_excludes(relative: &str, restrict: bool) -> Vec<String> {
    let parts: Vec<&str> = relative.split('/').filter(|p| !p.is_empty()).collect();
    if restrict {
        if let Some((index, _)) = invalid_component(relative) {
            if index + 1 < parts.len() {
                let prefix = parts[..=index].join("/");
                let escaped = escape_filter(&prefix);
                return vec![escaped.clone(), format!("{escaped}/**")];
            }
        }
    }
    vec![escape_filter(relative)]
}
