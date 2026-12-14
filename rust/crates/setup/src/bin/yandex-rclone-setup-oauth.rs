//! Настройка REST API (OAuth-приложение) через `rclone authorize`.

use std::process::exit;

use yandex_rclone_core::paths;
use yandex_rclone_setup::{
    ask_pair, backup_conf, chmod600, last_error, notify, restore_conf, run_rclone, verify,
};

fn main() {
    let mut client_id: Option<String> = None;
    let mut client_secret: Option<String> = None;
    let mut help = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--client-id" => client_id = args.next(),
            "--client-secret" => client_secret = args.next(),
            "--help" | "-h" => help = true,
            other => {
                eprintln!("неизвестный параметр: {other}");
                exit(1);
            }
        }
    }
    if help {
        println!(
            "yandex-rclone-setup-oauth — доступ к Яндекс.Диску через своё OAuth-приложение\n\n\
             yandex-rclone-setup-oauth [--client-id ID --client-secret SECRET]\n\n\
             Приложение: https://oauth.yandex.ru/client/new/\n\
             Callback URI: http://127.0.0.1:53682/"
        );
        return;
    }

    let (id, secret) = match (client_id, client_secret) {
        (Some(id), Some(secret)) if !id.is_empty() && !secret.is_empty() => (id, secret),
        _ => {
            let text = "Создайте OAuth-приложение:\n\
                        https://oauth.yandex.ru/client/new/\n\n\
                        Callback URI: http://127.0.0.1:53682/\n\
                        Права: Яндекс.Диск — чтение, запись, информация.\n\n\
                        Значения сохранятся только в ~/.config/rclone/rclone.conf.";
            match ask_pair(
                "Яндекс.Диск — доступ через REST API",
                text,
                "ClientID",
                "Client secret",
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

    notify("Откройте браузер и разрешите доступ к Яндекс.Диску.");
    let output = match run_rclone(
        &[
            "authorize".to_string(),
            "yandex".to_string(),
            id.clone(),
            secret.clone(),
        ],
        900,
    ) {
        Ok(output) => output,
        Err(err) => {
            eprintln!("{err:#}");
            exit(2);
        }
    };
    if !output.status.success() {
        eprintln!("ошибка авторизации: {}", last_error(&output));
        exit(2);
    }
    let token = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with('{') && line.contains("access_token"))
        .map(ToString::to_string);
    let Some(token) = token else {
        eprintln!("не удалось разобрать ответ авторизации");
        exit(2);
    };

    let conf = paths::rclone_config();
    let backup = match backup_conf(&conf, "before-oauth") {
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
            "yandex".to_string(),
            format!("client_id={id}"),
            format!("client_secret={secret}"),
            format!("token={token}"),
            "--non-interactive".to_string(),
        ],
        60,
    )
    .map(|output| output.status.success())
    .unwrap_or(false);
    if !created {
        restore_conf(&conf, &backup);
        eprintln!("не удалось записать remote «yandex»");
        exit(3);
    }
    chmod600(&conf);

    match verify("yandex") {
        Ok(result) if result.ok => {
            let hashes = if result.hashes.is_empty() {
                "нет".to_string()
            } else {
                result.hashes.clone()
            };
            println!("ok, папок в облаке: {}, хэши: {hashes}", result.dirs.len());
            for name in result.dirs.iter().take(40) {
                println!("  {name}");
            }
            println!("REST API работает");
            notify("Доступ через REST API настроен.");
        }
        Ok(result) => {
            restore_conf(&conf, &backup);
            eprintln!("проверка не прошла: {}", result.error);
            notify("REST API недоступен, прежний rclone.conf восстановлен.");
            exit(3);
        }
        Err(err) => {
            restore_conf(&conf, &backup);
            eprintln!("{err:#}");
            exit(3);
        }
    }
}
