//! Self-contained, dependency-free installer for the RCL C/C++ toolchain.
//!
//! Mirrors the MSVC developer experience: installs the compiler + headers to a
//! directory, adds it to the user PATH, writes RCL_HOME, registers an Add or
//! Remove Programs entry, and creates a "Developer Command Prompt" shortcut
//! that runs rclvars.bat (the vcvarsall.bat equivalent).

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

include!(concat!(env!("OUT_DIR"), "/payload.rs"));

const VERSION: &str = "0.00.00001";
const PRODUCT: &str = "DevCarson88888 (R) C/C++ Optimizing Compiler 0.00.00001";
const UNINSTALL_KEY: &str = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\RCL";
const START_MENU_SUB: &str = r"Microsoft\Windows\Start Menu\Programs\RCL";

#[derive(Default)]
struct Opts {
    install: Option<PathBuf>,
    uninstall: Option<PathBuf>,
    quiet: bool,
    portable: bool,
    help: bool,
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("[rcl-setup] 错误: {e}");
        std::process::exit(1);
    }
}

fn real_main() -> Result<(), String> {
    let opts = parse_args()?;
    if opts.help {
        print_help();
        return Ok(());
    }
    if let Some(dir) = opts.uninstall {
        let dir = if dir.as_os_str().is_empty() {
            installed_dir().ok_or("未找到安装记录，请指定目录: /uninstall <目录>")?
        } else {
            dir
        };
        return uninstall(&dir, opts.quiet);
    }
    let dir = opts.install.unwrap_or_else(default_install_dir);
    install(&dir, opts.portable, opts.quiet)
}

fn parse_args() -> Result<Opts, String> {
    let mut o = Opts::default();
    let mut it = env::args().skip(1);
    while let Some(a) = it.next() {
        let u = a.to_ascii_uppercase();
        match u.as_str() {
            "-?" | "/?" | "/HELP" | "-HELP" | "--HELP" => o.help = true,
            "/Q" | "-Q" | "/QUIET" | "-QUIET" | "--QUIET" => o.quiet = true,
            "/PORTABLE" | "-PORTABLE" | "--PORTABLE" | "/NOENV" | "-NOENV" => o.portable = true,
            "/INSTALL" | "-INSTALL" | "--INSTALL" | "-I" => {
                o.install = Some(PathBuf::from(it.next().ok_or("/INSTALL 缺少目录")?));
            }
            "/UNINSTALL" | "-UNINSTALL" | "--UNINSTALL" | "-U" => {
                let p = it.next();
                o.uninstall = Some(match p {
                    Some(ref s) if !s.starts_with('/') && !s.starts_with('-') => PathBuf::from(s),
                    _ => PathBuf::new(),
                });
            }
            _ if u.starts_with("/INSTALL:") || u.starts_with("-INSTALL:") => {
                o.install = Some(PathBuf::from(&a[9..]));
            }
            _ if u.starts_with("/UNINSTALL:") || u.starts_with("-UNINSTALL:") => {
                o.uninstall = Some(PathBuf::from(&a[11..]));
            }
            _ if a.starts_with('/') || a.starts_with('-') => {
                return Err(format!("未知选项: {a}"));
            }
            _ => o.install = Some(PathBuf::from(a)),
        }
    }
    Ok(o)
}

fn print_help() {
    println!("{PRODUCT} v{VERSION}");
    println!();
    println!("用法:");
    println!("  setup.exe [/install <目录>] [/quiet] [/portable]");
    println!("  setup.exe /uninstall [<目录>] [/quiet]");
    println!();
    println!("选项:");
    println!("  /install <目录>   安装到指定目录（默认 %LOCALAPPDATA%\\Programs\\RCL）");
    println!("  /uninstall [目录] 卸载；不带目录时从注册表查找安装位置");
    println!("  /quiet            不询问确认");
    println!("  /portable         只解压文件，不改 PATH / 注册表 / 快捷方式");
    println!("  /help             显示帮助");
    println!();
    println!("安装后:");
    println!("  新开终端即可运行 rcl；或运行 rclvars.bat x64 初始化当前终端。");
    println!("  开始菜单 → RCL Developer Command Prompt 可直接打开开发环境。");
}

