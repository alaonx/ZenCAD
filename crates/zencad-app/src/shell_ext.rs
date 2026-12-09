//! Windows 资源管理器右键菜单、「打开方式 (OpenWithProgids / Applications)」
//! 与 Windows 10/11 原生标题栏深浅色主题同步模块。
//! 纯原生 Win32 FFI（advapi32 / shell32 / user32 / dwmapi），写入 HKCU 免管理员权限、零额外依赖。

/// ZenCAD 支持的所有 13 种 2D/3D 工业文件扩展名与对应 ProgID / 描述。
pub const FILE_FORMAT_ENTRIES: &[(&str, &str, &str)] = &[
    (".zencad", "ZenCAD.zencad", "ZenCAD 2D/3D Project"),
    (".dwg", "ZenCAD.dwg", "CAD Drawing (DWG)"),
    (".dxf", "ZenCAD.dxf", "CAD Drawing (DXF)"),
    (".step", "ZenCAD.step", "STEP 3D CAD Model"),
    (".stp", "ZenCAD.stp", "STEP 3D CAD Model"),
    (".igs", "ZenCAD.igs", "IGES 3D CAD Model"),
    (".iges", "ZenCAD.iges", "IGES 3D CAD Model"),
    (".stl", "ZenCAD.stl", "STL 3D Mesh"),
    (".obj", "ZenCAD.obj", "OBJ 3D Mesh"),
    (".3mf", "ZenCAD.3mf", "3MF 3D Model"),
    (".glb", "ZenCAD.glb", "glTF Binary 3D Model"),
    (".gltf", "ZenCAD.gltf", "glTF 3D Model"),
    (".ply", "ZenCAD.ply", "PLY 3D Model"),
];

