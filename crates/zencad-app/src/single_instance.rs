//! 单实例守护与文件路径 IPC 合并转发模块（纯 std + serde_json，零额外依赖）。
//! 当已有 ZenCAD 主实例运行时，从资源管理器右键或双击打开的新文件会通过本机 loopback TCP
//! 转发至主实例并自动前置聚焦，同时通过轻量启动锁化解多选文件并发拉起的竞态。

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eframe::egui;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InstanceInfo {
    port: u16,
    token: String,
    pid: u32,
}

/// 主实例生命周期守卫：持有 IPC 路径接收通道，在进程正常退出时自动清理 instance.json。
pub struct SingleInstanceGuard {
    pub rx: Receiver<Vec<PathBuf>>,
    ctx_slot: Arc<Mutex<Option<egui::Context>>>,
    info_path: Option<PathBuf>,
    token: String,
}

impl SingleInstanceGuard {
    /// 绑定 UI 上下文，使后续右键/双击转发进来的文件立即唤醒窗口并触发重绘。
    pub fn attach_egui_context(&self, ctx: egui::Context) {
        if let Ok(mut guard) = self.ctx_slot.lock() {
            *guard = Some(ctx);
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if let Some(ref p) = self.info_path {
            if let Ok(text) = fs::read_to_string(p) {
                if let Ok(info) = serde_json::from_str::<InstanceInfo>(&text) {
                    if info.token == self.token {
                        let _ = fs::remove_file(p);
                    }
                }
            }
        }
    }
}

pub enum InstanceOutcome {
    /// 本进程为主实例，继续创建窗口并持有守卫。
    Primary(SingleInstanceGuard),
    /// 已有主实例运行，且已成功将待打开路径转发过去；当前进程应直接静默退出。
    ForwardedToExisting,
}

/// ZenCAD 本地运行时数据目录（Windows: %LOCALAPPDATA%\ZenCAD；其余平台: $HOME/.config/zencad）。
pub fn app_data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)
            .map(|p| p.join("ZenCAD"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|p| p.join(".config").join("zencad"))
    }
}

/// 在创建窗口前检查是否已有运行中的主实例；若同时拉起多个进程，通过轻量启动锁协调为单一主窗口。
pub fn acquire_or_forward(initial_paths: &[PathBuf]) -> InstanceOutcome {
    let Some(dir) = app_data_dir() else {
        return InstanceOutcome::Primary(dummy_guard());
    };
    let _ = fs::create_dir_all(&dir);
    let info_path = dir.join("instance.json");
    let lock_path = dir.join("startup.lock");
    let abs_paths = absolutize_paths(initial_paths);

    // 1. 快速路径：如果已有存活主实例，直接转发路径并迅速退出
    if try_forward_to_info(&info_path, &abs_paths) {
        return InstanceOutcome::ForwardedToExisting;
    }

    // 2. 抢占轻量启动锁（处理多选文件同时右键拉起多个进程的并发竞态）
    let mut acquired_lock = false;
    for attempt in 0..16 {
        match OpenOptions::new().write(true).create_new(true).open(&lock_path) {
            Ok(mut f) => {
                let _ = writeln!(f, "{}", std::process::id());
                acquired_lock = true;
                break;
            }
            Err(_) => {
                if is_file_older_than(&lock_path, Duration::from_secs(5)) {
                    let _ = fs::remove_file(&lock_path);
                    continue;
                }
                std::thread::sleep(Duration::from_millis(60));
                if try_forward_to_info(&info_path, &abs_paths) {
                    return InstanceOutcome::ForwardedToExisting;
                }
                if attempt == 15 {
                    let _ = fs::remove_file(&lock_path);
                }
            }
        }
    }

    // 拿到锁后再做一次双检，确保前一个进程没有刚刚写好 instance.json
    if try_forward_to_info(&info_path, &abs_paths) {
        if acquired_lock {
            let _ = fs::remove_file(&lock_path);
        }
        return InstanceOutcome::ForwardedToExisting;
    }

    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(_) => {
            if acquired_lock {
                let _ = fs::remove_file(&lock_path);
            }
            return InstanceOutcome::Primary(dummy_guard());
        }
    };
    let port = match listener.local_addr() {
        Ok(a) => a.port(),
        Err(_) => {
            if acquired_lock {
                let _ = fs::remove_file(&lock_path);
            }
            return InstanceOutcome::Primary(dummy_guard());
        }
    };

    let token = generate_token();
    let info = InstanceInfo {
        port,
        token: token.clone(),
        pid: std::process::id(),
    };
    if let Ok(json) = serde_json::to_string(&info) {
        let tmp = dir.join(format!("instance.{}.tmp", std::process::id()));
        if fs::write(&tmp, &json).is_ok() && fs::rename(&tmp, &info_path).is_err() {
            let _ = fs::write(&info_path, &json);
            let _ = fs::remove_file(&tmp);
        }
    }
    if acquired_lock {
        let _ = fs::remove_file(&lock_path);
    }

    let (tx, rx) = mpsc::channel::<Vec<PathBuf>>();
    let ctx_slot: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
    let ctx_clone = Arc::clone(&ctx_slot);
    let expected_token = token.clone();

    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
            let mut reader = BufReader::new(&stream);
            let mut first_line = String::new();
            if reader.read_line(&mut first_line).is_err() {
                continue;
            }
            if first_line.trim() != expected_token {
                continue;
            }
            let mut paths = Vec::new();
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    break;
                }
                paths.push(PathBuf::from(trimmed));
            }
            let mut writer = &stream;
            let _ = writer.write_all(b"OK\n");
            let _ = writer.flush();

            let _ = tx.send(paths);
            if let Ok(guard) = ctx_clone.lock() {
                if let Some(ref ctx) = *guard {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx.request_repaint();
                }
            }
        }
    });

    InstanceOutcome::Primary(SingleInstanceGuard {
        rx,
        ctx_slot,
        info_path: Some(info_path),
        token,
    })
}

