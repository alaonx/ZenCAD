use std::path::{Path, PathBuf};

use cad_core::DrawingUnits;
use serde::{Deserialize, Serialize};

/// 持久化用户偏好（保存在系统应用配置目录 settings.json）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub dark_theme: bool,
    pub display_unit: String,
    pub shx_dirs: Vec<PathBuf>,
    pub prefer_builtin_shx: bool,
    pub recent_files: Vec<PathBuf>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            dark_theme: true,
            display_unit: "mm".to_string(),
            shx_dirs: Vec::new(),
            prefer_builtin_shx: false,
            recent_files: Vec::new(),
        }
    }
}

impl AppSettings {
    pub fn unit_enum(&self) -> DrawingUnits {
        match self.display_unit.as_str() {
            "cm" => DrawingUnits::Centimeters,
            "m" => DrawingUnits::Meters,
            "in" => DrawingUnits::Inches,
            _ => DrawingUnits::Millimeters,
        }
    }

    pub fn set_unit(&mut self, u: DrawingUnits) {
        self.display_unit = u.suffix().to_string();
    }

    pub fn push_recent(&mut self, path: &Path) {
        let p = path.to_path_buf();
        self.recent_files.retain(|x| x != &p);
        self.recent_files.insert(0, p);
        self.recent_files.truncate(12);
    }

    pub fn load() -> Self {
        let Some(path) = settings_file_path() else {
            return Self::default();
        };
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = settings_file_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }
}

/// 单张画板的快照状态（只存隐藏图层名，文件极小且跨改图稳健）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardSnapshot {
    pub path: PathBuf,
    pub canvas_center: [f64; 2],
    pub user_scale: f64,
    pub active_space: usize,
    pub hidden_layers: Vec<String>,
}

/// 整个无限画布工作台快照 (.zencad)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceSnapshot {
    pub version: u32,
    pub camera_center: [f64; 2],
    pub camera_zoom: f64,
    pub dark_theme: bool,
    pub monochrome_preview: bool,
    pub display_unit: String,
    pub boards: Vec<BoardSnapshot>,
}

impl WorkspaceSnapshot {
    pub fn save_to_file(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }

    pub fn load_from_file(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }
}

pub fn app_data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("zencad"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|p| {
                p.join("Library")
                    .join("Application Support")
                    .join("zencad")
            })
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|p| p.join(".config").join("zencad"))
    }
}

fn settings_file_path() -> Option<PathBuf> {
    app_data_dir().map(|d| d.join("settings.json"))
}
