//! Console front-end (`setup.exe`) for the RCL installer.
//!
//! The GUI installer in `src/bin/gui.rs` shares the same logic via `lib.rs`.

use rcl_setup::{default_install_dir, install, installed_dir, uninstall, PRODUCT, VERSION};
use std::env;
use std::path::PathBuf;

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
