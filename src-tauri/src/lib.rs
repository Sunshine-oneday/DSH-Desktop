#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::env;
use std::io;
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use tauri::Manager;

const HARNESS_PORT: u16 = 3080;

struct ServerState {
    // None means the port was already served by a process outside this app.
    owned_child: Mutex<Option<Child>>,
}

fn server_is_ready() -> bool {
    TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], HARNESS_PORT)),
        Duration::from_millis(300),
    )
    .is_ok()
}

fn find_dsh() -> Option<PathBuf> {
    if let Ok(explicit) = env::var("DSH_BIN") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }

    let mut candidates = vec![
        PathBuf::from("/opt/homebrew/bin/dsh"),
        PathBuf::from("/usr/local/bin/dsh"),
        PathBuf::from("/usr/bin/dsh"),
    ];
    if cfg!(windows) {
        if let Some(app_data) = env::var_os("APPDATA") {
            let npm_dir = PathBuf::from(app_data).join("npm");
            candidates.extend([
                npm_dir.join("dsh.cmd"),
                npm_dir.join("dsh.exe"),
                npm_dir.join("dsh"),
            ]);
        }
    }
    if let Some(path) = env::var_os("PATH") {
        for dir in env::split_paths(&path) {
            candidates.push(dir.join("dsh"));
            if cfg!(windows) {
                candidates.push(dir.join("dsh.cmd"));
                candidates.push(dir.join("dsh.exe"));
            }
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn start_harness() -> io::Result<Option<Child>> {
    if server_is_ready() {
        return Ok(None);
    }

    let dsh = find_dsh().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "找不到 dsh。请先安装 @deepseek-ai/dsh，或设置 DSH_BIN。",
        )
    })?;

    let mut command = if cfg!(windows) {
        let mut command = Command::new("cmd.exe");
        command.arg("/C").arg(dsh);
        command
    } else {
        Command::new(dsh)
    };
    let child = command
        .arg("web")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(Some(child))
}

fn stop_owned_server(state: &ServerState) {
    if let Ok(mut child) = state.owned_child.lock() {
        if let Some(mut child) = child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn run() {
    let state = ServerState { owned_child: Mutex::new(None) };

    tauri::Builder::default()
        .manage(state)
        .setup(|app| {
            let handle = app.handle().clone();
            let server_state = app.state::<ServerState>().inner().owned_child.lock();
            match start_harness() {
                Ok(child) => {
                    if let Ok(mut slot) = server_state {
                        *slot = child;
                    }
                }
                Err(error) => {
                    eprintln!("DeepSeek Harness 启动失败: {error}");
                }
            }

            // The bootstrap HTML polls the port and redirects once dsh is ready.
            // Keeping the wait in the web page means the desktop window appears
            // immediately instead of blocking Tauri's startup thread.
            let _ = handle;
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                stop_owned_server(window.state::<ServerState>().inner());
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running DeepSeek Harness desktop");
}
