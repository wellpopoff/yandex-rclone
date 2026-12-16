//! Наблюдение за локальными папками через inotify / FSEvents /
//! ReadDirectoryChangesW (крейт `notify`).
//!
//! Наблюдатель не синхронизирует сам: после затишья (debounce) он дописывает
//! имена изменившихся папок в `flags/watch-dirty`, а демон синхронизирует
//! только их (полный цикл по всем папкам остаётся на интервале и `flags/now`).

use anyhow::{Context, Result};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use yandex_rclone_core::log::log;
use yandex_rclone_core::paths;

/// Максимальная задержка перед запуском цикла при непрерывных изменениях:
/// иначе бесконечная запись в папку (логи, сборки) никогда не даст «затишья».
/// 5 минут: частые принудительные синки на HDD сильно нагружают диск, а
/// адаптивная пауза между частичными циклами всё равно соблюдается.
const MAX_DELAY: Duration = Duration::from_secs(300);

#[derive(Clone, PartialEq, Eq)]
pub struct WatchSignature {
    pub debounce_ms: u64,
    /// (имя папки из config.json, локальный путь)
    pub folders: Vec<(String, PathBuf)>,
    pub excludes: Vec<String>,
}

pub struct FolderWatcher {
    watcher: RecommendedWatcher,
    watched: HashSet<PathBuf>,
    pub signature: WatchSignature,
    stop_flag: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl FolderWatcher {
    pub fn start(
        signature: WatchSignature,
        suppress: Arc<AtomicBool>,
        syncing: Arc<Mutex<Option<String>>>,
        daemon_stop: Arc<AtomicBool>,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::channel::<notify::Result<Event>>();
        let watcher = notify::recommended_watcher(move |res| {
            let _ = tx.send(res);
        })
        .context("не удалось создать наблюдатель за файлами")?;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let thread_stop = stop_flag.clone();
        let sig = signature.clone();
        let join = thread::Builder::new()
            .name("file-watch".into())
            .spawn(move || watch_loop(rx, sig, suppress, syncing, thread_stop, daemon_stop))
            .context("не удалось запустить поток наблюдения")?;

        let mut result = Self {
            watcher,
            watched: HashSet::new(),
            signature,
            stop_flag,
            join: Some(join),
        };
        result.add_folders();
        Ok(result)
    }

    /// Обновляет набор наблюдений: обходит папки, пропуская исключённые и
    /// нечитаемые каталоги (рекурсивный watch падал целиком от одного
    /// нечитаемого подкаталога), следит за каждым каталогом отдельно.
    /// Новые каталоги подхватываются при следующем вызове add_folders.
    pub fn add_folders(&mut self) {
        let mut want: HashSet<PathBuf> = HashSet::new();
        for (_, root) in &self.signature.folders {
            if !root.exists() {
                continue;
            }
            for dir in collect_dirs(root, &self.signature.excludes) {
                want.insert(dir);
            }
        }
        // Исчезнувшие/исключённые каталоги убираем из учёта, чтобы при
        // повторном появлении их снова можно было взять под наблюдение.
        self.watched.retain(|path| want.contains(path));
        let mut added = 0usize;
        let mut failed = 0usize;
        for dir in want {
            if self.watched.contains(&dir) {
                continue;
            }
            match self.watcher.watch(&dir, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    self.watched.insert(dir);
                    added += 1;
                }
                Err(_) => failed += 1,
            }
        }
        if added > 0 {
            log(
                &paths::log_path(),
                &format!(
                    "WATCH: под наблюдением каталогов: {} (добавлено {})",
                    self.watched.len(),
                    added
                ),
            );
        }
        if failed > 0 {
            log(
                &paths::log_path(),
                &format!("WATCH: не удалось наблюдать каталогов: {failed}"),
            );
        }
    }

    pub fn watched_count(&self) -> usize {
        self.watched.len()
    }
}

