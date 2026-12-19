//! Shared installer logic for the RCL toolchain, used by both the console
//! `setup.exe` and the Win32 GUI installer.
//!
//! Registry access uses native Win32 APIs (no PowerShell subprocess), so the
//! GUI front-end works even in restricted/headless process contexts.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

include!(concat!(env!("OUT_DIR"), "/payload.rs"));

pub const VERSION: &str = "0.00.00001";
pub const PRODUCT: &str = "DevCarson88888 (R) C/C++ Optimizing Compiler 0.00.00001";
pub const UNINSTALL_KEY: &str = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\RCL";
pub const START_MENU_SUB: &str = r"Microsoft\Windows\Start Menu\Programs\RCL";

// ---------- native registry ----------

type HKEY = isize;
const HKEY_CURRENT_USER: HKEY = 0x8000_0001_usize as isize;
const KEY_READ: u32 = 0x2_0019;
const KEY_WRITE: u32 = 0x2_0006;
const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;
const REG_DWORD: u32 = 4;

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(
        key: HKEY,
        sub: *const u16,
        options: u32,
        access: u32,
        out: *mut HKEY,
    ) -> i32;
    fn RegCreateKeyExW(
        key: HKEY,
        sub: *const u16,
        reserved: u32,
        class: *const u16,
        options: u32,
        access: u32,
        security: *mut std::ffi::c_void,
        out: *mut HKEY,
        disposition: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: HKEY) -> i32;
    fn RegQueryValueExW(
        key: HKEY,
        name: *const u16,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        len: *mut u32,
    ) -> i32;
    fn RegSetValueExW(
        key: HKEY,
        name: *const u16,
        reserved: u32,
        kind: u32,
        data: *const u8,
        len: u32,
    ) -> i32;
    fn RegDeleteTreeW(key: HKEY, sub: *const u16) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn open_key(sub: &str, write: bool) -> Option<HKEY> {
    let sub = wide(sub);
    let mut key = 0isize;
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            0,
            if write { KEY_READ | KEY_WRITE } else { KEY_READ },
            &mut key,
        )
    };
    if rc == 0 { Some(key) } else { None }
}

fn create_key(sub: &str) -> Option<HKEY> {
    let sub = wide(sub);
    let mut key = 0isize;
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            0,
            std::ptr::null(),
            0,
            KEY_READ | KEY_WRITE,
            std::ptr::null_mut(),
            &mut key,
            std::ptr::null_mut(),
        )
    };
    if rc == 0 { Some(key) } else { None }
}

fn query_string(key: HKEY, name: &str) -> Option<String> {
    let name = wide(name);
    let mut len = 0u32;
    let rc = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut len,
        )
    };
    if rc != 0 || len == 0 {
        return None;
    }
    let mut buf = vec![0u8; len as usize + 2];
    let mut used = len;
    let rc = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            &mut used,
        )
    };
    if rc != 0 {
        return None;
    }
    let words: Vec<u16> = buf[..used as usize]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some(String::from_utf16_lossy(&words).trim_end_matches('\0').to_string())
}

fn set_string(key: HKEY, name: &str, value: &str, expand: bool) -> bool {
    let name = wide(name);
    let value = wide(value);
    let bytes: Vec<u8> = value.iter().flat_map(|w| w.to_le_bytes()).collect();
    unsafe {
        RegSetValueExW(
            key,
            name.as_ptr(),
            0,
            if expand { REG_EXPAND_SZ } else { REG_SZ },
            bytes.as_ptr(),
            bytes.len() as u32,
        ) == 0
    }
}

fn set_dword(key: HKEY, name: &str, value: u32) -> bool {
    let name = wide(name);
    let bytes = value.to_le_bytes();
    unsafe {
        RegSetValueExW(key, name.as_ptr(), 0, REG_DWORD, bytes.as_ptr(), 4) == 0
    }
}

fn uninstall_subkey() -> &'static str {
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\RCL"
}

pub fn current_user_path() -> String {
    open_key("Environment", false)
        .and_then(|k| {
            let value = query_string(k, "Path");
            unsafe { RegCloseKey(k) };
            value
        })
        .unwrap_or_default()
}

pub fn write_user_path(value: &str) -> Result<(), String> {
    let key = open_key("Environment", true).ok_or("无法打开 HKCU\\Environment")?;
    let ok = set_string(key, "Path", value, true);
    unsafe { RegCloseKey(key) };
    if ok {
        Ok(())
    } else {
        Err("写入用户 PATH 失败".to_string())
    }
}

pub fn set_rcl_home_value(dir: &Path) -> bool {
    let Some(key) = open_key("Environment", true) else {
        return false;
    };
    let ok = set_string(key, "RCL_HOME", &dir.to_string_lossy(), false);
    unsafe { RegCloseKey(key) };
    ok
}