fn try_forward_to_info(info_path: &Path, paths: &[PathBuf]) -> bool {
    let Ok(text) = fs::read_to_string(info_path) else {
        return false;
    };
    let Ok(info) = serde_json::from_str::<InstanceInfo>(&text) else {
        return false;
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], info.port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(160)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));

    let mut payload = String::new();
    payload.push_str(&info.token);
    payload.push('\n');
    for p in paths {
        if let Some(s) = p.to_str() {
            let clean = s.replace(['\r', '\n'], "");
            if !clean.is_empty() {
                payload.push_str(&clean);
                payload.push('\n');
            }
        }
    }
    payload.push('\n');

    if stream.write_all(payload.as_bytes()).is_err() || stream.flush().is_err() {
        return false;
    }
    let mut reader = BufReader::new(&stream);
    let mut ack = String::new();
    reader.read_line(&mut ack).is_ok() && ack.trim() == "OK"
}

fn absolutize_paths(paths: &[PathBuf]) -> Vec<PathBuf> {
    let cwd = std::env::current_dir().ok();
    paths
        .iter()
        .map(|p| {
            if p.is_absolute() {
                p.clone()
            } else if let Some(ref base) = cwd {
                base.join(p)
            } else {
                p.clone()
            }
        })
        .collect()
}

fn is_file_older_than(path: &Path, max_age: Duration) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age > max_age)
}

fn generate_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("zencad-{:x}-{:x}", std::process::id(), nanos)
}

fn dummy_guard() -> SingleInstanceGuard {
    let (_tx, rx) = mpsc::channel();
    SingleInstanceGuard {
        rx,
        ctx_slot: Arc::new(Mutex::new(None)),
        info_path: None,
        token: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_single_instance_forward_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let token = "zencad-test-token-42".to_string();

        let tmp_dir = std::env::temp_dir().join(format!("zencad_ipc_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp_dir);
        let info_path = tmp_dir.join("instance.json");
        let info = InstanceInfo {
            port,
            token: token.clone(),
            pid: std::process::id(),
        };
        fs::write(&info_path, serde_json::to_string(&info).unwrap()).unwrap();

        let (tx, rx) = mpsc::channel::<Vec<PathBuf>>();
        let t_token = token.clone();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&stream);
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            assert_eq!(first.trim(), t_token);
            let mut got = Vec::new();
            for line in reader.lines().map_while(Result::ok) {
                let s = line.trim();
                if s.is_empty() {
                    break;
                }
                got.push(PathBuf::from(s));
            }
            let mut w = &stream;
            w.write_all(b"OK\n").unwrap();
            w.flush().unwrap();
            tx.send(got).unwrap();
        });

        let sample = vec![
            PathBuf::from(r"C:\test\法兰工程.zencad"),
            PathBuf::from(r"C:\test\part.step"),
        ];
        assert!(try_forward_to_info(&info_path, &sample));
        let received = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(received, sample);
        server.join().unwrap();
        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