/// Обходит дерево каталогов, не заходя в исключённые шаблонами и нечитаемые
/// (read_dir вернул ошибку) и в симлинки.
fn collect_dirs(root: &Path, excludes: &[String]) -> Vec<PathBuf> {
    let mut result = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(rel) = dir.strip_prefix(root) {
            let rel = rel.to_string_lossy().replace('\\', "/");
            if !rel.is_empty() && is_excluded(&rel, excludes) {
                continue;
            }
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        result.push(dir);
        for entry in entries.flatten() {
            let path = entry.path();
            let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
            if is_dir {
                stack.push(path);
            }
        }
    }
    result
}

impl Drop for FolderWatcher {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn watch_loop(
    rx: mpsc::Receiver<notify::Result<Event>>,
    sig: WatchSignature,
    suppress: Arc<AtomicBool>,
    syncing: Arc<Mutex<Option<String>>>,
    thread_stop: Arc<AtomicBool>,
    daemon_stop: Arc<AtomicBool>,
) {
    let debounce = Duration::from_millis(sig.debounce_ms.max(200));
    let dirty_flag = paths::flags_dir().join("watch-dirty");
    let pause_flag = paths::flags_dir().join("pause");
    let mut deadline: Option<Instant> = None;
    let mut first_event: Option<Instant> = None;
    let mut dirty: HashSet<String> = HashSet::new();

    while !thread_stop.load(Ordering::Relaxed) && !daemon_stop.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok(event)) => {
                if matches!(event.kind, EventKind::Access(_) | EventKind::Other) {
                    continue;
                }
                let suppressed = suppress.load(Ordering::Relaxed);
                let active: Option<String> = if suppressed {
                    syncing.lock().ok().and_then(|guard| guard.clone())
                } else {
                    None
                };
                if suppressed && active.is_none() {
                    // Между папками/после цикла — это шум самого bisync.
                    continue;
                }
                let mut relevant = false;
                for path in &event.paths {
                    if let Some(folder) = event_folder(path, &sig) {
                        // Скачанные файлы текущей папки не считаем правками;
                        // события остальных папок копим даже во время цикла.
                        if active.as_deref() == Some(folder.as_str()) {
                            continue;
                        }
                        dirty.insert(folder);
                        relevant = true;
                    }
                }
                if relevant {
                    let now = Instant::now();
                    if first_event.is_none() {
                        first_event = Some(now);
                    }
                    deadline = Some(now + debounce);
                }
            }
            Ok(Err(_)) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }

        if pause_flag.exists() {
            // Пока синхронизация на паузе — копить нечего.
            deadline = None;
            first_event = None;
            dirty.clear();
            continue;
        }
        if suppress.load(Ordering::Relaxed) {
            let active = syncing.lock().ok().and_then(|guard| guard.clone());
            if active.is_none() {
                // Пауза после цикла: события bisync «оседают».
                deadline = None;
                first_event = None;
                dirty.clear();
                continue;
            }
        }
        if let Some(due_at) = deadline {
            let timed_out = first_event
                .map(|started| started.elapsed() >= MAX_DELAY)
                .unwrap_or(false);
            if Instant::now() >= due_at || timed_out {
                deadline = None;
                first_event = None;
                if !dirty.is_empty() {
                    if let Ok(mut file) = OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&dirty_flag)
                    {
                        for name in dirty.drain() {
                            let line = serde_json::to_string(&name).unwrap_or_default();
                            let _ = writeln!(file, "{line}");
                        }
                    } else {
                        dirty.clear();
                    }
                }
            }
        }
    }
}

/// Возвращает имя папки из config.json, если путь относится к её локальному
/// дереву и не исключён шаблонами.
fn event_folder(path: &Path, sig: &WatchSignature) -> Option<String> {
    for (folder, root) in &sig.folders {
        if let Ok(rel) = path.strip_prefix(root) {
            return folder_from_rel(folder, rel, sig);
        }
    }
    // На macOS FSEvents может вернуть канонизированный путь (например,
    // /private/tmp вместо /tmp) — пробуем сопоставить по каноническим корням.
    let canon = std::fs::canonicalize(path).ok()?;
    for (folder, root) in &sig.folders {
        let Ok(canon_root) = std::fs::canonicalize(root) else {
            continue;
        };
        if let Ok(rel) = canon.strip_prefix(&canon_root) {
            return folder_from_rel(folder, rel, sig);
        }
    }
    None
}