fn default_install_dir() -> PathBuf {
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

fn confirm(prompt: &str, default_yes: bool) -> Result<bool, String> {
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

// ---------- PowerShell helpers ----------

fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn ps(script: &str) -> Option<String> {
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn ps_run(script: &str) -> Result<(), String> {
    if ps(script).is_some() {
        Ok(())
    } else {
        Err(format!("PowerShell 命令失败: {script}"))
    }
}

fn current_user_path() -> String {
    ps("(Get-ItemProperty -Path 'HKCU:\\Environment').Path")
        .unwrap_or_default()
}

fn write_user_path(value: &str) -> Result<(), String> {
    ps_run(&format!(
        "[Environment]::SetEnvironmentVariable('Path', {}, 'User')",
        q(value)
    ))
}

fn installed_dir() -> Option<PathBuf> {
    let script = format!(
        "(Get-ItemProperty -Path {} -Name InstallLocation -ErrorAction SilentlyContinue).InstallLocation",
        q(UNINSTALL_KEY)
    );
    ps(&script).filter(|s| !s.is_empty()).map(PathBuf::from)
}

fn start_menu_dir() -> PathBuf {
    env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\"))
        .join(START_MENU_SUB)
}

// ---------- install ----------

fn rclvars_bat(dir: &Path) -> String {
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
fn guard_gitbash_path(dir: &Path) -> Result<(), String> {
    let lower = dir.to_string_lossy().to_lowercase();
    let leaf = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if lower.contains("portablegit")
        || matches!(leaf.as_str(), "help" | "quiet" | "portable" | "noenv" | "install" | "uninstall")
    {
        return Err(format!(
            "检测到 Git Bash 路径改写（{}）。请在 PowerShell / cmd 中运行 setup.exe，或使用 -install / -quiet 短横线形式。",
            dir.display()
        ));
    }
    Ok(())
}

fn install(dir: &Path, portable: bool, quiet: bool) -> Result<(), String> {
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

    // Keep a copy of the installer in place so Uninstall String can call it.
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
        set_rcl_home(dir)?;
        add_uninstall_entry(dir)?;
        add_start_menu(dir)?;
    }

    println!("[rcl-setup] 完成。新开终端即可运行 rcl。");
    println!("[rcl-setup] 在当前终端初始化环境: \"{}\" x64", dir.join("rclvars.bat").display());
    Ok(())
}

fn add_to_path(dir: &Path) -> Result<(), String> {
    let d = dir.to_string_lossy().to_string();
    let mut parts: Vec<String> = current_user_path()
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

fn set_rcl_home(dir: &Path) -> Result<(), String> {
    ps_run(&format!(
        "[Environment]::SetEnvironmentVariable('RCL_HOME', {}, 'User')",
        q(&dir.to_string_lossy())
    ))?;
    println!("[rcl-setup] 已设置 RCL_HOME。");
    Ok(())
}

fn add_uninstall_entry(dir: &Path) -> Result<(), String> {
    let d = dir.to_string_lossy().to_string();
    let uninstall = format!("\"{}\" /uninstall \"{}\"", dir.join("setup.exe").display(), d);
    let cmds = [
        format!("New-Item -Path {} -Force | Out-Null", q(UNINSTALL_KEY)),
        format!("Set-ItemProperty -Path {} -Name DisplayName -Value {}", q(UNINSTALL_KEY), q(PRODUCT)),
        format!("Set-ItemProperty -Path {} -Name DisplayVersion -Value {}", q(UNINSTALL_KEY), q(VERSION)),
        format!("Set-ItemProperty -Path {} -Name Publisher -Value {}", q(UNINSTALL_KEY), q("DevCarson88888")),
        format!("Set-ItemProperty -Path {} -Name InstallLocation -Value {}", q(UNINSTALL_KEY), q(&d)),
        format!("Set-ItemProperty -Path {} -Name UninstallString -Value {}", q(UNINSTALL_KEY), q(&uninstall)),
        format!("Set-ItemProperty -Path {} -Name NoModify -Value 1", q(UNINSTALL_KEY)),
        format!("Set-ItemProperty -Path {} -Name NoRepair -Value 1", q(UNINSTALL_KEY)),
    ];
    for cmd in &cmds {
        ps_run(cmd)?;
    }
    println!("[rcl-setup] 已注册卸载信息（设置 → 应用 → 安装的应用）。");
    Ok(())
}

fn add_start_menu(dir: &Path) -> Result<(), String> {
    let sm = start_menu_dir();
    fs::create_dir_all(&sm).map_err(|e| format!("创建开始菜单目录失败: {e}"))?;
    let lnk = sm.join("RCL Developer Command Prompt.lnk");
    let arguments = format!("/k \"{}\" x64", dir.join("rclvars.bat").display());
    let script = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut({}); $s.TargetPath='cmd.exe'; $s.Arguments={}; $s.WorkingDirectory={}; $s.Description={}; $s.Save()",
        q(&lnk.to_string_lossy()),
        q(&arguments),
        q(&dir.to_string_lossy()),
        q("RCL x64 Developer Command Prompt")
    );
    ps_run(&script)?;
    println!("[rcl-setup] 已创建开始菜单快捷方式: {}", lnk.display());
    Ok(())
}

// ---------- uninstall ----------

fn remove_from_path(dir: &Path) -> Result<(), String> {
    let d = dir.to_string_lossy().to_string();
    let parts: Vec<String> = current_user_path()
        .split(';')
        .filter(|s| !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case(&d))
        .map(|s| s.to_string())
        .collect();
    write_user_path(&parts.join(";"))
}

fn schedule_dir_removal(dir: &Path) {
    // The installer may itself live inside dir; delete after this process exits.
    let script = format!(
        "Start-Sleep -Milliseconds 800; Remove-Item -LiteralPath {} -Recurse -Force -ErrorAction SilentlyContinue",
        q(&dir.to_string_lossy())
    );
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .spawn();
}

fn uninstall(dir: &Path, quiet: bool) -> Result<(), String> {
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
    let _ = ps_run("[Environment]::SetEnvironmentVariable('RCL_HOME', $null, 'User')");
    let _ = ps_run(&format!(
        "Remove-Item -Path {} -Recurse -Force -ErrorAction SilentlyContinue",
        q(UNINSTALL_KEY)
    ));
    let sm = start_menu_dir();
    if sm.exists() {
        let _ = fs::remove_dir_all(&sm);
    }
    if dir.exists() {
        schedule_dir_removal(dir);
    }
    println!("[rcl-setup] 已卸载。重新打开终端使 PATH 生效。");
    Ok(())
}
