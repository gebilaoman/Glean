//! 版本与系统信息，供设置页的「关于/检查更新」使用。更新下载安装走前端的
//! `@tauri-apps/plugin-updater`，这里只提供展示信息。

use serde::{Deserialize, Serialize};

const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[tauri::command]
pub fn get_app_version() -> String {
    CURRENT_VERSION.to_string()
}

#[tauri::command]
pub fn get_system_info() -> SystemInfo {
    SystemInfo {
        build_type: if cfg!(debug_assertions) {
            "Debug"
        } else {
            "Release"
        }
        .to_string(),
        platform: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        os_version: os_version(),
    }
}

fn os_version() -> String {
    #[cfg(target_os = "macos")]
    {
        use std::process::Command;
        if let Ok(out) = Command::new("sw_vers").arg("-productVersion").output()
            && let Ok(v) = String::from_utf8(out.stdout)
        {
            return format!("macOS {}", v.trim());
        }
        "macOS".to_string()
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::env::consts::OS.to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemInfo {
    pub build_type: String,
    pub platform: String,
    pub arch: String,
    pub os_version: String,
}

/// 更新装好后重启应用。
///
/// 打包版交给 `open` 拉起，不用 `AppHandle::restart`：后者把新进程当子进程启动，
/// macOS 可能把辅助功能权限算到已经退出的旧进程头上。`-n` 是必须的，
/// 不然 `open` 只会激活还没退出的自己。
#[tauri::command]
pub fn restart_app(app: tauri::AppHandle) {
    use tauri::Manager;
    app.state::<crate::state::AppState>().stop_speech();
    #[cfg(target_os = "macos")]
    if let Some(bundle) = std::env::current_exe().ok().as_deref().and_then(bundle_of) {
        let opened = std::process::Command::new("/usr/bin/open").arg("-n").arg(bundle).status();
        if opened.is_ok_and(|s| s.success()) {
            app.exit(0);
            return;
        }
        crate::diag::log("用 open 重启失败，改用直接重启");
    }
    app.restart();
}

/// 可执行文件所在的 `.app`。裸二进制（调试版）返回 None。
#[cfg(target_os = "macos")]
fn bundle_of(exe: &std::path::Path) -> Option<&std::path::Path> {
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"))
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::bundle_of;
    use std::path::Path;

    #[test]
    fn finds_the_bundle_to_reopen() {
        assert_eq!(
            bundle_of(Path::new("/Applications/Glean.app/Contents/MacOS/glean-gui")),
            Some(Path::new("/Applications/Glean.app"))
        );
        assert_eq!(bundle_of(Path::new("/x/target/debug/glean-gui")), None);
    }
}