fn folder_from_rel(folder: &str, rel: &Path, sig: &WatchSignature) -> Option<String> {
    let rel = rel.to_string_lossy().replace('\\', "/");
    if rel.is_empty() {
        return Some(folder.to_string());
    }
    if is_excluded(&rel, &sig.excludes) {
        None
    } else {
        Some(folder.to_string())
    }
}

/// Проверка пути по шаблонам исключений rclone (упрощённо: `*`, `?`, `**`).
pub fn is_excluded(rel_path: &str, patterns: &[String]) -> bool {
    let segments: Vec<&str> = rel_path
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if segments.is_empty() {
        return false;
    }
    for pattern in patterns {
        let pattern = pattern.trim();
        // Инверсные (!) шаблоны не считаем исключением: лишний цикл лучше,
        // чем пропущенное изменение.
        if pattern.is_empty() || pattern.starts_with('!') || pattern.starts_with('/') {
            continue;
        }
        let pattern = pattern.trim_end_matches('/');
        if pattern.is_empty() {
            continue;
        }
        let parts: Vec<&str> = pattern.split('/').collect();
        if parts.len() == 1 {
            // Шаблон без `/` в rclone матчит имя на любом уровне.
            if segments
                .iter()
                .any(|segment| wildcard_match(parts[0], segment))
            {
                return true;
            }
        } else if match_segments(&parts, &segments) {
            return true;
        }
    }
    false
}

fn match_segments(pattern: &[&str], segments: &[&str]) -> bool {
    if pattern.is_empty() {
        return segments.is_empty();
    }
    if pattern[0] == "**" {
        // `**` — ноль или больше сегментов.
        if match_segments(&pattern[1..], segments) {
            return true;
        }
        return !segments.is_empty() && match_segments(pattern, &segments[1..]);
    }
    if segments.is_empty() || !wildcard_match(pattern[0], segments[0]) {
        return false;
    }
    match_segments(&pattern[1..], &segments[1..])
}

/// Сопоставление с `*` (любая последовательность) и `?` (один символ).
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(star_pos) = star {
            pi = star_pos + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patterns(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn excludes_match_rclone_style() {
        let pats = patterns(&[
            "~$*",
            "*.tmp",
            "**/node_modules/**",
            "**/.git/**",
            "**/__pycache__/**",
            "**/.venv*/**",
        ]);
        assert!(is_excluded("a/b/node_modules/c.js", &pats));
        assert!(is_excluded("node_modules/c.js", &pats));
        assert!(is_excluded(".git/objects/ab/cd", &pats));
        assert!(is_excluded("docs/~$report.docx", &pats));
        assert!(is_excluded("src/main.py.tmp", &pats));
        assert!(is_excluded("proj/.venv312/lib/x", &pats));
        assert!(!is_excluded("src/main.rs", &pats));
        assert!(is_excluded("node_modules", &pats));
        assert!(!is_excluded("OpenCode/session/main.qml", &pats));
    }

    #[test]
    fn wildcard_basics() {
        assert!(wildcard_match("*.tmp", "a.tmp"));
        assert!(wildcard_match("~$*", "~$doc.docx"));
        assert!(wildcard_match("a?c", "abc"));
        assert!(!wildcard_match("*.tmp", "a.txt"));
    }

    #[test]
    fn event_maps_to_folder_and_honours_excludes() {
        let sig = WatchSignature {
            debounce_ms: 1000,
            folders: vec![("Docs".into(), PathBuf::from("/data/Docs"))],
            excludes: patterns(&["**/node_modules/**", "*.tmp"]),
        };
        assert_eq!(
            event_folder(Path::new("/data/Docs/a/b.txt"), &sig),
            Some("Docs".into())
        );
        assert_eq!(
            event_folder(Path::new("/data/Docs/a/x.tmp"), &sig),
            None
        );
        assert_eq!(
            event_folder(Path::new("/data/Other/a.txt"), &sig),
            None
        );
    }
}
