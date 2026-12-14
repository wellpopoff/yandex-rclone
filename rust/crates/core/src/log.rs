use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

pub fn log(path: &Path, message: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > MAX_LOG_BYTES {
            // sync.log.2 -> .3, .1 -> .2, текущий -> .1 (храним 3 архива).
            for index in (1..3).rev() {
                let from = path.with_extension(format!("log.{index}"));
                let to = path.with_extension(format!("log.{}", index + 1));
                let _ = fs::remove_file(&to);
                let _ = fs::rename(&from, &to);
            }
            let rotated = path.with_extension("log.1");
            let _ = fs::remove_file(&rotated);
            let _ = fs::rename(path, &rotated);
        }
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(
            file,
            "{} {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            message
        );
    }
}