#[cfg(target_os = "windows")]
mod win_impl {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};

    use super::FILE_FORMAT_ENTRIES;

    type Hkey = isize;
    const HKEY_CURRENT_USER: Hkey = 0x8000_0001u32 as isize;
    const KEY_WRITE: u32 = 0x0002_0006;
    const REG_SZ: u32 = 1;
    const ERROR_SUCCESS: i32 = 0;
    const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
    const SHCNF_IDLIST: u32 = 0x0000;
    const MB_OK: u32 = 0x0000_0000;
    const MB_ICONINFORMATION: u32 = 0x0000_0040;
    const MB_ICONERROR: u32 = 0x0000_0010;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegCreateKeyExW(
            hkey: Hkey,
            lp_sub_key: *const u16,
            reserved: u32,
            lp_class: *const u16,
            dw_options: u32,
            sam_desired: u32,
            lp_security_attributes: *const core::ffi::c_void,
            phk_result: *mut Hkey,
            lpdw_disposition: *mut u32,
        ) -> i32;

        fn RegOpenKeyExW(
            hkey: Hkey,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut Hkey,
        ) -> i32;

        fn RegSetValueExW(
            hkey: Hkey,
            lp_value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;

        fn RegDeleteValueW(hkey: Hkey, lp_value_name: *const u16) -> i32;

        fn RegDeleteTreeW(hkey: Hkey, lp_sub_key: *const u16) -> i32;

        fn RegCloseKey(hkey: Hkey) -> i32;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHChangeNotify(
            w_event_id: i32,
            u_flags: u32,
            dw_item1: *const core::ffi::c_void,
            dw_item2: *const core::ffi::c_void,
        );
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(
            hwnd: isize,
            lp_text: *const u16,
            lp_caption: *const u16,
            u_type: u32,
        ) -> i32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn set_sz(subkey: &str, name: Option<&str>, value: &str) -> Result<(), String> {
        let sub_w = to_wide(subkey);
        let mut hkey: Hkey = 0;
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub_w.as_ptr(),
                0,
                null(),
                0,
                KEY_WRITE,
                null(),
                &mut hkey,
                null_mut(),
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(format!("创建注册表项失败 ({subkey}): 错误码 {rc}"));
        }

        let name_w = name.map(to_wide);
        let val_w = to_wide(value);
        let rc_set = unsafe {
            RegSetValueExW(
                hkey,
                name_w.as_ref().map_or(null(), |v| v.as_ptr()),
                0,
                REG_SZ,
                val_w.as_ptr() as *const u8,
                (val_w.len() * 2) as u32,
            )
        };
        unsafe { RegCloseKey(hkey) };
        if rc_set != ERROR_SUCCESS {
            return Err(format!("写入注册表值失败 ({subkey}): 错误码 {rc_set}"));
        }
        Ok(())
    }

    fn delete_value_ignore_missing(subkey: &str, value_name: &str) {
        let sub_w = to_wide(subkey);
        let mut hkey: Hkey = 0;
        let rc = unsafe {
            RegOpenKeyExW(HKEY_CURRENT_USER, sub_w.as_ptr(), 0, KEY_WRITE, &mut hkey)
        };
        if rc == ERROR_SUCCESS {
            let val_w = to_wide(value_name);
            unsafe {
                let _ = RegDeleteValueW(hkey, val_w.as_ptr());
                RegCloseKey(hkey);
            }
        }
    }

    fn delete_tree_ignore_missing(subkey: &str) {
        let sub_w = to_wide(subkey);
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, sub_w.as_ptr());
        }
    }

    fn notify_shell() {
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, null(), null());
        }
    }

    pub fn message_box(title: &str, msg: &str, is_error: bool) {
        let title_w = to_wide(title);
        let msg_w = to_wide(msg);
        let flags = MB_OK | if is_error { MB_ICONERROR } else { MB_ICONINFORMATION };
        unsafe {
            let _ = MessageBoxW(0, msg_w.as_ptr(), title_w.as_ptr(), flags);
        }
    }

    pub fn register() -> Result<String, String> {
        let exe_path =
            std::env::current_exe().map_err(|e| format!("无法获取当前程序路径: {e}"))?;
        let exe = exe_path
            .to_str()
            .ok_or_else(|| "当前程序路径包含不支持的字符".to_string())?;
        let icon_val = format!("\"{exe}\",0");
        let cmd_file = format!("\"{exe}\" \"%1\"");

        for &(ext, progid, desc) in FILE_FORMAT_ENTRIES {
            let prog_key = format!(r"Software\Classes\{progid}");
            set_sz(&prog_key, None, desc)?;
            set_sz(&prog_key, Some("FriendlyTypeName"), desc)?;
            set_sz(&format!(r"{prog_key}\DefaultIcon"), None, &icon_val)?;
            set_sz(&format!(r"{prog_key}\shell\open"), None, "用 ZenCAD 打开")?;
            set_sz(&format!(r"{prog_key}\shell\open"), Some("Icon"), &icon_val)?;
            set_sz(&format!(r"{prog_key}\shell\open\command"), None, &cmd_file)?;

            let owp_key = format!(r"Software\Classes\{ext}\OpenWithProgids");
            set_sz(&owp_key, Some(progid), "")?;

            let owl_key = format!(r"Software\Classes\{ext}\OpenWithList\zencad.exe");
            set_sz(&owl_key, None, "")?;

            let sfa_key = format!(r"Software\Classes\SystemFileAssociations\{ext}\shell\ZenCAD");
            set_sz(&sfa_key, None, "用 ZenCAD 打开")?;
            set_sz(&sfa_key, Some("Icon"), &icon_val)?;
            set_sz(&format!(r"{sfa_key}\command"), None, &cmd_file)?;
        }

        let app_key = r"Software\Classes\Applications\zencad.exe";
        set_sz(app_key, Some("FriendlyAppName"), "ZenCAD")?;
        set_sz(&format!(r"{app_key}\DefaultIcon"), None, &icon_val)?;
        set_sz(&format!(r"{app_key}\shell\open"), None, "用 ZenCAD 打开")?;
        set_sz(&format!(r"{app_key}\shell\open"), Some("Icon"), &icon_val)?;
        set_sz(&format!(r"{app_key}\shell\open\command"), None, &cmd_file)?;
        for &(ext, _, _) in FILE_FORMAT_ENTRIES {
            set_sz(&format!(r"{app_key}\SupportedTypes"), Some(ext), "")?;
        }

        notify_shell();
        Ok(exe.to_string())
    }

    pub fn unregister() -> Result<(), String> {
        for &(ext, progid, _) in FILE_FORMAT_ENTRIES {
            delete_value_ignore_missing(&format!(r"Software\Classes\{ext}\OpenWithProgids"), progid);
            delete_tree_ignore_missing(&format!(r"Software\Classes\{progid}"));
            delete_tree_ignore_missing(&format!(r"Software\Classes\{ext}\OpenWithList\zencad.exe"));
            delete_tree_ignore_missing(&format!(
                r"Software\Classes\SystemFileAssociations\{ext}\shell\ZenCAD"
            ));
        }
        delete_tree_ignore_missing(r"Software\Classes\Applications\zencad.exe");
        notify_shell();
        Ok(())
    }
}

