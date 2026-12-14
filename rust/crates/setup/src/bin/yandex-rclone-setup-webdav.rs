//! Настройка WebDAV-доступа через пароль приложения.

use std::process::exit;

use yandex_rclone_core::paths;
use yandex_rclone_setup::{
    ask_pair, backup_conf, chmod600, last_error, notify, restore_conf, run_rclone, verify,
};

fn main() {
    let mut login: Option<String> = None;
    let mut password: Option<String> = None;
    let mut help = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--login" => login = args.next(),
            "--password" => password = args.next(),
            "--help" | "-h" => help = true,
            other => {
                eprintln!("неизвестный параметр: {other}");
                exit(1);
            }
        }
    }
    if help {
        println!(
            "yandex-rclone-setup-webdav — резервный доступ по WebDAV\n\n\
             yandex-rclone-setup-webdav [--login LOGIN --password APP_PASSWORD]\n\n\
             Пароль приложения: https://id.yandex.ru/security/app-passwords"
        );
        return;
    }

    let (login, password) = match (login, password) {
        (Some(login), Some(password)) if !login.is_empty() && !password.is_empty() => {
            (login, password)
        }
        _ => {
            let text = "Создайте пароль приложения для «Файлов» (WebDAV):\n\
                        https://id.yandex.ru/security/app-passwords\n\n\
                        Введите логин Яндекс ID и созданный пароль.\n\
                        Пароль сохранится только в ~/.config/rclone/rclone.conf.";
            match ask_pair(
                "Яндекс.Диск — доступ по WebDAV",
                text,
                "Логин Яндекс ID",
                "Пароль приложения",
                true,
            ) {
                Some(pair) => pair,
                None => {
                    println!("отменено");
                    exit(1);
                }
            }
        }
    };

    let obscured = match run_rclone(&["obscure".to_string(), password.clone()], 60) {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }
        Ok(output) => {
            eprintln!("{}", last_error(&output));
            exit(2);
        }
        Err(err) => {
            eprintln!("{err:#}");
            exit(2);
        }
    };

    let conf = paths::rclone_config();
    let backup = match backup_conf(&conf, "before-webdav") {
        Ok(backup) => backup,
        Err(err) => {
            eprintln!("{err:#}");
            exit(2);
        }
    };
    let created = run_rclone(
        &[
            "config".to_string(),
            "create".to_string(),
            "yandex".to_string(),
            "webdav".to_string(),
            "url=https://webdav.yandex.ru".to_string(),
            "vendor=other".to_string(),
            format!("user={login}"),
            format!("pass={obscured}"),
            "--non-interactive".to_string(),
        ],
        60,
    )
    .map(|output| output.status.success())
    .unwrap_or(false);
    if !created {
        restore_conf(&conf, &backup);
        eprintln!("не удалось записать remote «yandex»");
        exit(2);
    }
    chmod600(&conf);

    match verify("yandex") {
        Ok(result) if result.ok => {
            println!("ok, папок в облаке: {}", result.dirs.len());
            for name in &result.dirs {
                println!("  {name}");
            }
            notify("Доступ по WebDAV настроен.");
        }
        Ok(result) => {
            restore_conf(&conf, &backup);
            eprintln!("ошибка проверки: {}", result.error);
            exit(2);
        }
        Err(err) => {
            restore_conf(&conf, &backup);
            eprintln!("{err:#}");
            exit(2);
        }
    }
}