pub fn clear_rcl_home_value(expected: &Path) {
    let Some(key) = open_key("Environment", true) else {
        return;
    };
    let current = query_string(key, "RCL_HOME").unwrap_or_default();
    // Only clear when it belongs to the copy being removed. Uninstalling a
    // portable scratch copy must not break a real installation.
    if current.trim().eq_ignore_ascii_case(&expected.to_string_lossy()) {
        let name = wide("RCL_HOME");
        unsafe {
            RegSetValueExW(key, name.as_ptr(), 0, REG_SZ, std::ptr::null(), 0);
        }
    }
    unsafe { RegCloseKey(key) };
}

pub fn installed_dir() -> Option<PathBuf> {
    let key = open_key(uninstall_subkey(), false)?;
    let value = query_string(key, "InstallLocation");
    unsafe { RegCloseKey(key) };
    value.filter(|s| !s.is_empty()).map(PathBuf::from)
}

pub fn default_install_dir() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            env::var_os("USERPROFILE")
                .map(|p| PathBuf::from(p).join("AppData").join("Local"))
                .unwrap_or_else(|| PathBuf::from(r"C:\"))
        })
        .join("Programs")
        .join("RCL")
}

pub fn confirm(prompt: &str, default_yes: bool) -> Result<bool, String> {
    print!("{prompt}");
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    io::stdin().read_line(&mut line).map_err(|e| e.to_string())?;
    let answer = line.trim();
    if answer.is_empty() {
        return Ok(default_yes);
    }
    Ok(answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes"))
}

pub fn start_menu_dir() -> PathBuf {
    env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\"))
        .join(START_MENU_SUB)
}

pub fn rclvars_bat(dir: &Path) -> String {
    let d = dir.to_string_lossy();
    format!(
        r#"@echo off
rem ---------------------------------------------------------------
rem  rclvars.bat - RCL x64 developer environment (vcvarsall-style)
rem  Usage: rclvars.bat [x64]
rem ---------------------------------------------------------------
set "RCL_HOME={d}"
set "INCLUDE={d}\include;%INCLUDE%"
set "PATH={d};%PATH%"
if /I "%~1"=="" goto :ok
if /I "%~1"=="x64" goto :ok
if /I "%~1"=="x86" echo [rclvars] RCL is x64-only; treating x86 as x64.
:ok
echo [rclvars] RCL_HOME=%RCL_HOME%
echo [rclvars] rcl.exe ready (x64).
"#
    )
}

/// Git Bash rewrites `/help`, `/quiet`, `/portable` into absolute paths such as
/// `.../PortableGit/help`. Refuse those instead of silently installing there.
pub fn guard_gitbash_path(dir: &Path) -> Result<(), String> {
    let lower = dir.to_string_lossy().to_lowercase();
    let leaf = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if lower.contains("portablegit")
        || matches!(
            leaf.as_str(),
            "help" | "quiet" | "portable" | "noenv" | "install" | "uninstall"
        )
    {
        return Err(format!(
            "检测到 Git Bash 路径改写（{}）。请在 PowerShell / cmd 中运行安装程序，或使用短横线参数。",
            dir.display()
        ));
    }
    Ok(())
}

pub fn install(dir: &Path, portable: bool, quiet: bool) -> Result<(), String> {
    guard_gitbash_path(dir)?;
    println!("[rcl-setup] {PRODUCT} v{VERSION}");
    println!("[rcl-setup] 安装目录: {}", dir.display());
    if !quiet && !confirm("确认安装？[Y/n]: ", true)? {
        println!("[rcl-setup] 已取消。");
        return Ok(());
    }

    fs::create_dir_all(dir).map_err(|e| format!("创建目录失败: {e}"))?;
    for (path, data) in PAYLOAD {
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建 {} 失败: {e}", parent.display()))?;
        }
        fs::write(&target, data).map_err(|e| format!("写入 {} 失败: {e}", target.display()))?;
    }
    println!("[rcl-setup] 已写入 {} 个文件", PAYLOAD.len());

    let me = env::current_exe().map_err(|e| format!("读取安装程序路径失败: {e}"))?;
    let setup_dst = dir.join("setup.exe");
    if me != setup_dst {
        fs::copy(&me, &setup_dst).map_err(|e| format!("复制 setup.exe 失败: {e}"))?;
    }
    fs::write(dir.join("rclvars.bat"), rclvars_bat(dir).as_bytes())
        .map_err(|e| format!("写入 rclvars.bat 失败: {e}"))?;

    if portable {
        println!("[rcl-setup] 便携模式：跳过 PATH / 注册表 / 开始菜单。");
    } else {
        add_to_path(dir)?;
        if !set_rcl_home_value(dir) {
            return Err("设置 RCL_HOME 失败".to_string());
        }
        add_uninstall_entry(dir)?;
        add_start_menu(dir)?;
    }

    println!("[rcl-setup] 完成。新开终端即可运行 rcl。");
    println!(
        "[rcl-setup] 在当前终端初始化环境: \"{}\" x64",
        dir.join("rclvars.bat").display()
    );
    Ok(())
}