/// 在当前用户注册表（HKCU）中注册 ZenCAD 右键菜单与「打开方式」集成。
pub fn register_context_menu() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        win_impl::register()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("仅支持在 Windows 系统上注册资源管理器右键菜单".to_string())
    }
}

/// 清理当前用户注册表（HKCU）中的 ZenCAD 右键菜单与「打开方式」集成。
pub fn unregister_context_menu() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        win_impl::unregister()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("仅支持在 Windows 系统上卸载右键菜单".to_string())
    }
}

/// 展示命令行操作反馈（Windows 使用原生 MessageBoxW，其余平台输出到终端）。
pub fn show_native_message_box(title: &str, msg: &str, is_error: bool) {
    #[cfg(target_os = "windows")]
    {
        win_impl::message_box(title, msg, is_error);
    }
    #[cfg(not(target_os = "windows"))]
    {
        if is_error {
            eprintln!("[{title}] {msg}");
        } else {
            println!("[{title}] {msg}");
        }
    }
}

/// 同步 Windows 10/11 原生标题栏深浅色模式（DWMWA_USE_IMMERSIVE_DARK_MODE），返回是否成功应用到至少一个可见窗口。
pub fn sync_native_titlebar_theme(dark: bool) -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        type Hwnd = isize;
        const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
        const DWMWA_USE_IMMERSIVE_DARK_MODE_OLD: u32 = 19;
        const SWP_NOMOVE: u32 = 0x0002;
        const SWP_NOSIZE: u32 = 0x0001;
        const SWP_NOZORDER: u32 = 0x0004;
        const SWP_FRAMECHANGED: u32 = 0x0020;

        #[link(name = "user32")]
        unsafe extern "system" {
            fn EnumWindows(
                lp_enum_func: unsafe extern "system" fn(Hwnd, isize) -> i32,
                l_param: isize,
            ) -> i32;
            fn GetWindowThreadProcessId(hwnd: Hwnd, lpdw_process_id: *mut u32) -> u32;
            fn IsWindowVisible(hwnd: Hwnd) -> i32;
            fn SetWindowPos(
                hwnd: Hwnd,
                hwnd_insert_after: Hwnd,
                x: i32,
                y: i32,
                cx: i32,
                cy: i32,
                u_flags: u32,
            ) -> i32;
        }

        #[link(name = "dwmapi")]
        unsafe extern "system" {
            fn DwmSetWindowAttribute(
                hwnd: Hwnd,
                dw_attribute: u32,
                pv_attribute: *const core::ffi::c_void,
                cb_attribute: u32,
            ) -> i32;
        }

        static APPLIED: AtomicBool = AtomicBool::new(false);
        APPLIED.store(false, Ordering::SeqCst);

        unsafe extern "system" fn enum_cb(hwnd: Hwnd, l_param: isize) -> i32 {
            let mut pid: u32 = 0;
            unsafe {
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid == std::process::id() && IsWindowVisible(hwnd) != 0 {
                    let val: i32 = if l_param != 0 { 1 } else { 0 };
                    let ptr = &val as *const i32 as *const core::ffi::c_void;
                    let hr = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, ptr, 4);
                    if hr != 0 {
                        let _ = DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_USE_IMMERSIVE_DARK_MODE_OLD,
                            ptr,
                            4,
                        );
                    }
                    let _ = SetWindowPos(
                        hwnd,
                        0,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                    );
                    APPLIED.store(true, Ordering::SeqCst);
                }
            }
            1
        }

        unsafe {
            EnumWindows(enum_cb, if dark { 1 } else { 0 });
        }
        APPLIED.load(Ordering::SeqCst)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = dark;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn test_file_format_entries_complete_and_unique() {
        assert_eq!(FILE_FORMAT_ENTRIES.len(), 13);
        let mut exts = HashSet::new();
        let mut progids = HashSet::new();
        for &(ext, progid, desc) in FILE_FORMAT_ENTRIES {
            assert!(ext.starts_with('.'), "扩展名应以点开头: {ext}");
            let expected_progid = format!("ZenCAD.{}", &ext[1..]);
            assert_eq!(progid, expected_progid);
            assert!(!desc.is_empty());
            assert!(exts.insert(ext), "重复扩展名: {ext}");
            assert!(progids.insert(progid), "重复 ProgID: {progid}");
        }
        for required in [
            ".zencad", ".dwg", ".dxf", ".step", ".stp", ".igs", ".iges", ".stl", ".obj", ".3mf",
            ".glb", ".gltf", ".ply",
        ] {
            assert!(exts.contains(required), "缺少必需格式: {required}");
        }
    }
}
