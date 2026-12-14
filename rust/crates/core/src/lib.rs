pub mod config;
pub mod log;
pub mod paths;
pub mod platform;
pub mod skip;
pub mod status;

/// Текущее время в формате Python-версии: 2026-12-06T15:30:24+03:00
pub fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// Атомарная (насколько возможно) замена файла.
///
/// На Windows `fs::rename` не перезаписывает существующий файл, поэтому
/// `status.json`/`skip.json` переставали бы обновляться после первого прохода.
pub fn replace_file(tmp: &std::path::Path, destination: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let _ = std::fs::remove_file(destination);
    }
    std::fs::rename(tmp, destination)
}