pub fn add_to_path(dir: &Path) -> Result<(), String> {
    let d = dir.to_string_lossy().to_string();
    let existing = current_user_path();
    if existing.trim().is_empty() {
        return Err("无法读取当前用户 PATH，已中止以免覆盖现有环境变量".to_string());
    }
    let mut parts: Vec<String> = existing
        .split(';')
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .collect();
    if parts.iter().any(|s| s.trim().eq_ignore_ascii_case(&d)) {
        println!("[rcl-setup] 用户 PATH 已包含安装目录。");
        return Ok(());
    }
    parts.push(d);
    write_user_path(&parts.join(";"))?;
    println!("[rcl-setup] 已添加到用户 PATH。");
    Ok(())
}

pub fn add_uninstall_entry(dir: &Path) -> Result<(), String> {
    let key = create_key(uninstall_subkey()).ok_or("创建卸载注册表项失败")?;
    let d = dir.to_string_lossy().to_string();
    let uninstall = format!("\"{}\" /uninstall \"{}\"", dir.join("setup.exe").display(), d);
    let ok = set_string(key, "DisplayName", PRODUCT, false)
        && set_string(key, "DisplayVersion", VERSION, false)
        && set_string(key, "Publisher", "DevCarson88888", false)
        && set_string(key, "InstallLocation", &d, false)
        && set_string(key, "UninstallString", &uninstall, false)
        && set_dword(key, "NoModify", 1)
        && set_dword(key, "NoRepair", 1);
    unsafe { RegCloseKey(key) };
    if ok {
        println!("[rcl-setup] 已注册卸载信息（设置 → 应用 → 安装的应用）。");
        Ok(())
    } else {
        Err("写入卸载注册表项失败".to_string())
    }
}

pub fn add_start_menu(dir: &Path) -> Result<(), String> {
    let sm = start_menu_dir();
    fs::create_dir_all(&sm).map_err(|e| format!("创建开始菜单目录失败: {e}"))?;
    // A .bat entry avoids COM/WScript subprocess dependency and works in any
    // process context, while still showing as a Start Menu item.
    let bat = sm.join("RCL Developer Command Prompt.bat");
    let content = format!(
        "@echo off\r\ncmd /k \"{}\" x64\r\n",
        dir.join("rclvars.bat").display()
    );
    fs::write(&bat, content).map_err(|e| format!("写入开始菜单项失败: {e}"))?;
    println!("[rcl-setup] 已创建开始菜单项: {}", bat.display());
    Ok(())
}

pub fn remove_from_path(dir: &Path) -> Result<(), String> {
    let d = dir.to_string_lossy().to_string();
    let existing = current_user_path();
    if existing.trim().is_empty() {
        return Err("无法读取当前用户 PATH，已中止以免覆盖现有环境变量".to_string());
    }
    let parts: Vec<String> = existing
        .split(';')
        .filter(|s| !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case(&d))
        .map(|s| s.to_string())
        .collect();
    write_user_path(&parts.join(";"))
}

pub fn schedule_dir_removal(dir: &Path) {
    // The installer may itself live inside dir; delete after this process exits.
    // Use a self-relaunching batch rather than a PowerShell subprocess.
    let bat = env::temp_dir().join("rcl-uninstall-cleanup.bat");
    let content = format!(
        "@echo off\r\nping -n 3 127.0.0.1 >nul\r\nrmdir /S /Q \"{}\" >nul 2>&1\r\ndel \"%~f0\" >nul 2>&1\r\n",
        dir.to_string_lossy()
    );
    let _ = fs::write(&bat, content);
    let _ = std::process::Command::new("cmd")
        .args(["/C", &bat.to_string_lossy()])
        .spawn();
}

pub fn uninstall(dir: &Path, quiet: bool) -> Result<(), String> {
    guard_gitbash_path(dir)?;
    println!("[rcl-setup] 卸载目录: {}", dir.display());
    if !quiet && !confirm("确认卸载？[y/N]: ", false)? {
        println!("[rcl-setup] 已取消。");
        return Ok(());
    }
    if !dir.exists() {
        println!("[rcl-setup] 目录不存在，仅清理环境注册信息。");
    }
    remove_from_path(dir)?;
    clear_rcl_home_value(dir);
    let sub = wide(uninstall_subkey());
    unsafe {
        RegDeleteTreeW(HKEY_CURRENT_USER, sub.as_ptr());
    }
    let sm = start_menu_dir();
    if sm.exists() {
        let _ = fs::remove_dir_all(&sm);
    }
    if dir.exists() {
        // Direct removal works unless the installer itself lives inside dir.
        if fs::remove_dir_all(dir).is_err() {
            schedule_dir_removal(dir);
        }
    }
    println!("[rcl-setup] 已卸载。重新打开终端使 PATH 生效。");
    Ok(())
}
