use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const VERSION: &str = "0.00.00001";

/// RCL 当前支持的库函数种类。函数是否“是库函数”由头文件声明决定，
/// 而不是在解析器里硬编码名字。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LibcKind {
    StringArg, // puts
    Printf,    // printf
    Scanf,     // scanf
    Length,    // strlen
    Generic,   // 只在头文件里声明、由链接器解析的外部函数
    Win32,     // 头文件声明的 Win32 API：GP 寄存器传参（支持字符串），IAT 间接调用
}

type LibcTable = HashMap<String, LibcKind>;

fn default_libc() -> LibcTable {
    [
        ("puts".to_string(), LibcKind::StringArg),
        ("printf".to_string(), LibcKind::Printf),
        ("scanf".to_string(), LibcKind::Scanf),
        ("strlen".to_string(), LibcKind::Length),
    ]
    .into_iter()
    .collect()
}

thread_local! {
    static LIBC_DECLS: RefCell<LibcTable> = RefCell::new(default_libc());
    // 自定义 DLL 导入：符号名 -> DLL 文件名（由 @dllimport 声明填充）。
    static DLL_SYMBOLS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// 声明一组符号来自指定 DLL，并按 Win32 方式（IAT 间接调用）生成调用。
fn register_dll_import(dll: &str, syms: &[String]) {
    DLL_SYMBOLS.with(|m| {
        let mut m = m.borrow_mut();
        for s in syms {
            m.insert(s.clone(), dll.to_string());
        }
    });
    LIBC_DECLS.with(|t| {
        let mut t = t.borrow_mut();
        for s in syms {
            t.insert(s.clone(), LibcKind::Win32);
        }
    });
}

fn symbol_dll(sym: &str) -> Option<String> {
    DLL_SYMBOLS.with(|m| m.borrow().get(sym).cloned())
}

fn declared_libc(name: &str) -> Option<LibcKind> {
    LIBC_DECLS.with(|table| table.borrow().get(name).copied())
}

fn merge_libc_decls(table: LibcTable) {
    LIBC_DECLS.with(|decls| {
        let mut all = decls.borrow_mut();
        for (name, kind) in table {
            // @dllimport 声明的符号强制走 Win32（IAT）路径，不受原型默认推断影响。
            let kind = if symbol_dll(&name).is_some() {
                LibcKind::Win32
            } else {
                kind
            };
            all.insert(name, kind);
        }
    });
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ParsedArgs {
    sources: Vec<String>,
    compile_options: Vec<String>,
    link_options: Vec<String>,
    compile_only: bool,
    nologo: bool,
    help: bool,
    build_dll: bool,       // /DLL：生成带导出表的 Windows DLL
    exports: Vec<String>,  // /EXPORT:name 或 /EXPORT:public=internal
}

fn banner() -> String {
    format!(
        "DevCarson88888 (R) C/C++ 优化编译器 {} 版\n\
         版权所有(C) DevCarson88888。保留所有权利。\n\
         用法: RCL [ 选项... ] 文件名... [/link 链接选项... ]",
        VERSION
    )
}

/// 把 -O2 / --help 这类写法统一成 /O2、/HELP 再匹配。
fn normalize_option(arg: &str) -> String {
    if let Some(rest) = arg.strip_prefix("--") {
        format!("/{}", rest)
    } else if let Some(rest) = arg.strip_prefix('-') {
        format!("/{}", rest)
    } else {
        arg.to_string()
    }
}

fn is_digits(rest: &str) -> bool {
    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
}

fn parse_args(args: &[String]) -> Result<ParsedArgs, String> {
    let mut parsed = ParsedArgs::default();
    let mut in_link = false;
    let mut fo_seen = false;
    let mut i = 0usize;

    while i < args.len() {
        let original = &args[i];
        let opt = normalize_option(original);

        if in_link {
            parsed.link_options.push(original.clone());
            i += 1;
            continue;
        }

        if opt.eq_ignore_ascii_case("/LINK") {
            in_link = true;
            i += 1;
            continue;
        }

        if opt.starts_with('/') {
            let upper = opt.to_ascii_uppercase();

            if upper == "/?" || upper == "/HELP" {
                parsed.help = true;
            } else if upper == "/NOLOGO" {
                parsed.nologo = true;
            } else if upper == "/C" {
                parsed.compile_only = true;
            } else if upper == "/DLL" {
                parsed.build_dll = true;
            } else if upper.starts_with("/EXPORT") {
                let spec = if upper == "/EXPORT" {
                    let value = args
                        .get(i + 1)
                        .ok_or_else(|| format!("选项 {original} 缺少参数"))?;
                    i += 1;
                    value.clone()
                } else {
                    // /EXPORT:name 或 /EXPORT:alias=internal
                    opt[7..].trim_start_matches(':').to_string()
                };
                if spec.is_empty() {
                    return Err(format!("选项 {original} 的导出名不能为空"));
                }
                parsed.exports.push(spec);
            } else if matches!(
                upper.as_str(),
                "/O1" | "/O2" | "/OD" | "/OX" | "/ZI" | "/Z7" | "/WX" | "/SHOWINCLUDES"
            ) {
                parsed.compile_options.push(opt);
            } else if upper.starts_with("/W") && is_digits(&upper[2..]) {
                parsed.compile_options.push(opt);
            } else if upper == "/D" || upper == "/I" || upper == "/FO" || upper == "/FE" {
                let value = args
                    .get(i + 1)
                    .ok_or_else(|| format!("选项 {original} 缺少参数"))?;
                let combined = format!("{}{}", opt, value);
                if upper == "/FO" {
                    fo_seen = true;
                }
                parsed.compile_options.push(combined);
                i += 1;
            } else if upper.starts_with("/D") {
                parsed.compile_options.push(opt);
            } else if upper.starts_with("/I") {
                parsed.compile_options.push(opt);
            } else if upper.starts_with("/FO") {
                fo_seen = true;
                parsed.compile_options.push(opt);
            } else if upper.starts_with("/FE") {
                parsed.compile_options.push(opt);
            } else {
                return Err(format!("未知选项: {original}"));
            }
        } else {
            let ext = Path::new(original)
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext != "c" && ext != "cpp" && ext != "obj" {
                return Err(format!(
                    "RCL 仅支持 C/C++ 源文件 (.c/.cpp) 或 COFF 目标文件 (.obj)，不支持: {original}"
                ));
            }
            parsed.sources.push(original.clone());
        }

        i += 1;
    }

    if parsed.help {
        return Ok(parsed);
    }
    if parsed.sources.is_empty() {
        return Err("没有指定源文件".to_string());
    }
    if fo_seen && parsed.sources.len() > 1 {
        return Err("/Fo 只能用于单个源文件".to_string());
    }

    Ok(parsed)
}

fn print_help() {
    println!("{}", banner());
    println!();
    println!("支持的选项:");
    for line in [
        "/Fe<文件>       输出 EXE / DLL 文件名",
        "/Fo<文件>       /c 时输出目标文件名（单源文件）",
        "/c              只编译生成 .obj，不链接",
        "/dll            生成 Windows DLL（带 .edata 导出表与 DllMain）",
        "/export:<名字>  导出函数（可重复；/export:别名=内部名 支持改名）",
        "/nologo         不显示版权横幅",
        "/? /help        显示本帮助",
        "/link <选项...> 解析但内置链接器忽略",
    ] {
        println!("  {line}");
    }
    println!();
    println!("用法示例:");
    println!("  rcl main.c util.c /Feapp.exe      多文件编译并链接");
    println!("  rcl /c util.c                     生成 util.obj");
    println!("  rcl main.obj util.obj /Feapp.exe  直接链接目标文件");
    println!("  rcl demo.cpp -Fedemo.exe          编译 C++ 子集源文件");
    println!("  rcl lib.c -dll -export:add -Felib.dll   生成导出 add 的 DLL");
    println!();
    println!("说明: 完全自构建编译器/链接器，不依赖 clang 或任何外部工具。");
    println!("      源码先编译为标准 AMD64 COFF .obj，再由内置链接器合成 x64 PE。");
    println!("      支持多个 int 函数（最多 4 个 int 形参，Microsoft x64 ABI 调用）、");
    println!("      int 变量、赋值、if/else、while、for、return 与 < <= == != > >=。");
    println!("      库函数由头文件声明驱动：#include <stdio.h> 提供 puts/printf/strlen/scanf；");
    println!("      函数原型来自 rcl.exe 同级 include/ 或 /I 目录，导入表指向 msvcrt.dll；");
    println!("      printf 支持 %d 与 %s（最多 3 个实参），scanf(\"%d\", &变量) 读整数。");
    println!("C++ 子集 (.cpp): bool/true/false、函数重载（按参数个数）、");
    println!("      class/struct 对象实例（Class obj;）、普通成员函数经对象调用并传 this（RCX）、");
    println!("      this->字段 读写；static 方法才可用 Class::method()；MSVC 风格名字改编。");
    println!("      暂不支持对象实例字段/this、继承、模板、异常与 iostream 标准库。");
}

fn option_value(parsed: &ParsedArgs, prefix: &str) -> Option<String> {
    parsed.compile_options.iter().find_map(|option| {
        let upper = option.to_ascii_uppercase();
        if upper.starts_with(prefix) {
            Some(option[prefix.len()..].to_string())
        } else {
            None
        }
    })
}

fn fe_value(parsed: &ParsedArgs) -> Option<String> {
    option_value(parsed, "/FE")
}

fn source_stem(source: &str) -> String {
    Path::new(source)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("out")
        .to_string()
}

fn default_exe(parsed: &ParsedArgs) -> String {
    let ext = if parsed.build_dll { "dll" } else { "exe" };
    format!("{}.{}", source_stem(&parsed.sources[0]), ext)
}

/// 解析 /EXPORT:alias=internal 或 /EXPORT:name，返回 (导出名, 内部符号名)。
fn parse_export_spec(spec: &str) -> (String, String) {
    match spec.split_once('=') {
        Some((alias, internal)) => (alias.to_string(), internal.to_string()),
        None => (spec.to_string(), spec.to_string()),
    }
}

// ---------- 内置极简编译器 / 链接器：不依赖 clang，直接生成 x64 PE ----------

fn write_u16(buf: &mut [u8], offset: usize, value: u16) {
    buf[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn write_u32(buf: &mut [u8], offset: usize, value: u32) {
    buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_u64(buf: &mut [u8], offset: usize, value: u64) {
    buf[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn read_u16(buf: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([buf[offset], buf[offset + 1]])
}

fn read_u32(buf: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([buf[offset], buf[offset + 1], buf[offset + 2], buf[offset + 3]])
}

// ---- COFF AMD64 目标文件模型 ----
// 真实的 COFF 布局：20 字节头 + 40 字节 .text 段头 + 代码 + 重定位 + 符号表 + 字符串表。
// 只处理一个 .text 段、External 符号、IMAGE_REL_AMD64_REL32 重定位——足够支撑多文件链接。
const COFF_MACHINE_AMD64: u16 = 0x8664;
const IMAGE_REL_AMD64_REL32: u16 = 4;
const IMAGE_SCN_CNT_CODE: u32 = 0x00000020;
const IMAGE_SCN_MEM_EXECUTE: u32 = 0x20000000;
const IMAGE_SCN_MEM_READ: u32 = 0x40000000;
const TEXT_SECTION_CHARS: u32 = IMAGE_SCN_CNT_CODE | IMAGE_SCN_MEM_EXECUTE | IMAGE_SCN_MEM_READ;

#[derive(Clone, Debug)]
struct ObjSymbol {
    name: String,
    value: usize, // 段内偏移
    section: i16, // 1 = 在 .text 中定义；0 = 未定义外部符号
    external: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RelocKind {
    Code, // 普通 REL32：目标为代码符号
    Iat,  // IAT 间接调用：目标为 __imp_ 导入符号
}

#[derive(Clone, Debug)]
struct ObjReloc {
    offset: usize, // 相对 .text 段起始
    symbol: String,
    kind: RelocKind,
}

#[derive(Clone, Debug, Default)]
struct CoffObject {
    text: Vec<u8>,
    symbols: Vec<ObjSymbol>,
    relocs: Vec<ObjReloc>,
}

/// 把内存中的 COFF 对象序列化为标准 AMD64 COFF 字节流。
fn write_coff_object(obj: &CoffObject) -> Vec<u8> {
    let header_size = 20usize;
    let section_header_size = 40usize;
    let text_ptr = header_size + section_header_size;
    let reloc_ptr = text_ptr + obj.text.len();
    let symbol_ptr = reloc_ptr + obj.relocs.len() * 10;

    // 长度超过 8 字节的符号名放进字符串表。
    let mut strtab = vec![0u8; 4];
    let mut name_offsets: HashMap<String, u32> = HashMap::new();
    for sym in &obj.symbols {
        if sym.name.len() > 8 && !name_offsets.contains_key(&sym.name) {
            let off = strtab.len() as u32;
            name_offsets.insert(sym.name.clone(), off);
            strtab.extend_from_slice(sym.name.as_bytes());
            strtab.push(0);
        }
    }
    let strtab_size = strtab.len() as u32;
    write_u32(&mut strtab, 0, strtab_size);

    let strtab_ptr = symbol_ptr + obj.symbols.len() * 18;
    let mut buf = vec![0u8; strtab_ptr + strtab.len()];

    // COFF 文件头
    write_u16(&mut buf, 0, COFF_MACHINE_AMD64);
    write_u16(&mut buf, 2, 1); // NumberOfSections
    write_u32(&mut buf, 8, symbol_ptr as u32);
    write_u32(&mut buf, 12, obj.symbols.len() as u32);

    // .text 段头
    let sh = header_size;
    buf[sh..sh + 8].copy_from_slice(b".text\0\0\0");
    write_u32(&mut buf, sh + 16, obj.text.len() as u32); // VirtualSize
    write_u32(&mut buf, sh + 20, text_ptr as u32); // PointerToRawData
    write_u32(&mut buf, sh + 24, reloc_ptr as u32); // PointerToRelocations
    write_u16(&mut buf, sh + 32, obj.relocs.len() as u16);
    write_u32(&mut buf, sh + 36, TEXT_SECTION_CHARS);

    buf[text_ptr..text_ptr + obj.text.len()].copy_from_slice(&obj.text);

    for (i, reloc) in obj.relocs.iter().enumerate() {
        let p = reloc_ptr + i * 10;
        write_u32(&mut buf, p, reloc.offset as u32);
        let sym_index = obj
            .symbols
            .iter()
            .position(|s| s.name == reloc.symbol)
            .unwrap_or(0);
        write_u32(&mut buf, p + 4, sym_index as u32);
        write_u16(&mut buf, p + 8, IMAGE_REL_AMD64_REL32);
    }

    for (i, sym) in obj.symbols.iter().enumerate() {
        let p = symbol_ptr + i * 18;
        if sym.name.len() <= 8 {
            buf[p..p + sym.name.len()].copy_from_slice(sym.name.as_bytes());
        } else if let Some(&off) = name_offsets.get(&sym.name) {
            write_u32(&mut buf, p + 4, off); // 前 4 字节为 0 表示长名
        }
        write_u32(&mut buf, p + 8, sym.value as u32);
        write_u16(&mut buf, p + 12, sym.section as u16);
        write_u16(&mut buf, p + 14, 0x20); // IMAGE_SYM_DTYPE_FUNCTION
        buf[p + 16] = 2; // IMAGE_SYM_CLASS_EXTERNAL
    }

    buf[symbol_ptr + obj.symbols.len() * 18..].copy_from_slice(&strtab);
    buf
}

/// 从 COFF 字节流读回内存对象（供链接器消费磁盘上的 .obj）。
fn read_coff_object(bytes: &[u8]) -> Result<CoffObject, String> {
    if bytes.len() < 60 {
        return Err("COFF 文件过短".to_string());
    }
    if read_u16(bytes, 0) != COFF_MACHINE_AMD64 {
        return Err("不是 AMD64 COFF 目标文件".to_string());
    }
    let nsections = read_u16(bytes, 2) as usize;
    let sym_ptr = read_u32(bytes, 8) as usize;
    let nsyms = read_u32(bytes, 12) as usize;
    if nsections < 1 {
        return Err("COFF 缺少 .text 段".to_string());
    }
    let sh = 20usize;
    let text_size = read_u32(bytes, sh + 16) as usize;
    let text_ptr = read_u32(bytes, sh + 20) as usize;
    let reloc_ptr = read_u32(bytes, sh + 24) as usize;
    let nrelocs = read_u16(bytes, sh + 32) as usize;
    if text_ptr + text_size > bytes.len() {
        return Err("COFF .text 段越界".to_string());
    }
    let text = bytes[text_ptr..text_ptr + text_size].to_vec();

    let strtab_ptr = sym_ptr + nsyms * 18;
    let mut names = Vec::with_capacity(nsyms);
    let mut symbols = Vec::with_capacity(nsyms);
    for i in 0..nsyms {
        let p = sym_ptr + i * 18;
        if p + 18 > bytes.len() {
            return Err("COFF 符号表越界".to_string());
        }
        let name = if read_u32(bytes, p) == 0 {
            let start = strtab_ptr + read_u32(bytes, p + 4) as usize;
            let end = (start..bytes.len())
                .find(|&k| bytes[k] == 0)
                .unwrap_or(bytes.len());
            String::from_utf8_lossy(&bytes[start..end]).into_owned()
        } else {
            let end = (p..p + 8)
                .find(|&k| bytes[k] == 0)
                .unwrap_or(p + 8);
            String::from_utf8_lossy(&bytes[p..end]).into_owned()
        };
        names.push(name.clone());
        symbols.push(ObjSymbol {
            name,
            value: read_u32(bytes, p + 8) as usize,
            section: read_u16(bytes, p + 12) as i16,
            external: bytes[p + 16] == 2,
        });
    }

    let mut relocs = Vec::with_capacity(nrelocs);
    for i in 0..nrelocs {
        let p = reloc_ptr + i * 10;
        if p + 10 > bytes.len() {
            return Err("COFF 重定位表越界".to_string());
        }
        let offset = read_u32(bytes, p) as usize;
        let sym_index = read_u32(bytes, p + 4) as usize;
        let name = names
            .get(sym_index)
            .cloned()
            .ok_or_else(|| "COFF 重定位符号索引越界".to_string())?;
        let kind = if name.starts_with("__imp_") {
            RelocKind::Iat
        } else {
            RelocKind::Code
        };
        relocs.push(ObjReloc {
            offset,
            symbol: name,
            kind,
        });
    }

    Ok(CoffObject {
        text,
        symbols,
        relocs,
    })
}

fn align_up(value: usize, alignment: usize) -> usize {
    (value + alignment - 1) & !(alignment - 1)
}

fn strip_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else {
            out.push(bytes[i] as char);
            i += 1;
        }
    }
    out
}

/// RCL 自带的头文件目录：位于 rcl.exe 同级的 include/。
fn default_include_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("include")))
        .unwrap_or_else(|| PathBuf::from("include"))
}

/// 去掉所有 # 开头的预处理行（#ifndef/#define/#endif/#pragma 等）。
fn strip_directives(text: &str) -> String {
    text.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 已知可按 IAT 导入的外部函数集合（Win32 API + 整数类 C 运行库）。
/// 只收录 rcl 能正确传递参数（<=4 个 GP 寄存器、整数/字符串/指针）的函数；
/// 浮点形参函数（sqrt/pow 等）不走这里，故不收录。
fn is_win32_api(name: &str) -> bool {
    matches!(
        name,
        // ---- user32.dll ----
        "MessageBoxA" | "MessageBoxW" | "MessageBox" | "MessageBoxExA" | "MessageBoxExW"
        | "MessageBeep" | "GetSystemMetrics" | "GetDesktopWindow" | "GetForegroundWindow"
        | "GetFocus" | "GetActiveWindow" | "GetKeyState" | "GetAsyncKeyState"
        // ---- kernel32.dll ----
        | "GetModuleHandleA" | "GetModuleHandleW" | "GetModuleHandle"
        | "GetStdHandle" | "WriteFile" | "ExitProcess" | "Sleep" | "Beep"
        | "GetLastError" | "LoadLibraryA" | "LoadLibraryW" | "GetProcAddress"
        | "GetTickCount" | "GetCurrentProcessId" | "GetCurrentThreadId"
        | "GetACP" | "GetConsoleMode" | "SetConsoleMode" | "FlushConsoleInputBuffer"
        // ---- advapi32.dll ----
        | "GetCurrentProcess" | "GetUserNameA" | "GetUserNameW"
        // ---- msvcrt.dll：整数/字符串类 C 运行库 ----
        | "abs" | "labs" | "atoi" | "atol" | "atoi64" | "rand" | "srand"
        | "toupper" | "tolower" | "isalpha" | "isdigit" | "isalnum" | "isspace"
        | "strcmp" | "stricmp" | "strncmp" | "strchr" | "strrchr"
        | "time" | "clock" | "difftime" | "exit"
    )
}

/// 从头文件声明里收集库函数。支持 `int puts(const char*);`、
/// `int printf(const char*, ...);` 这类 MSVC 风格原型。
fn parse_libc_declarations(text: &str) -> LibcTable {
    let mut table = LibcTable::new();
    for stmt in text.split(';') {
        let stmt = stmt.trim();
        if stmt.contains('{') {
            continue;
        }
        let open = match stmt.find('(') {
            Some(i) => i,
            None => continue,
        };
        let close = match stmt.rfind(')') {
            Some(i) if i > open => i,
            _ => continue,
        };
        let before = stmt[..open].trim();
        let name = before
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .unwrap_or("");
        if name.is_empty() || name.as_bytes()[0].is_ascii_digit() {
            continue;
        }
        let args = &stmt[open + 1..close];
        let kind = if args.contains("...") {
            if name == "scanf" {
                LibcKind::Scanf
            } else {
                LibcKind::Printf
            }
        } else if is_win32_api(name) {
            // Win32 API 仍要求头文件里有原型：只有被声明过才会登记为导入函数。
            LibcKind::Win32
        } else {
            match name {
                "puts" => LibcKind::StringArg,
                "strlen" => LibcKind::Length,
                "scanf" => LibcKind::Scanf,
                _ => LibcKind::Generic,
            }
        };
        table.insert(name.to_string(), kind);
    }
    table
}

/// 递归展开 #include，返回去掉注释/指令后的源码，并把头文件里的函数声明
/// 合并进 decls。找不到头文件时给出明确错误。
fn preprocess_text(
    text: &str,
    base: &Path,
    include_dirs: &[PathBuf],
    seen: &mut HashSet<PathBuf>,
    decls: &mut LibcTable,
) -> Result<String, String> {
    let mut out = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        // @dllimport <dll 文件名> <符号...>：声明自定义 DLL 导入，不注入源码。
        if let Some(rest) = trimmed.strip_prefix("@dllimport") {
            let parts: Vec<&str> = rest
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|s| !s.is_empty())
                .collect();
            if parts.len() >= 2 {
                let dll = parts[0].to_string();
                let syms: Vec<String> = parts[1..].iter().map(|s| s.to_string()).collect();
                register_dll_import(&dll, &syms);
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("#include") {
            let rest = rest.trim();
            let (name, quoted) = if let Some(inner) = rest
                .strip_prefix('<')
                .and_then(|r| r.strip_suffix('>'))
            {
                (inner.trim().to_string(), false)
            } else if let Some(inner) = rest.strip_prefix('"') {
                match inner.split_once('"') {
                    Some((n, _)) => (n.to_string(), true),
                    None => continue,
                }
            } else {
                continue;
            };

            let mut candidates: Vec<PathBuf> = Vec::new();
            if quoted {
                candidates.push(base.join(&name));
            }
            for dir in include_dirs {
                candidates.push(dir.join(&name));
            }
            candidates.push(default_include_dir().join(&name));
            let path = match candidates.into_iter().find(|p| p.is_file()) {
                Some(p) => p,
                None => {
                    // 大型系统头文件会包含一堆 RCL 用不到的依赖头；只收集能找到的声明。
                    eprintln!("[rcl] 警告: 找不到头文件 {name}，已跳过");
                    continue;
                }
            };

            if seen.insert(path.clone()) {
                let raw = fs::read_to_string(&path)
                    .map_err(|e| format!("读取头文件 {} 失败: {e}", path.display()))?;
                let header = strip_comments(&raw);
                for (n, k) in parse_libc_declarations(&strip_directives(&header)) {
                    decls.insert(n, k);
                }
                let nested_base = path.parent().unwrap_or(base);
                // 只递归收集声明，不把头文件正文注入源码（否则原型会被当成函数定义解析）。
                let _nested = preprocess_text(&header, nested_base, include_dirs, seen, decls)?;
            }
            continue;
        }
        if trimmed.starts_with('#') {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}

/// 预处理一个源文件：去注释、展开 #include、登记头文件声明的库函数。
fn preprocess_source(
    raw: &str,
    source_path: &Path,
    include_dirs: &[PathBuf],
) -> Result<String, String> {
    let stripped = strip_comments(raw);
    let mut seen = HashSet::new();
    let base = source_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut decls = LibcTable::new();
    let out = preprocess_text(&stripped, base, include_dirs, &mut seen, &mut decls)?;
    merge_libc_decls(decls);
    Ok(out)
}

#[cfg(test)]
fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[cfg(test)]
fn find_word(bytes: &[u8], word: &[u8]) -> Option<usize> {
    if word.is_empty() {
        return Some(0);
    }
    let mut i = 0usize;
    while i + word.len() <= bytes.len() {
        if &bytes[i..i + word.len()] == word {
            let before_ok = i == 0 || !is_ident_byte(bytes[i - 1]);
            let after = i + word.len();
            let after_ok = after == bytes.len() || !is_ident_byte(bytes[after]);
            if before_ok && after_ok {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
fn find_main_body(src: &str) -> Result<&str, String> {
    let bytes = src.as_bytes();
    let main_pos = find_word(bytes, b"main").ok_or("找不到 main 函数")?;
    let open = bytes[main_pos..]
        .iter()
        .position(|&b| b == b'{')
        .map(|p| main_pos + p)
        .ok_or("main 缺少 {")?;
    let mut depth = 0i32;
    for (i, &b) in bytes.iter().enumerate().skip(open) {
        if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth -= 1;
            if depth == 0 {
                return Ok(&src[open + 1..i]);
            }
        }
    }
    Err("main 缺少 }".to_string())
}

/// 一个顶层函数定义：返回类型固定 int，参数最多 4 个 int，函数体是语句列表。
#[derive(Clone, Debug)]
struct FunctionDef {
    name: String,
    params: Vec<String>,
    body: Vec<Stmt>,
    /// 返回类型是否为 double（结果在 xmm0，而非 eax）。
    ret_float: bool,
    /// 形参是否为 double（在 xmm0..3 传入，而非 rcx/rdx/r8/r9）。
    param_float: Vec<bool>,
    /// 写入 COFF 符号表的链接名。C 源文件等于 name；C++ 源文件为改编名；main 恒为 "main"。
    link_name: String,
    /// 是否为静态函数。全局函数恒为 true；类成员函数由 `static` 关键字决定。
    /// 非静态成员函数有隐式 this 参数（RCX），且只能通过对象调用。
    is_static: bool,
    /// 所属类名（仅成员函数有值）。
    class_name: Option<String>,
}

/// 函数表：同名函数可有多个重载（按参数个数区分）。
type FuncTable = HashMap<String, Vec<FunctionDef>>;

/// 类的静态信息：字段布局 + 方法是否为静态。对象本体分配在调用方栈帧上。
#[derive(Clone, Debug, Default)]
struct ClassDef {
    /// (字段名, 相对对象基址的字节偏移)
    fields: Vec<(String, u32)>,
    /// (方法名, 是否 static)
    methods: Vec<(String, bool)>,
    /// 对象大小（4 字节对齐，至少 4）
    size: u32,
}

type ClassTable = HashMap<String, ClassDef>;

thread_local! {
    /// 当前编译单元解析出的类信息（parse_functions_cpp 时填充）。
    static CLASS_TABLE: std::cell::RefCell<ClassTable> = std::cell::RefCell::new(HashMap::new());
    /// 当前函数里的局部对象：(对象名 -> (类名, 栈上基址偏移))。
    static LOCAL_OBJECTS: std::cell::RefCell<HashMap<String, (String, u8)>> =
        std::cell::RefCell::new(HashMap::new());
    /// 当前实例方法的 this 指针所在栈槽（8 字节，保存完整 64 位地址）。
    static THIS_SLOT: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
    /// 当前正在编译的类名（实例方法内解析 this->field 用）。
    static CURRENT_CLASS: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

fn class_def(name: &str) -> Option<ClassDef> {
    CLASS_TABLE.with(|t| t.borrow().get(name).cloned())
}

fn object_info(name: &str) -> Option<(String, u8)> {
    LOCAL_OBJECTS.with(|o| o.borrow().get(name).cloned())
}

fn set_local_objects(map: HashMap<String, (String, u8)>) {
    LOCAL_OBJECTS.with(|o| *o.borrow_mut() = map);
}

fn current_class() -> Option<String> {
    CURRENT_CLASS.with(|c| c.borrow().clone())
}

fn this_slot() -> Option<u8> {
    THIS_SLOT.with(|s| s.get())
}

fn field_offset(class: &str, field: &str) -> Option<u32> {
    class_def(class)
        .and_then(|c| c.fields.into_iter().find(|(n, _)| n == field))
        .map(|(_, off)| off)
}

/// 查类里某个方法是静态还是实例；类/方法未声明时返回 None。
fn method_is_static(class: &str, method: &str) -> Option<bool> {
    class_def(class).and_then(|c| {
        c.methods
            .iter()
            .find(|(n, _)| n == method)
            .map(|(_, is_static)| *is_static)
    })
}

/// 按实参个数解析重载；找不到该名字时返回 None（由调用方回退为裸符号，交给链接器）。
fn resolve_func<'a>(funcs: &'a FuncTable, name: &str, argc: usize) -> Option<&'a FunctionDef> {
    funcs
        .get(name)
        .and_then(|list| list.iter().find(|f| f.params.len() == argc))
}

/// MSVC x64 风格名字改编（简化：所有整数类型编码为 H）。
/// 全局函数 `add(int,int)` → `?add@@YAHHH@Z`；main 不改编，保证 CRT0 能定位入口。
/// 非 C++ 源文件保持原名。
fn mangle_name(name: &str, param_count: usize, is_cpp: bool) -> String {
    if !is_cpp || name == "main" {
        return name.to_string();
    }
    format!("?{name}@@YAH{}", mangle_suffix(param_count))
}

/// 成员函数改编：静态用 `SA`，public 非静态用 `QEAA`（MSVC x64）。
/// `Math::twice(int)` 静态 → `?twice@Math@@SAHH@Z`，实例 → `?twice@Math@@QEAAHH@Z`。
fn mangle_member(class: &str, method: &str, param_count: usize, is_static: bool) -> String {
    let access = if is_static { "SA" } else { "QEAA" };
    format!("?{method}@{class}@@{access}H{}", mangle_suffix(param_count))
}

/// 参数 Encoding：无参 `XZ`，有 n 个 int 参数则 `H`*n + `@Z`。
fn mangle_suffix(param_count: usize) -> String {
    if param_count == 0 {
        "XZ".to_string()
    } else {
        format!("{}@Z", "H".repeat(param_count))
    }
}

fn parse_ident(bytes: &[u8], pos: &mut usize) -> Option<String> {
    skip_ws(bytes, pos);
    let start = *pos;
    if *pos < bytes.len() && (bytes[*pos].is_ascii_alphabetic() || bytes[*pos] == b'_') {
        *pos += 1;
        while *pos < bytes.len() && (bytes[*pos].is_ascii_alphanumeric() || bytes[*pos] == b'_') {
            *pos += 1;
        }
        Some(String::from_utf8_lossy(&bytes[start..*pos]).into_owned())
    } else {
        None
    }
}

/// 跳过一段无法识别的顶层内容，直到下一个 `;` 或 `}` 之后，避免死循环。
fn skip_unknown_top(bytes: &[u8], pos: &mut usize, start: usize) {
    *pos = start + 1;
    while *pos < bytes.len() && bytes[*pos] != b';' && bytes[*pos] != b'}' {
        *pos += 1;
    }
    if *pos < bytes.len() {
        *pos += 1;
    }
}

/// 去掉形参类型前缀，支持 int / bool / void / const / 引用等 C++ 子集写法。
fn param_name(part: &str) -> &str {
    let mut rest = part.trim();
    // 去掉 & / *（引用或指针标记，子集里按值处理）
    while rest.ends_with('&') || rest.ends_with('*') {
        rest = rest[..rest.len() - 1].trim_end();
    }
    let mut words: Vec<&str> = rest.split_whitespace().collect();
    if words.len() >= 2 {
        // 形如 "int a" / "const int a" / "bool flag"
        words.pop().unwrap_or("")
    } else {
        // 单独一个标识符：可能是 "int"（无名形参）或 "a"
        if matches!(words.first(), Some(&"int" | &"bool" | &"void" | &"const")) {
            ""
        } else {
            words.first().copied().unwrap_or("")
        }
    }
}

/// 解析形参列表，返回 (名字列表, 是否为 double 的标记列表)。
/// `double x` / `float x` 走 XMM 寄存器，其余走 GP 寄存器。
fn parse_params_typed(text: &str) -> Result<(Vec<String>, Vec<bool>), String> {
    let text = text.trim();
    if text.is_empty() || text == "void" {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut params = Vec::new();
    let mut floats = Vec::new();
    for part in text.split(',') {
        let name = param_name(part);
        if !is_ident_name(name) {
            return Err(format!("无效的参数名: {}", part.trim()));
        }
        let words: Vec<&str> = part.split_whitespace().collect();
        let is_float = words
            .iter()
            .any(|w| matches!(*w, "double" | "float"));
        params.push(name.to_string());
        floats.push(is_float);
    }
    if params.len() > 4 {
        return Err("函数调用暂不支持超过 4 个参数（Microsoft x64 ABI 寄存器传参上限）".to_string());
    }
    Ok((params, floats))
}

fn is_return_type(t: &str) -> bool {
    matches!(t, "int" | "void" | "bool" | "double" | "float")
}

fn is_float_return(t: &str) -> bool {
    matches!(t, "double" | "float")
}

/// 解析整个源文件的顶层函数定义。支持 C++ 的 class 块（其中的成员函数作为普通函数解析，
/// 名称前缀为 `Class::`）、bool 返回类型、作用域名。返回类型之外的顶层内容按未知内容跳过。
/// is_cpp=true 时函数名走 MSVC 名字改编；false 时保持原名（C 源文件，兼容既有 .obj）。
fn parse_functions(src: &str) -> Result<Vec<FunctionDef>, String> {
    parse_functions_impl(src, false)
}

fn parse_functions_cpp(src: &str) -> Result<Vec<FunctionDef>, String> {
    parse_functions_impl(src, true)
}

/// 按名字选择链接符号：main/C 保持原名，C++ 全局用 YA，成员函数按 static 用 SA/QEAA。
fn link_name_for(name: &str, param_count: usize, is_cpp: bool, is_static: bool) -> String {
    if !is_cpp || name == "main" {
        return name.to_string();
    }
    match name.rsplit_once("::") {
        Some((class, method)) => mangle_member(class, method, param_count, is_static),
        None => mangle_name(name, param_count, true),
    }
}

fn parse_functions_impl(src: &str, is_cpp: bool) -> Result<Vec<FunctionDef>, String> {
    if is_cpp {
        CLASS_TABLE.with(|t| t.borrow_mut().clear());
    }
    FLOAT_FUNCS.with(|f| f.borrow_mut().clear());
    let bytes = src.as_bytes();
    let mut funcs = Vec::new();
    let mut pos = 0usize;
    loop {
        skip_ws(bytes, &mut pos);
        if pos >= bytes.len() {
            break;
        }
        let start = pos;
        let ret_type = match parse_ident(bytes, &mut pos) {
            Some(t) => t,
            None => {
                pos = start + 1;
                continue;
            }
        };
        // class / struct 块：收集字段与方法静态性，并提取成员函数体。
        if ret_type == "class" || ret_type == "struct" {
            pos = parse_class_block(bytes, pos, &mut funcs, is_cpp)?;
            continue;
        }
        if !is_return_type(&ret_type) {
            skip_unknown_top(bytes, &mut pos, start);
            continue;
        }
        skip_ws(bytes, &mut pos);
        // 支持 Class::method 形式的作用域名（类外定义）。
        let mut name = match parse_ident(bytes, &mut pos) {
            Some(n) => n,
            None => {
                skip_unknown_top(bytes, &mut pos, start);
                continue;
            }
        };
        while bytes.get(pos) == Some(&b':') && bytes.get(pos + 1) == Some(&b':') {
            pos += 2;
            let part = parse_ident(bytes, &mut pos)
                .ok_or_else(|| format!("作用域名 {name}:: 后缺少标识符"))?;
            name.push_str("::");
            name.push_str(&part);
        }
        skip_ws(bytes, &mut pos);
        if bytes.get(pos) != Some(&b'(') {
            skip_unknown_top(bytes, &mut pos, start);
            continue;
        }
        let close = find_close(bytes, pos, b'(', b')')?;
        let param_text = std::str::from_utf8(&bytes[pos + 1..close]).map_err(|e| e.to_string())?;
        let (params, param_float) = parse_params_typed(param_text)?;
        pos = close + 1;
        skip_ws(bytes, &mut pos);
        if bytes.get(pos) != Some(&b'{') {
            // 只有声明没有函数体（如头文件原型）：跳过。
            skip_unknown_top(bytes, &mut pos, start);
            continue;
        }
        let body_close = find_close(bytes, pos, b'{', b'}')?;
        let body_bytes = &bytes[pos + 1..body_close];
        let mut body_pos = 0usize;
        let body = parse_stmts(body_bytes, &mut body_pos)?;
        pos = body_close + 1;
        let (class_name, is_static) = match name.rsplit_once("::") {
            Some((class, method)) => (
                Some(class.to_string()),
                method_is_static(class, method).unwrap_or(true),
            ),
            None => (None, true),
        };
        let link_name = link_name_for(&name, params.len(), is_cpp, is_static);
        let ret_float = is_float_return(&ret_type);
        if ret_float {
            FLOAT_FUNCS.with(|f| {
                f.borrow_mut().insert(name.clone());
            });
        }
        funcs.push(FunctionDef {
            name,
            params,
            body,
            ret_float,
            param_float,
            link_name,
            is_static,
            class_name,
        });
    }
    Ok(funcs)
}

/// 解析 class/struct 块：记录字段布局与方法静态性，提取带函数体的成员函数。
/// `pos` 指向类名之后的字节（在 `{` 之前或就是 `{`）。返回块结束后的位置。
fn parse_class_block(
    bytes: &[u8],
    mut pos: usize,
    funcs: &mut Vec<FunctionDef>,
    is_cpp: bool,
) -> Result<usize, String> {
    skip_ws(bytes, &mut pos);
    let class_name = parse_ident(bytes, &mut pos).unwrap_or_default();
    skip_ws(bytes, &mut pos);
    if bytes.get(pos) != Some(&b'{') {
        return Err("class/struct 缺少 {".to_string());
    }
    let close = find_close(bytes, pos, b'{', b'}')?;
    let inner = &bytes[pos + 1..close];
    let mut cdef = ClassDef::default();
    let mut ip = 0usize;
    loop {
        skip_ws(inner, &mut ip);
        if ip >= inner.len() {
            break;
        }
        let start = ip;
        let mut tok = match parse_ident(inner, &mut ip) {
            Some(t) => t,
            None => {
                ip = start + 1;
                continue;
            }
        };
        let mut is_static = false;
        if tok == "static" {
            is_static = true;
            tok = parse_ident(inner, &mut ip).unwrap_or_default();
        }
        // 访问说明符 public: / private: / protected:
        if matches!(tok.as_str(), "public" | "private" | "protected") {
            skip_ws(inner, &mut ip);
            if inner.get(ip) == Some(&b':') {
                ip += 1;
            }
            continue;
        }
        if tok == "class" || tok == "struct" {
            ip = parse_class_block(inner, ip, funcs, is_cpp)?;
            continue;
        }
        if matches!(tok.as_str(), "virtual" | "inline" | "friend") {
            continue;
        }
        if !is_return_type(&tok) {
            skip_unknown_top(inner, &mut ip, start);
            continue;
        }
        skip_ws(inner, &mut ip);
        let member = match parse_ident(inner, &mut ip) {
            Some(n) => n,
            None => {
                skip_unknown_top(inner, &mut ip, start);
                continue;
            }
        };
        skip_ws(inner, &mut ip);
        if inner.get(ip) == Some(&b'(') {
            // 方法（可带函数体，也可只有原型）。
            let pclose = find_close(inner, ip, b'(', b')')?;
            let ptext = std::str::from_utf8(&inner[ip + 1..pclose]).map_err(|e| e.to_string())?;
            let (params, param_float) = parse_params_typed(ptext)?;
            ip = pclose + 1;
            skip_ws(inner, &mut ip);
            cdef.methods.push((member.clone(), is_static));
            if inner.get(ip) == Some(&b'{') {
                let bclose = find_close(inner, ip, b'{', b'}')?;
                let mut bp = 0usize;
                let body = parse_stmts(&inner[ip + 1..bclose], &mut bp)?;
                ip = bclose + 1;
                let full = format!("{}::{}", class_name, member);
                let link_name = link_name_for(&full, params.len(), is_cpp, is_static);
                let ret_float = is_float_return(&tok);
                if ret_float {
                    FLOAT_FUNCS.with(|f| {
                        f.borrow_mut().insert(full.clone());
                    });
                }
                funcs.push(FunctionDef {
                    name: full,
                    params,
                    body,
                    ret_float,
                    param_float,
                    link_name,
                    is_static,
                    class_name: Some(class_name.clone()),
                });
            } else {
                skip_unknown_top(inner, &mut ip, start);
            }
            continue;
        }
        if inner.get(ip) == Some(&b';') {
            // 字段声明：按 4 字节一个槽顺序排布。
            cdef.fields.push((member, cdef.size));
            cdef.size += 4;
            ip += 1;
            continue;
        }
        skip_unknown_top(inner, &mut ip, start);
    }
    if cdef.size == 0 {
        cdef.size = 4;
    }
    CLASS_TABLE.with(|t| {
        t.borrow_mut().insert(class_name, cdef);
    });
    Ok(close + 1)
}

struct ExprParser<'a> {
    src: &'a [u8],
    pos: usize,
    vars: &'a HashMap<String, i32>,
    funcs: &'a FuncTable,
}

impl<'a> ExprParser<'a> {
    fn new(
        text: &'a str,
        vars: &'a HashMap<String, i32>,
        funcs: &'a FuncTable,
    ) -> Self {
        Self {
            src: text.as_bytes(),
            pos: 0,
            vars,
            funcs,
        }
    }

    fn skip(&mut self) {
        while self.pos < self.src.len() && self.src[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip();
        self.src.get(self.pos).copied()
    }

    fn eat(&mut self, byte: u8) -> bool {
        self.skip();
        if self.src.get(self.pos) == Some(&byte) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// 判断当前位置是否是双字节运算符 a b（跳过空白），不消费。
    fn at2(&mut self, a: u8, b: u8) -> bool {
        self.skip();
        self.src.get(self.pos) == Some(&a) && self.src.get(self.pos + 1) == Some(&b)
    }

    fn identifier(&mut self) -> Option<String> {
        self.skip();
        let start = self.pos;
        if self.pos < self.src.len()
            && (self.src[self.pos].is_ascii_alphabetic() || self.src[self.pos] == b'_')
        {
            self.pos += 1;
            while self.pos < self.src.len()
                && (self.src[self.pos].is_ascii_alphanumeric() || self.src[self.pos] == b'_')
            {
                self.pos += 1;
            }
            Some(String::from_utf8_lossy(&self.src[start..self.pos]).into_owned())
        } else {
            None
        }
    }

    /// 读取可能带 `Class::` 作用域链的标识符（如 Math::add）。
    fn qualified_ident(&mut self) -> Option<String> {
        let mut name = self.identifier()?;
        loop {
            self.skip();
            if self.src.get(self.pos) == Some(&b':') && self.src.get(self.pos + 1) == Some(&b':') {
                self.pos += 2;
                let part = self.identifier()?;
                name.push_str("::");
                name.push_str(&part);
            } else {
                break;
            }
        }
        Some(name)
    }

    /// 编译期解析实参列表，供普通函数与对象成员调用共用。
    fn parse_args_compile(&mut self) -> Result<Vec<i32>, String> {
        if !self.eat(b'(') {
            return Err("函数调用缺少 (".to_string());
        }
        let mut args = Vec::new();
        if !self.eat(b')') {
            loop {
                args.push(self.add()?);
                if self.eat(b',') {
                    continue;
                }
                if self.eat(b')') {
                    break;
                }
                return Err("函数调用参数后缺少 , 或 )".to_string());
            }
        }
        Ok(args)
    }

    fn parse(&mut self) -> Result<i32, String> {
        let value = self.comma()?;
        self.skip();
        if self.pos != self.src.len() {
            let rest = String::from_utf8_lossy(&self.src[self.pos..]);
            return Err(format!("表达式有无法识别的内容: {rest}"));
        }
        Ok(value)
    }

    /// 逗号表达式（最低优先级）：a, b, c 依次求值，取最后一个值。
    fn comma(&mut self) -> Result<i32, String> {
        let mut value = self.ternary()?;
        while self.eat(b',') {
            value = self.ternary()?;
        }
        Ok(value)
    }

    /// 条件三元运算符 cond ? a : b。cond 用逻辑层，分支可递归三元。
    fn ternary(&mut self) -> Result<i32, String> {
        let cond = self.log_or()?;
        if !self.eat(b'?') {
            return Ok(cond);
        }
        let yes = self.comma()?; // C 语法：?: 的中间操作数是完整表达式（含逗号）
        if !self.eat(b':') {
            return Err("三元运算符缺少 :".to_string());
        }
        let no = self.ternary()?;
        Ok(if cond != 0 { yes } else { no })
    }

    /// 逻辑或 ||（短路）。
    fn log_or(&mut self) -> Result<i32, String> {
        let mut value = self.log_and()?;
        loop {
            if !self.at2(b'|', b'|') {
                break;
            }
            self.pos += 2;
            let rhs = self.log_and()?;
            value = if value != 0 || rhs != 0 { 1 } else { 0 };
        }
        Ok(value)
    }

    /// 逻辑与 &&（短路）。
    fn log_and(&mut self) -> Result<i32, String> {
        let mut value = self.bit_or()?;
        loop {
            if !self.at2(b'&', b'&') {
                break;
            }
            self.pos += 2;
            let rhs = self.bit_or()?;
            value = if value != 0 && rhs != 0 { 1 } else { 0 };
        }
        Ok(value)
    }

    fn bit_or(&mut self) -> Result<i32, String> {
        let mut value = self.bit_xor()?;
        loop {
            // 双字符 || 由 log_or 处理，这里只认单个 |
            if self.at2(b'|', b'|') {
                break;
            }
            if self.peek() == Some(b'|') {
                self.pos += 1;
                value |= self.bit_xor()?;
            } else {
                break;
            }
        }
        Ok(value)
    }

    fn bit_xor(&mut self) -> Result<i32, String> {
        let mut value = self.bit_and()?;
        loop {
            if self.peek() == Some(b'^') {
                self.pos += 1;
                value ^= self.bit_and()?;
            } else {
                break;
            }
        }
        Ok(value)
    }

    fn bit_and(&mut self) -> Result<i32, String> {
        let mut value = self.equality()?;
        loop {
            // 双字符 && 由 log_and 处理，这里只认单个 &
            if self.at2(b'&', b'&') {
                break;
            }
            if self.peek() == Some(b'&') {
                self.pos += 1;
                value &= self.equality()?;
            } else {
                break;
            }
        }
        Ok(value)
    }

    fn equality(&mut self) -> Result<i32, String> {
        let mut value = self.relational()?;
        loop {
            let op = if self.at2(b'=', b'=') {
                Some(2)
            } else if self.at2(b'!', b'=') {
                Some(3)
            } else {
                None
            };
            match op {
                Some(2) => {
                    self.pos += 2;
                    value = if value == self.relational()? { 1 } else { 0 };
                }
                Some(3) => {
                    self.pos += 2;
                    value = if value != self.relational()? { 1 } else { 0 };
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn relational(&mut self) -> Result<i32, String> {
        let mut value = self.shift()?;
        loop {
            let op = if self.at2(b'<', b'=') {
                Some(2)
            } else if self.at2(b'>', b'=') {
                Some(3)
            } else if self.peek() == Some(b'<') {
                Some(4)
            } else if self.peek() == Some(b'>') {
                Some(5)
            } else {
                None
            };
            match op {
                Some(2) => {
                    self.pos += 2;
                    value = if value <= self.shift()? { 1 } else { 0 };
                }
                Some(3) => {
                    self.pos += 2;
                    value = if value >= self.shift()? { 1 } else { 0 };
                }
                Some(4) => {
                    self.pos += 1;
                    value = if value < self.shift()? { 1 } else { 0 };
                }
                Some(5) => {
                    self.pos += 1;
                    value = if value > self.shift()? { 1 } else { 0 };
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn shift(&mut self) -> Result<i32, String> {
        let mut value = self.add()?;
        loop {
            if self.at2(b'<', b'<') {
                self.pos += 2;
                let n = (self.add()? as u32) & 31;
                value = value.wrapping_shl(n) as i32;
            } else if self.at2(b'>', b'>') {
                self.pos += 2;
                let n = (self.add()? as u32) & 31;
                value = value >> n;
            } else {
                break;
            }
        }
        Ok(value)
    }

    fn add(&mut self) -> Result<i32, String> {
        let mut value = self.mul()?;
        loop {
            match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    value = value.wrapping_add(self.mul()?);
                }
                Some(b'-') => {
                    self.pos += 1;
                    value = value.wrapping_sub(self.mul()?);
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn mul(&mut self) -> Result<i32, String> {
        let mut value = self.unary()?;
        loop {
            match self.peek() {
                Some(b'*') => {
                    self.pos += 1;
                    value = value.wrapping_mul(self.unary()?);
                }
                Some(b'/') => {
                    self.pos += 1;
                    let rhs = self.unary()?;
                    if rhs == 0 {
                        return Err("除以零".to_string());
                    }
                    value /= rhs;
                }
                Some(b'%') => {
                    self.pos += 1;
                    let rhs = self.unary()?;
                    if rhs == 0 {
                        return Err("取模运算除数为零".to_string());
                    }
                    value %= rhs;
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn unary(&mut self) -> Result<i32, String> {
        self.skip();
        if self.eat(b'-') {
            return Ok(self.unary()?.wrapping_neg());
        }
        if self.eat(b'+') {
            return self.unary();
        }
        // 逻辑非 !（避免与 != 混淆）；按位取反 ~。
        if self.peek() == Some(b'!') && !self.at2(b'!', b'=') {
            self.pos += 1;
            return Ok(if self.unary()? == 0 { 1 } else { 0 });
        }
        if self.eat(b'~') {
            return Ok(!self.unary()?);
        }
        // 取地址 &x / 解引用 *p：编译期地址不可知，返回 0 占位（真实值由运行时生成）。
        if self.peek() == Some(b'&') && !self.at2(b'&', b'&') {
            self.pos += 1;
            let _ = self.qualified_ident().ok_or_else(|| "取地址缺少变量名".to_string())?;
            return Ok(0);
        }
        if self.eat(b'*') {
            let _ = self.unary()?;
            return Ok(0);
        }
        // 前缀自增/自减 ++i / --i（副作用在编译期模拟中直接生效需左值，见运行时处理）。
        if self.at2(b'+', b'+') || self.at2(b'-', b'-') {
            return Err("编译期表达式暂不支持前缀 ++/--，请在语句中使用".to_string());
        }
        if self.peek() == Some(b'"') {
            // 编译期不解释字符串内容，占位为 0；实际值在运行时生成。
            self.skip_string_literal()?;
            return Ok(0);
        }
        if self.eat(b'(') {
            let value = self.comma()?;
            if !self.eat(b')') {
                return Err("缺少 )".to_string());
            }
            return Ok(value);
        }
        if let Some(name) = self.qualified_ident() {
            // C++ bool 字面量。
            if name == "true" {
                return Ok(1);
            }
            if name == "false" {
                return Ok(0);
            }
            // 库函数由头文件声明驱动；不再把 scanf 等当成解析器关键字。
            match declared_libc(&name) {
                Some(LibcKind::Length) => {
                    // 编译期常量折叠：strlen("字面量") 返回实际字符数（不计结尾 NUL）。
                    if !self.eat(b'(') {
                        return Err("strlen 缺少 (".to_string());
                    }
                    let data = self.string_literal_value()?;
                    if !self.eat(b')') {
                        return Err("strlen 只接受一个字符串常量参数".to_string());
                    }
                    let len = data.iter().position(|&b| b == 0).unwrap_or(data.len());
                    return Ok(len as i32);
                }
                Some(LibcKind::Win32) => {
                    // 编译期消费全部实参（字符串字面量或表达式），真实调用交给运行时 IAT。
                    if !self.eat(b'(') {
                        return Err(format!("{name} 缺少 ("));
                    }
                    if !self.eat(b')') {
                        loop {
                            if self.peek() == Some(b'"') {
                                self.string_literal_value()?;
                            } else {
                                self.add()?;
                            }
                            if self.eat(b',') {
                                continue;
                            }
                            if self.eat(b')') {
                                break;
                            }
                            return Err(format!("{name} 实参后缺少 , 或 )"));
                        }
                    }
                    return Ok(0);
                }
                Some(LibcKind::Scanf) => {
                    // 编译期只校验格式串和 &变量；真实返回值由运行时 scanf 决定。
                    if !self.eat(b'(') {
                        return Err("scanf 缺少 (".to_string());
                    }
                    let _fmt = self.string_literal_value()?;
                    if !self.eat(b',') {
                        return Err("scanf 需要 &变量名".to_string());
                    }
                    if !self.eat(b'&') {
                        return Err("scanf 第二个参数必须是 &变量名".to_string());
                    }
                    let var = self
                        .identifier()
                        .ok_or_else(|| "scanf 缺少变量名".to_string())?;
                    if !self.vars.contains_key(&var) {
                        return Err(format!("未定义变量: {var}"));
                    }
                    if !self.eat(b')') {
                        return Err("scanf 实参后缺少 )".to_string());
                    }
                    return Ok(0);
                }
                _ => {}
            }
            // 成员访问：对象方法调用模拟为对 Class::method 的调用；字段读取模拟为 0。
            let member_sep = if self.eat(b'.') {
                true
            } else {
                self.skip();
                if self.src.get(self.pos) == Some(&b'-') && self.src.get(self.pos + 1) == Some(&b'>')
                {
                    self.pos += 2;
                    true
                } else {
                    false
                }
            };
            if member_sep {
                let member = self
                    .identifier()
                    .ok_or_else(|| "成员访问缺少成员名".to_string())?;
                if self.peek() == Some(b'(') {
                    let args = self.parse_args_compile()?;
                    let class = if name == "this" {
                        current_class()
                    } else {
                        object_info(&name).map(|(c, _)| c)
                    };
                    if let Some(class) = class {
                        let full = format!("{class}::{member}");
                        return call_function(&full, &args, self.funcs, 0);
                    }
                    return Ok(0);
                }
                return Ok(0);
            }
            if name == "this" {
                return Ok(0); // 编译期模拟时 this 指向的对象内容不可知
            }
            if self.peek() == Some(b'(') {
                if let Some((class, method)) = name.rsplit_once("::") {
                    if method_is_static(class, method) == Some(false) {
                        return Err(format!(
                            "非静态成员函数 {class}::{method} 必须通过对象调用（或把方法声明为 static）"
                        ));
                    }
                }
                let args = self.parse_args_compile()?;
                return call_function(&name, &args, self.funcs, 0);
            }
            // 数组下标读取 a[i][j]...：编译期用 "a[i][j]" 作为模拟键。
            if self.eat(b'[') {
                let mut key = name.clone();
                loop {
                    let idx = self.add()?;
                    key.push_str(&format!("[{idx}]"));
                    if !self.eat(b']') {
                        return Err("数组下标缺少 ]".to_string());
                    }
                    if !self.eat(b'[') {
                        break;
                    }
                }
                return self
                    .vars
                    .get(&key)
                    .copied()
                    .ok_or_else(|| format!("数组元素未初始化: {key}"));
            }
            return self
                .vars
                .get(&name)
                .copied()
                .ok_or_else(|| format!("未定义变量: {name}"));
        }
        self.number()
    }

    /// 跳过一个双引号字符串字面量（支持常见转义），编译期不使用其内容。
    fn skip_string_literal(&mut self) -> Result<(), String> {
        self.skip();
        if self.src.get(self.pos) != Some(&b'"') {
            return Err("期望字符串字面量".to_string());
        }
        self.pos += 1;
        while self.pos < self.src.len() {
            let b = self.src[self.pos];
            self.pos += 1;
            if b == b'"' {
                return Ok(());
            }
            if b == b'\\' && self.pos < self.src.len() {
                self.pos += 1; // 跳过被转义的字符
            }
        }
        Err("字符串字面量缺少结尾引号".to_string())
    }

    /// 解析双引号字符串并返回解码后的字节（含结尾 NUL），供 strlen 编译期折叠使用。
    fn string_literal_value(&mut self) -> Result<Vec<u8>, String> {
        self.skip();
        if self.src.get(self.pos) != Some(&b'"') {
            return Err("期望字符串字面量".to_string());
        }
        self.pos += 1;
        let mut data = Vec::new();
        while self.pos < self.src.len() {
            let b = self.src[self.pos];
            self.pos += 1;
            if b == b'"' {
                data.push(0);
                return Ok(data);
            }
            if b == b'\\' {
                let e = *self
                    .src
                    .get(self.pos)
                    .ok_or_else(|| "字符串转义未结束".to_string())?;
                self.pos += 1;
                data.push(match e {
                    b'n' => b'\n',
                    b't' => b'\t',
                    b'r' => b'\r',
                    b'0' => 0,
                    b'\\' => b'\\',
                    b'"' => b'"',
                    other => other,
                });
            } else {
                data.push(b);
            }
        }
        Err("字符串字面量缺少结尾引号".to_string())
    }

    fn number(&mut self) -> Result<i32, String> {
        self.skip();
        let start = self.pos;
        if self.pos + 1 < self.src.len()
            && self.src[self.pos] == b'0'
            && (self.src[self.pos + 1] == b'x' || self.src[self.pos + 1] == b'X')
        {
            self.pos += 2;
            while self.pos < self.src.len() && self.src[self.pos].is_ascii_hexdigit() {
                self.pos += 1;
            }
            if self.pos == start + 2 {
                return Err("0x 后没有十六进制数字".to_string());
            }
            let digits = std::str::from_utf8(&self.src[start + 2..self.pos]).unwrap();
            return i32::from_str_radix(digits, 16).map_err(|e| format!("数字无效: {e}"));
        }
        while self.pos < self.src.len() && self.src[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        // 浮点字面量：编译期模拟用截断值占位（真实值走 SSE 运行时）。
        if self.src.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            while self.pos < self.src.len() && self.src[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            let text = std::str::from_utf8(&self.src[start..self.pos]).unwrap();
            let v: f64 = text.parse().map_err(|e| format!("浮点数字无效: {e}"))?;
            return Ok(v as i32);
        }
        if self.pos == start {
            return Err("期望整数".to_string());
        }
        let digits = std::str::from_utf8(&self.src[start..self.pos]).unwrap();
        digits.parse::<i32>().map_err(|e| format!("数字无效: {e}"))
    }
}

#[cfg(test)]
fn eval_expr(text: &str) -> Result<i32, String> {
    let vars = HashMap::new();
    let funcs = HashMap::new();
    ExprParser::new(text, &vars, &funcs).parse()
}

fn eval_with_vars(
    text: &str,
    vars: &HashMap<String, i32>,
    funcs: &FuncTable,
) -> Result<i32, String> {
    ExprParser::new(text, vars, funcs).parse()
}

fn is_ident_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn array_total(dims: &[usize]) -> usize {
    dims.iter().product()
}

fn array_element_keys(name: &str, dims: &[usize]) -> Vec<String> {
    let mut keys = vec![name.to_string()];
    for &dim in dims {
        let mut next = Vec::new();
        for prefix in keys {
            for i in 0..dim {
                next.push(format!("{prefix}[{i}]"));
            }
        }
        keys = next;
    }
    keys
}

/// 解析 `int a[2][3];` 里的 `a[2][3]`。返回 None 表示不是数组声明。
fn parse_array_decl(decl: &str) -> Result<Option<(String, Vec<usize>)>, String> {
    let bytes = decl.as_bytes();
    let lb = match bytes.iter().position(|&b| b == b'[') {
        Some(p) => p,
        None => return Ok(None),
    };
    let name = decl[..lb].trim();
    if !is_ident_name(name) {
        return Err(format!("无效的数组名: {name}"));
    }
    let mut dims = Vec::new();
    let mut i = lb;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'[' {
            return Err("数组声明只支持 a[N][M]...，不支持初始化列表".to_string());
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if start == i {
            return Err("数组大小必须是正整数常量".to_string());
        }
        let size: usize = decl[start..i]
            .parse()
            .map_err(|_| "数组大小必须是正整数常量".to_string())?;
        if size == 0 || size > 64 {
            return Err("数组每一维大小必须在 1..64 之间".to_string());
        }
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b']' {
            return Err("数组声明缺少 ]".to_string());
        }
        i += 1;
        dims.push(size);
    }
    if dims.is_empty() || dims.len() > 4 {
        return Err("数组维度必须在 1..4 之间".to_string());
    }
    Ok(Some((name.to_string(), dims)))
}

/// 解析 `a[i][j]` 形式的多维下标左值。
fn parse_subscript_lvalue(text: &str) -> Option<(String, Vec<String>)> {
    let bytes = text.as_bytes();
    let lb = bytes.iter().position(|&b| b == b'[')?;
    let arr = text[..lb].trim();
    if !is_ident_name(arr) {
        return None;
    }
    let mut indices = Vec::new();
    let mut i = lb;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'[' {
            return None;
        }
        let mut depth = 1i32;
        let start = i + 1;
        i += 1;
        while i < bytes.len() && depth > 0 {
            if bytes[i] == b'[' {
                depth += 1;
            } else if bytes[i] == b']' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            i += 1;
        }
        if depth != 0 {
            return None;
        }
        indices.push(text[start..i].trim().to_string());
        i += 1;
    }
    if indices.is_empty() {
        None
    } else {
        Some((arr.to_string(), indices))
    }
}

/// 解析 main 函数体：分配局部变量栈槽、生成赋值代码，返回 main 的返回值。
#[derive(Clone, Debug)]
enum CmpOp {
    Lt,
    Le,
    Eq,
    Ne,
    Gt,
    Ge,
}

#[derive(Clone, Debug)]
enum Stmt {
    Decl {
        name: String,
        init: Option<String>,
    },
    /// C++ 对象声明：`Math m;`，对象本体（字段）分配在调用方栈帧上。
    ObjDecl {
        name: String,
        class: String,
    },
    Assign {
        name: String,
        expr: String,
    },
    /// 指针声明 `int *p;` / `int *p = &x;`，栈上占 8 字节保存完整地址。
    PtrDecl {
        name: String,
        init: Option<String>,
    },
    /// 双精度浮点声明 `double d = 1.5;`，栈上占 8 字节。
    FloatDecl {
        name: String,
        init: Option<String>,
    },
    Expr(String), // 独立的表达式语句，如 puts("hi")
    Return(String),
    If {
        lhs: String,
        op: CmpOp,
        rhs: String,
        then: Vec<Stmt>,
        els: Option<Vec<Stmt>>,
    },
    While {
        lhs: String,
        op: CmpOp,
        rhs: String,
        body: Vec<Stmt>,
    },
    For {
        init: Option<Box<Stmt>>,
        lhs: String,
        op: CmpOp,
        rhs: String,
        step: Option<String>,
        body: Vec<Stmt>,
    },
    /// do { body } while (cond); —— 后测试循环，body 至少执行一次。
    DoWhile {
        lhs: String,
        op: CmpOp,
        rhs: String,
        body: Vec<Stmt>,
    },
    Break,
    Continue,
    /// 标签定义 `label:`（函数内唯一）；goto 目标。
    Label(String),
    Goto(String),
    /// int a[R][C]...; —— 栈上连续 int 数组，按行优先线性化。
    ArrayDecl { name: String, dims: Vec<usize> },
    /// switch (expr) { case N: ...; default: ... }
    Switch {
        expr: String,
        cases: Vec<(i32, Vec<Stmt>)>,
        default: Option<Vec<Stmt>>,
    },
    Block(Vec<Stmt>),
}

/// rel32 回填目标：函数内局部标签、跨函数入口，或 IAT 导入函数槽。
enum PatchTarget {
    Local(usize),
    Function(String),
    Import(String),       // call [rip+disp32]，disp32 指向链接器分配的 IAT 槽
    StringData(Vec<u8>),  // lea [rip+disp32]，disp32 指向本对象末尾追加的字符串数据
}

struct Patch {
    imm_offset: usize,
    target: PatchTarget,
}

// ---- Microsoft x64 ABI 栈帧布局 ----
// 函数入口 rsp ≡ 8 (mod 16)（call 压入返回地址），sub FRAME_SIZE 后 rsp ≡ 0，
// 保证函数体内 call 之前 16 字节对齐。
const FRAME_SIZE: u32 = 0x88; // 136 ≡ 8 (mod 16)
const SHADOW_END: u8 = 0x20; // [rsp+0x00..0x1F] 是给被调用者的 32 字节 shadow space
const EXPR_TEMP_BASE: u8 = 0x50; // 表达式二元运算临时槽: 0x50,0x54,0x58,0x5C
const ARG_TEMP_BASE: u8 = 0x60; // 调用参数临时槽: 0x60,0x64,0x68,0x6C

fn skip_ws(bytes: &[u8], pos: &mut usize) {
    while *pos < bytes.len() && bytes[*pos].is_ascii_whitespace() {
        *pos += 1;
    }
}

fn starts_with_keyword(bytes: &[u8], pos: usize, keyword: &[u8]) -> bool {
    if pos + keyword.len() > bytes.len() || &bytes[pos..pos + keyword.len()] != keyword {
        return false;
    }
    let after = pos + keyword.len();
    after == bytes.len() || !(bytes[after].is_ascii_alphanumeric() || bytes[after] == b'_')
}

/// 查找 target 字节，跳过双引号字符串（含反斜杠转义）。返回绝对下标。
fn find_unquoted_byte(bytes: &[u8], start: usize, target: u8) -> Option<usize> {
    let mut i = start;
    let mut in_string = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if b == b'\\' {
                i += 2; // 跳过转义字符本身
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
        } else if b == b'"' {
            in_string = true;
        } else if b == target {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// 与 find_unquoted_byte 对应的 split_once，用于语句里的赋值号识别。
fn split_once_unquoted(text: &str, sep: char) -> Option<(&str, &str)> {
    let pos = find_unquoted_byte(text.as_bytes(), 0, sep as u8)?;
    Some((&text[..pos], &text[pos + 1..]))
}

fn find_close(bytes: &[u8], open: usize, open_ch: u8, close_ch: u8) -> Result<usize, String> {
    let mut depth = 0i32;
    let mut i = open;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            // 整段字符串跳过，避免 "(" / ")" 干扰括号配对。
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if b == open_ch {
            depth += 1;
        } else if b == close_ch {
            depth -= 1;
            if depth == 0 {
                return Ok(i);
            }
        }
        i += 1;
    }
    Err("括号不匹配".to_string())
}

fn split_condition(text: &str) -> Result<(String, CmpOp, String), String> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b'<' | b'>' | b'=' | b'!' if depth == 0 => {
                let (op, len) = if i + 1 < bytes.len() {
                    match (bytes[i], bytes[i + 1]) {
                        (b'<', b'=') => (CmpOp::Le, 2),
                        (b'>', b'=') => (CmpOp::Ge, 2),
                        (b'=', b'=') => (CmpOp::Eq, 2),
                        (b'!', b'=') => (CmpOp::Ne, 2),
                        (b'<', _) => (CmpOp::Lt, 1),
                        (b'>', _) => (CmpOp::Gt, 1),
                        _ => return Err("if 条件里出现无效运算符".to_string()),
                    }
                } else {
                    match bytes[i] {
                        b'<' => (CmpOp::Lt, 1),
                        b'>' => (CmpOp::Gt, 1),
                        _ => return Err("if 条件里出现无效运算符".to_string()),
                    }
                };
                return Ok((
                    text[..i].trim().to_string(),
                    op,
                    text[i + len..].trim().to_string(),
                ));
            }
            _ => {}
        }
        i += 1;
    }
    Err("if 条件缺少比较运算符".to_string())
}

fn parse_inline_stmt(text: &str) -> Result<Stmt, String> {
    let source = format!("{};", text.trim());
    let bytes = source.as_bytes();
    let mut pos = 0usize;
    parse_stmt(bytes, &mut pos)
}

/// 解析 switch 的 `{ ... }` 主体，切成 case/default 段。
/// 返回 (cases, default)；每段用 parse_stmts 解析成语句序列。
fn parse_switch_body(bytes: &[u8]) -> Result<(Vec<(i32, Vec<Stmt>)>, Option<Vec<Stmt>>), String> {
    // 先在顶层（大括号深度 0、跳过字符串）找出所有标签位置。
    enum Label {
        Case(i32, usize), // 值, 冒号后的位置
        Default(usize),
    }
    let mut labels: Vec<(usize, Label)> = Vec::new();
    let mut i = 0usize;
    let mut depth = 0i32;
    let mut in_str = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        if depth == 0 && !in_str {
            if starts_with_keyword(bytes, i, b"case") {
                let mut j = i + 4;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                // 读取整数常量（可带负号）
                let val_start = j;
                if j < bytes.len() && bytes[j] == b'-' {
                    j += 1;
                }
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if j == val_start || (bytes[val_start] == b'-' && j == val_start + 1) {
                    return Err("case 后缺少整数常量".to_string());
                }
                let val_text = std::str::from_utf8(&bytes[val_start..j])
                    .map_err(|e| e.to_string())?;
                let val = val_text.parse::<i32>().map_err(|_| "case 常量无效".to_string())?;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if bytes.get(j) != Some(&b':') {
                    return Err("case 常量后缺少 :".to_string());
                }
                labels.push((i, Label::Case(val, j + 1)));
                i = j + 1;
                continue;
            }
            if starts_with_keyword(bytes, i, b"default") {
                let mut j = i + 7;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if bytes.get(j) != Some(&b':') {
                    return Err("default 后缺少 :".to_string());
                }
                labels.push((i, Label::Default(j + 1)));
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }

    let mut cases = Vec::new();
    let mut default = None;
    for (idx, (_, label)) in labels.iter().enumerate() {
        let body_end = labels
            .get(idx + 1)
            .map(|(next_start, _)| *next_start)
            .unwrap_or(bytes.len());
        let body_start = match label {
            Label::Case(_, p) | Label::Default(p) => *p,
        };
        let segment = &bytes[body_start..body_end];
        let mut sp = 0usize;
        let stmts = parse_stmts(segment, &mut sp)?;
        match label {
            Label::Case(val, _) => cases.push((*val, stmts)),
            Label::Default(_) => default = Some(stmts),
        }
    }
    Ok((cases, default))
}

fn parse_stmt(bytes: &[u8], pos: &mut usize) -> Result<Stmt, String> {
    skip_ws(bytes, pos);
    if *pos >= bytes.len() {
        return Err("语句不完整".to_string());
    }

    if bytes[*pos] == b'{' {
        let close = find_close(bytes, *pos, b'{', b'}')?;
        let inner = &bytes[*pos + 1..close];
        let mut inner_pos = 0usize;
        let stmts = parse_stmts(inner, &mut inner_pos)?;
        *pos = close + 1;
        return Ok(Stmt::Block(stmts));
    }

    // goto label; —— 标签跳转。
    if starts_with_keyword(bytes, *pos, b"goto") {
        *pos += 4;
        skip_ws(bytes, pos);
        let label = parse_ident(bytes, pos)
            .ok_or_else(|| "goto 缺少标签名".to_string())?;
        skip_ws(bytes, pos);
        if bytes.get(*pos) == Some(&b';') {
            *pos += 1;
        }
        return Ok(Stmt::Goto(label));
    }

    // label: —— 标签定义（标识符后紧跟单个冒号，排除 :: 与 ?:）。
    // 先探测再决定是否消费，避免把普通语句误判为标签。
    {
        let probe = *pos;
        if let Some(label) = parse_ident(bytes, pos) {
            skip_ws(bytes, pos);
            if bytes.get(*pos) == Some(&b':') && bytes.get(*pos + 1) != Some(&b':') {
                *pos += 1;
                return Ok(Stmt::Label(label));
            }
        }
        *pos = probe;
    }

    if starts_with_keyword(bytes, *pos, b"if") {
        *pos += 2;
        skip_ws(bytes, pos);
        if bytes.get(*pos) != Some(&b'(') {
            return Err("if 缺少 (".to_string());
        }
        let close = find_close(bytes, *pos, b'(', b')')?;
        let cond = std::str::from_utf8(&bytes[*pos + 1..close])
            .map_err(|e| e.to_string())?
            .trim();
        let (lhs, op, rhs) = split_condition(cond)?;
        *pos = close + 1;

        let then_stmt = parse_stmt(bytes, pos)?;
        let then = match then_stmt {
            Stmt::Block(v) => v,
            other => vec![other],
        };

        skip_ws(bytes, pos);
        let els = if starts_with_keyword(bytes, *pos, b"else") {
            *pos += 4;
            let else_stmt = parse_stmt(bytes, pos)?;
            Some(match else_stmt {
                Stmt::Block(v) => v,
                other => vec![other],
            })
        } else {
            None
        };
        return Ok(Stmt::If {
            lhs,
            op,
            rhs,
            then,
            els,
        });
    }

    if starts_with_keyword(bytes, *pos, b"break") {
        *pos += 5;
        skip_ws(bytes, pos);
        if bytes.get(*pos) == Some(&b';') {
            *pos += 1;
        }
        return Ok(Stmt::Break);
    }
    if starts_with_keyword(bytes, *pos, b"continue") {
        *pos += 8;
        skip_ws(bytes, pos);
        if bytes.get(*pos) == Some(&b';') {
            *pos += 1;
        }
        return Ok(Stmt::Continue);
    }

    if starts_with_keyword(bytes, *pos, b"switch") {
        *pos += 6;
        skip_ws(bytes, pos);
        if bytes.get(*pos) != Some(&b'(') {
            return Err("switch 缺少 (".to_string());
        }
        let close = find_close(bytes, *pos, b'(', b')')?;
        let expr = std::str::from_utf8(&bytes[*pos + 1..close])
            .map_err(|e| e.to_string())?
            .trim()
            .to_string();
        *pos = close + 1;
        skip_ws(bytes, pos);
        if bytes.get(*pos) != Some(&b'{') {
            return Err("switch 缺少 {".to_string());
        }
        let body_close = find_close(bytes, *pos, b'{', b'}')?;
        let inner = &bytes[*pos + 1..body_close];
        *pos = body_close + 1;
        let (cases, default) = parse_switch_body(inner)?;
        return Ok(Stmt::Switch {
            expr,
            cases,
            default,
        });
    }

    if starts_with_keyword(bytes, *pos, b"do") {
        *pos += 2;
        skip_ws(bytes, pos);
        let body_stmt = parse_stmt(bytes, pos)?;
        let body = match body_stmt {
            Stmt::Block(v) => v,
            other => vec![other],
        };
        skip_ws(bytes, pos);
        if !starts_with_keyword(bytes, *pos, b"while") {
            return Err("do 之后缺少 while".to_string());
        }
        *pos += 5;
        skip_ws(bytes, pos);
        if bytes.get(*pos) != Some(&b'(') {
            return Err("do-while 缺少 (".to_string());
        }
        let close = find_close(bytes, *pos, b'(', b')')?;
        let cond = std::str::from_utf8(&bytes[*pos + 1..close])
            .map_err(|e| e.to_string())?
            .trim();
        let (lhs, op, rhs) = split_condition(cond)?;
        *pos = close + 1;
        skip_ws(bytes, pos);
        if bytes.get(*pos) == Some(&b';') {
            *pos += 1;
        }
        return Ok(Stmt::DoWhile { lhs, op, rhs, body });
    }

    if starts_with_keyword(bytes, *pos, b"while") {
        *pos += 5;
        skip_ws(bytes, pos);
        if bytes.get(*pos) != Some(&b'(') {
            return Err("while 缺少 (".to_string());
        }
        let close = find_close(bytes, *pos, b'(', b')')?;
        let cond = std::str::from_utf8(&bytes[*pos + 1..close])
            .map_err(|e| e.to_string())?
            .trim();
        let (lhs, op, rhs) = split_condition(cond)?;
        *pos = close + 1;
        let body_stmt = parse_stmt(bytes, pos)?;
        let body = match body_stmt {
            Stmt::Block(v) => v,
            other => vec![other],
        };
        return Ok(Stmt::While { lhs, op, rhs, body });
    }

    if starts_with_keyword(bytes, *pos, b"for") {
        *pos += 3;
        skip_ws(bytes, pos);
        if bytes.get(*pos) != Some(&b'(') {
            return Err("for 缺少 (".to_string());
        }
        let close = find_close(bytes, *pos, b'(', b')')?;
        let inner = std::str::from_utf8(&bytes[*pos + 1..close])
            .map_err(|e| e.to_string())?;
        let parts: Vec<&str> = inner.split(';').collect();
        if parts.len() != 3 {
            return Err("for 需要三段: init; cond; step".to_string());
        }
        let init = if parts[0].trim().is_empty() {
            None
        } else {
            Some(Box::new(parse_inline_stmt(parts[0])?))
        };
        let (lhs, op, rhs) = split_condition(parts[1].trim())?;
        let step = if parts[2].trim().is_empty() {
            None
        } else {
            Some(parts[2].trim().to_string())
        };
        *pos = close + 1;
        let body_stmt = parse_stmt(bytes, pos)?;
        let body = match body_stmt {
            Stmt::Block(v) => v,
            other => vec![other],
        };
        return Ok(Stmt::For {
            init,
            lhs,
            op,
            rhs,
            step,
            body,
        });
    }

    if starts_with_keyword(bytes, *pos, b"return") {
        *pos += 6;
        let end = find_unquoted_byte(bytes, *pos, b';').ok_or("return 缺少 ;")?;
        let expr = std::str::from_utf8(&bytes[*pos..end])
            .map_err(|e| e.to_string())?
            .trim()
            .to_string();
        *pos = end + 1;
        return Ok(Stmt::Return(expr));
    }

    // int / bool 局部变量声明（bool 按 int 处理，字面量 true=1 / false=0）。
    let decl_kw_len = if starts_with_keyword(bytes, *pos, b"int") {
        Some(3)
    } else if starts_with_keyword(bytes, *pos, b"bool") {
        Some(4)
    } else if starts_with_keyword(bytes, *pos, b"double") {
        Some(6)
    } else if starts_with_keyword(bytes, *pos, b"float") {
        Some(5)
    } else {
        None
    };
    let decl_is_float = decl_kw_len.is_some_and(|n| n == 6 || n == 5);
    if let Some(kw_len) = decl_kw_len {
        *pos += kw_len;
        let end = find_unquoted_byte(bytes, *pos, b';').ok_or("变量声明缺少 ;")?;
        let decl = std::str::from_utf8(&bytes[*pos..end])
            .map_err(|e| e.to_string())?
            .trim();
        // 指针声明：int *p; / int *p = &x;
        if let Some(rest) = decl.strip_prefix('*') {
            let (name, init) = match split_once_unquoted(rest, '=') {
                Some((n, v)) => (n.trim().to_string(), Some(v.trim().to_string())),
                None => (rest.trim().to_string(), None),
            };
            if !is_ident_name(&name) {
                return Err(format!("无效的指针名: {name}"));
            }
            *pos = end + 1;
            return Ok(Stmt::PtrDecl { name, init });
        }
        // 数组声明：int a[N][M]...;（常量维度，行优先线性化；不支持初始化列表）
        if let Some((name, dims)) = parse_array_decl(decl)? {
            *pos = end + 1;
            return Ok(Stmt::ArrayDecl { name, dims });
        }
        let (name, init) = match split_once_unquoted(decl, '=') {
            Some((n, v)) => (n.trim().to_string(), Some(v.trim().to_string())),
            None => (decl.to_string(), None),
        };
        if !is_ident_name(&name) {
            return Err(format!("无效的变量名: {name}"));
        }
        *pos = end + 1;
        if decl_is_float {
            return Ok(Stmt::FloatDecl { name, init });
        }
        return Ok(Stmt::Decl { name, init });
    }

    // C++ 对象声明：`Class obj;`（两个标识符后紧跟分号；C 子集无此语法）。
    let ident_start = *pos;
    if let Some(class) = parse_ident(bytes, pos) {
        if let Some(name) = parse_ident(bytes, pos) {
            skip_ws(bytes, pos);
            if bytes.get(*pos) == Some(&b';') && is_ident_name(&class) && is_ident_name(&name) {
                *pos += 1;
                return Ok(Stmt::ObjDecl { name, class });
            }
        }
        *pos = ident_start;
    }

    let end = find_unquoted_byte(bytes, *pos, b';').ok_or("赋值语句缺少 ;")?;
    let text = std::str::from_utf8(&bytes[*pos..end])
        .map_err(|e| e.to_string())?
        .trim();
    *pos = end + 1;

    // 自增 / 自减语句：i++ / ++i / i-- / --i（等价于 i = i ± 1）。
    if let Some(name) = text.strip_suffix("++").map(str::trim) {
        if is_ident_name(name) {
            return Ok(Stmt::Assign {
                name: name.to_string(),
                expr: format!("{name} + 1"),
            });
        }
    }
    if let Some(name) = text.strip_prefix("++").map(str::trim) {
        if is_ident_name(name) {
            return Ok(Stmt::Assign {
                name: name.to_string(),
                expr: format!("{name} + 1"),
            });
        }
    }
    if let Some(name) = text.strip_suffix("--").map(str::trim) {
        if is_ident_name(name) {
            return Ok(Stmt::Assign {
                name: name.to_string(),
                expr: format!("{name} - 1"),
            });
        }
    }
    if let Some(name) = text.strip_prefix("--").map(str::trim) {
        if is_ident_name(name) {
            return Ok(Stmt::Assign {
                name: name.to_string(),
                expr: format!("{name} - 1"),
            });
        }
    }

    // 复合赋值：i += e / -= / *= / /= / %= / &= / |= / ^= / <<= / >>=
    // split_once_unquoted 已把末尾的 '=' 去掉，因此 lhs 形如 "i +"。
    // 展开成 i = i op e，复用既有 Assign 的编译期模拟与运行时生成。
    let compound_ops: &[(&str, &str)] = &[
        ("<<", "<<"),
        (">>", ">>"),
        ("+", "+"),
        ("-", "-"),
        ("*", "*"),
        ("/", "/"),
        ("%", "%"),
        ("&", "&"),
        ("|", "|"),
        ("^", "^"),
    ];
    if let Some((lhs, rhs)) = split_once_unquoted(text, '=') {
        for (tok, op) in compound_ops {
            if lhs.trim_end().ends_with(tok) {
                let name = lhs.trim_end().trim_end_matches(tok).trim();
                let is_array_subscript =
                    name.ends_with(']') && name.contains('[') && name.find('[').map(|p| is_ident_name(name[..p].trim())).unwrap_or(false);
                if is_ident_name(name) || is_array_subscript {
                    return Ok(Stmt::Assign {
                        name: name.to_string(),
                        expr: format!("{name} {op} {}", rhs.trim()),
                    });
                }
            }
        }
    }

    if let Some((name, expr)) = split_once_unquoted(text, '=') {
        let name = name.trim();
        // 排除比较运算里的 == / != / <= / >=，只把真正的赋值当赋值语句。
        // 左值可以是普通标识符、C++ 成员引用（obj.field / this->field）或数组下标 a[i]。
        let is_subscript = {
            let t = name.trim();
            t.ends_with(']') && t.contains('[') && {
                let lb = t.find('[').unwrap();
                is_ident_name(t[..lb].trim())
            }
        };
        let is_deref = name.starts_with('*') && is_ident_name(name[1..].trim());
        let valid_lvalue =
            is_ident_name(name) || parse_member_ref(name).is_some() || is_subscript || is_deref;
        if valid_lvalue && !expr.starts_with('=') {
            return Ok(Stmt::Assign {
                name: name.to_string(),
                expr: expr.trim().to_string(),
            });
        }
    }
    if text.contains('(') {
        return Ok(Stmt::Expr(text.to_string()));
    }
    Err(format!("无法识别的语句: {text}"))
}

fn parse_stmts(bytes: &[u8], pos: &mut usize) -> Result<Vec<Stmt>, String> {
    let mut stmts = Vec::new();
    loop {
        skip_ws(bytes, pos);
        if *pos >= bytes.len() || bytes[*pos] == b'}' {
            break;
        }
        stmts.push(parse_stmt(bytes, pos)?);
    }
    Ok(stmts)
}

fn collect_slots(
    stmts: &[Stmt],
    slots: &mut HashMap<String, u8>,
    next_offset: &mut u8,
) -> Result<(), String> {
    for stmt in stmts {
        match stmt {
            Stmt::Decl { name, .. } => {
                if slots.contains_key(name) {
                    return Err(format!("变量重复定义: {name}"));
                }
                if *next_offset >= 0x50 {
                    return Err("局部变量过多（局部变量区为 0x20..0x4F）".to_string());
                }
                slots.insert(name.clone(), *next_offset);
                *next_offset += 4;
            }
            Stmt::PtrDecl { name, .. } => {
                if slots.contains_key(name) {
                    return Err(format!("变量重复定义: {name}"));
                }
                if *next_offset + 8 > 0x50 {
                    return Err("局部指针过多".to_string());
                }
                slots.insert(name.clone(), *next_offset);
                PTR_VARS.with(|s| {
                    s.borrow_mut().insert(name.clone());
                });
                *next_offset += 8;
            }
            Stmt::FloatDecl { name, .. } => {
                if slots.contains_key(name) {
                    return Err(format!("变量重复定义: {name}"));
                }
                if *next_offset + 8 > 0x50 {
                    return Err("局部浮点变量过多".to_string());
                }
                slots.insert(name.clone(), *next_offset);
                FLOAT_VARS.with(|s| {
                    s.borrow_mut().insert(name.clone());
                });
                *next_offset += 8;
            }
            Stmt::ArrayDecl { name, dims } => {
                if slots.contains_key(name) {
                    return Err(format!("变量重复定义: {name}"));
                }
                let total = array_total(dims);
                if total == 0 || total > 20 {
                    return Err("数组元素总数必须在 1..20 之间".to_string());
                }
                let bytes = (total * 4) as u8;
                if *next_offset + bytes > 0x50 {
                    return Err("局部数组过大".to_string());
                }
                slots.insert(name.clone(), *next_offset);
                ARRAY_DIMS.with(|m| {
                    m.borrow_mut().insert(name.clone(), dims.clone());
                });
                *next_offset += bytes;
            }
            Stmt::ObjDecl { name, class } => {
                if slots.contains_key(name) {
                    return Err(format!("变量重复定义: {name}"));
                }
                let size = class_def(class).map(|c| c.size).unwrap_or(4);
                if *next_offset + size as u8 > 0x50 {
                    return Err("局部对象过多".to_string());
                }
                slots.insert(name.clone(), *next_offset);
                LOCAL_OBJECTS.with(|o| {
                    o.borrow_mut()
                        .insert(name.clone(), (class.clone(), *next_offset))
                });
                *next_offset += size as u8;
            }
            Stmt::If { then, els, .. } => {
                collect_slots(then, slots, next_offset)?;
                if let Some(else_stmts) = els {
                    collect_slots(else_stmts, slots, next_offset)?;
                }
            }
            Stmt::While { body, .. } => collect_slots(body, slots, next_offset)?,
            Stmt::DoWhile { body, .. } => collect_slots(body, slots, next_offset)?,
            Stmt::Switch { cases, default, .. } => {
                for (_, body) in cases {
                    collect_slots(body, slots, next_offset)?;
                }
                if let Some(body) = default {
                    collect_slots(body, slots, next_offset)?;
                }
            }
            Stmt::For { init, body, .. } => {
                if let Some(init_stmt) = init {
                    collect_slots(std::slice::from_ref(init_stmt.as_ref()), slots, next_offset)?;
                }
                collect_slots(body, slots, next_offset)?;
            }
            Stmt::Block(inner) => collect_slots(inner, slots, next_offset)?,
            _ => {}
        }
    }
    Ok(())
}

fn eval_condition(
    lhs: &str,
    op: &CmpOp,
    rhs: &str,
    values: &HashMap<String, i32>,
    funcs: &FuncTable,
) -> Result<bool, String> {
    let a = eval_with_vars(lhs, values, funcs)?;
    let b = eval_with_vars(rhs, values, funcs)?;
    Ok(match op {
        CmpOp::Lt => a < b,
        CmpOp::Le => a <= b,
        CmpOp::Eq => a == b,
        CmpOp::Ne => a != b,
        CmpOp::Gt => a > b,
        CmpOp::Ge => a >= b,
    })
}

fn take_flow() -> FlowSignal {
    FLOW_SIGNAL.with(|f| {
        let v = f.get();
        f.set(FlowSignal::Normal);
        v
    })
}

fn simulate(
    stmts: &[Stmt],
    values: &mut HashMap<String, i32>,
    funcs: &FuncTable,
) -> Result<Option<i32>, String> {
    for stmt in stmts {
        match stmt {
            Stmt::Decl { name, init } => {
                let value = match init {
                    Some(expr) => eval_with_vars(expr, values, funcs)?,
                    None => 0,
                };
                values.insert(name.clone(), value);
            }
            Stmt::ObjDecl { name, .. } => {
                // 对象本身不是 int：编译期模拟只占位，字段读写模拟为 0。
                values.insert(name.clone(), 0);
            }
            Stmt::PtrDecl { name, .. } => {
                // 指针地址编译期不可知，占位为 0。
                values.insert(name.clone(), 0);
            }
            Stmt::FloatDecl { name, init } => {
                // 浮点值编译期以截断 int 占位，保证控制流模拟不报错。
                let value = match init {
                    Some(expr) => eval_with_vars(expr, values, funcs)?,
                    None => 0,
                };
                values.insert(name.clone(), value);
            }
            Stmt::ArrayDecl { name, dims } => {
                for key in array_element_keys(name, dims) {
                    values.insert(key, 0);
                }
            }
            Stmt::Assign { name, expr } => {
                let value = eval_with_vars(expr, values, funcs)?;
                values.insert(name.clone(), value);
            }
            Stmt::Expr(expr) => {
                // 编译期只验证表达式可解析；puts 等导入函数返回 0。
                let _ = eval_with_vars(expr, values, funcs)?;
            }
            Stmt::Return(expr) => return Ok(Some(eval_with_vars(expr, values, funcs)?)),
            Stmt::Break => {
                FLOW_SIGNAL.with(|f| f.set(FlowSignal::Break));
                return Ok(None);
            }
            Stmt::Continue => {
                FLOW_SIGNAL.with(|f| f.set(FlowSignal::Continue));
                return Ok(None);
            }
            // goto 的真实跳转由运行时代码生成完成；编译期模拟只求兜底值，
            // 这里按 no-op 处理，避免模拟阶段陷入跳转环路。
            Stmt::Label(_) | Stmt::Goto(_) => {}
            Stmt::If {
                lhs,
                op,
                rhs,
                then,
                els,
            } => {
                let taken = eval_condition(lhs, op, rhs, values, funcs)?;
                let mut branch_values = values.clone();
                let result = if taken {
                    simulate(then, &mut branch_values, funcs)?
                } else if let Some(else_stmts) = els {
                    simulate(else_stmts, &mut branch_values, funcs)?
                } else {
                    None
                };
                // 分支内的赋值需回写到外层（模拟值与运行时一致）。
                if taken || els.is_some() {
                    *values = branch_values;
                }
                if result.is_some() {
                    return Ok(result);
                }
                // break/continue 由分支产生时向上传播给最近的循环。
                if FLOW_SIGNAL.with(|f| f.get()) != FlowSignal::Normal {
                    return Ok(None);
                }
            }
            Stmt::While {
                lhs,
                op,
                rhs,
                body,
            } => {
                const MAX_ITERATIONS: usize = 100_000;
                let mut loop_values = values.clone();
                for _ in 0..MAX_ITERATIONS {
                    if !eval_condition(lhs, op, rhs, &loop_values, funcs)? {
                        break;
                    }
                    if let Some(value) = simulate(body, &mut loop_values, funcs)? {
                        *values = loop_values;
                        return Ok(Some(value));
                    }
                    match take_flow() {
                        FlowSignal::Break => break,
                        FlowSignal::Continue | FlowSignal::Normal => {}
                    }
                }
                *values = loop_values;
            }
            Stmt::DoWhile {
                lhs,
                op,
                rhs,
                body,
            } => {
                const MAX_ITERATIONS: usize = 100_000;
                let mut loop_values = values.clone();
                for _ in 0..MAX_ITERATIONS {
                    if let Some(value) = simulate(body, &mut loop_values, funcs)? {
                        *values = loop_values;
                        return Ok(Some(value));
                    }
                    match take_flow() {
                        FlowSignal::Break => break,
                        FlowSignal::Continue | FlowSignal::Normal => {}
                    }
                    if !eval_condition(lhs, op, rhs, &loop_values, funcs)? {
                        break;
                    }
                }
                *values = loop_values;
            }
            Stmt::For {
                init,
                lhs,
                op,
                rhs,
                step,
                body,
            } => {
                const MAX_ITERATIONS: usize = 100_000;
                if let Some(init_stmt) = init {
                    simulate(std::slice::from_ref(init_stmt.as_ref()), values, funcs)?;
                }
                for _ in 0..MAX_ITERATIONS {
                    if !eval_condition(lhs, op, rhs, values, funcs)? {
                        break;
                    }
                    if let Some(value) = simulate(body, values, funcs)? {
                        return Ok(Some(value));
                    }
                    let flow = take_flow();
                    if flow == FlowSignal::Break {
                        break;
                    }
                    // Continue 仍要执行 step。
                    if let Some(step_text) = step {
                        let step_stmt = parse_inline_stmt(step_text)?;
                        simulate(std::slice::from_ref(&step_stmt), values, funcs)?;
                    }
                }
            }
            Stmt::Switch {
                expr,
                cases,
                default,
            } => {
                let key = eval_with_vars(expr, values, funcs)?;
                let chosen = cases
                    .iter()
                    .find(|(val, _)| *val == key)
                    .map(|(_, body)| body)
                    .or(default.as_ref());
                if let Some(body) = chosen {
                    if let Some(value) = simulate(body, values, funcs)? {
                        return Ok(Some(value));
                    }
                    // switch 内的 break 到此为止（被 switch 消费）；continue 向上传播。
                    if FLOW_SIGNAL.with(|f| f.get()) == FlowSignal::Break {
                        FLOW_SIGNAL.with(|f| f.set(FlowSignal::Normal));
                    }
                }
            }
            Stmt::Block(inner) => {
                if let Some(value) = simulate(inner, values, funcs)? {
                    return Ok(Some(value));
                }
                if FLOW_SIGNAL.with(|f| f.get()) != FlowSignal::Normal {
                    return Ok(None);
                }
            }
        }
    }
    Ok(None)
}

/// 编译期模拟时的循环控制流信号（break / continue）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum FlowSignal {
    Normal,
    Break,
    Continue,
}

/// 运行时代码生成时的循环跳转上下文：记录本层循环里 break/continue 待回填的补丁索引。
#[derive(Default)]
struct LoopCtx {
    break_patches: Vec<usize>,
    continue_patches: Vec<usize>,
}

thread_local! {
    /// 编译期模拟函数调用的当前嵌套深度，用来拦截递归。
    static CALL_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// 当前正在编译的源文件是否 C++：供 RtExpr 决定无定义外部调用的名字改编。
    static COMPILING_CPP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// 编译期模拟的 break/continue 信号。
    static FLOW_SIGNAL: std::cell::Cell<FlowSignal> = const { std::cell::Cell::new(FlowSignal::Normal) };
    /// 运行时代码生成的循环跳转栈（内层循环在栈顶）。
    static LOOP_STACK: std::cell::RefCell<Vec<LoopCtx>> = const { std::cell::RefCell::new(Vec::new()) };
    /// 运行时：当前函数已定义的标签名 -> 代码内偏移。
    static LABEL_DEFS: std::cell::RefCell<HashMap<String, usize>> =
        std::cell::RefCell::new(HashMap::new());
    /// 运行时：待回填的 goto 补丁 (标签名, patch 下标)。
    static LABEL_GOTOS: std::cell::RefCell<Vec<(String, usize)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// 当前函数里声明为指针的变量名（用于区分 4 字节 int 与 8 字节地址槽）。
    static PTR_VARS: std::cell::RefCell<HashSet<String>> =
        std::cell::RefCell::new(HashSet::new());
    /// 当前函数里声明的数组维度（按声明顺序，行优先线性化）。
    static ARRAY_DIMS: std::cell::RefCell<HashMap<String, Vec<usize>>> =
        std::cell::RefCell::new(HashMap::new());
    /// 当前函数里声明为 double 的变量名（形参 + 局部变量）。
    static FLOAT_VARS: std::cell::RefCell<HashSet<String>> =
        std::cell::RefCell::new(HashSet::new());
    /// 全局：返回 double 的函数名集合（用于调用点判断结果在 xmm0）。
    static FLOAT_FUNCS: std::cell::RefCell<HashSet<String>> =
        std::cell::RefCell::new(HashSet::new());
    /// 当前正在编译的函数是否返回 double：决定 return 用 xmm0 还是 eax。
    static CURRENT_IS_FLOAT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn compiling_cpp() -> bool {
    COMPILING_CPP.with(|c| c.get())
}

/// 编译期函数调用深度守卫：离开作用域时自动减一。
/// 递归已支持：编译期只对有限深度做常量折叠；超出上限时回退为 0，
/// 不阻断编译（真正的递归由运行时 call rel32 + 独立栈帧完成）。
struct CallDepthGuard {
    too_deep: bool,
}

/// 编译期模拟允许的最大调用深度。超过后返回兜底值 0，避免无限递归。
const MAX_SIM_DEPTH: usize = 512;

impl CallDepthGuard {
    fn enter() -> Self {
        let depth = CALL_DEPTH.with(|d| {
            let next = d.get() + 1;
            d.set(next);
            next
        });
        CallDepthGuard {
            too_deep: depth > MAX_SIM_DEPTH,
        }
    }

    fn too_deep(&self) -> bool {
        self.too_deep
    }
}

impl Drop for CallDepthGuard {
    fn drop(&mut self) {
        CALL_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// 编译期模拟一次函数调用：把实参绑定到形参，模拟函数体，取返回值。
fn call_function(
    name: &str,
    args: &[i32],
    funcs: &FuncTable,
    _depth: usize,
) -> Result<i32, String> {
    let guard = CallDepthGuard::enter();
    // 递归折叠超过上限：返回兜底值 0，编译继续；运行时递归不受此限制。
    if guard.too_deep() {
        return Ok(0);
    }
    let Some(func) = resolve_func(funcs, name, args.len()) else {
        // 外部函数（定义在别的 .obj 里）或实参个数与任何重载都不匹配：
        // 编译期没有函数体可模拟。返回 0 兜底；真正的调用由运行时 call + 链接期
        // 重定位完成，符号是否存在由链接器检查（"未解析的外部符号"）。
        return Ok(0);
    };
    let mut local_values: HashMap<String, i32> = HashMap::new();
    for (param, value) in func.params.iter().zip(args.iter()) {
        local_values.insert(param.clone(), *value);
    }
    let result = simulate(&func.body, &mut local_values, funcs)?;
    Ok(result.unwrap_or(0))
}

/// 代码布局是 [jcc][then][jmp][else]，所以 jcc 要在“条件为假”时跳到 else。
fn inverted_jcc_opcode(op: &CmpOp) -> [u8; 2] {
    match op {
        CmpOp::Lt => [0x0F, 0x8D], // JGE
        CmpOp::Le => [0x0F, 0x8F], // JG
        CmpOp::Eq => [0x0F, 0x85], // JNE
        CmpOp::Ne => [0x0F, 0x84], // JE
        CmpOp::Gt => [0x0F, 0x8E], // JLE
        CmpOp::Ge => [0x0F, 0x8C], // JL
    }
}

/// printf 的实参：整数（已求值并存入栈暂存槽）、字符串字面量、或 double（存 8 字节槽）。
enum PrintfArg {
    Int(u8),
    Str(Vec<u8>),
    Float(u8),
}

/// 解析格式串里的转换说明，返回每个实参是否为浮点（%f/%g/%e）。
/// 跳过 %% 转义；只识别单个转换字符。
fn printf_specifiers(fmt: &[u8]) -> Vec<bool> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < fmt.len() {
        if fmt[i] == 0 {
            break;
        }
        if fmt[i] == b'%' {
            if i + 1 < fmt.len() && fmt[i + 1] == b'%' {
                i += 2;
                continue;
            }
            // 跳过标志/宽度/精度字符，找到转换字符。
            i += 1;
            while i < fmt.len()
                && matches!(fmt[i], b'-' | b'+' | b' ' | b'#' | b'0' | b'1'..=b'9' | b'.')
            {
                i += 1;
            }
            if i < fmt.len() {
                out.push(matches!(fmt[i], b'f' | b'g' | b'e' | b'F' | b'G' | b'E'));
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out
}

#[derive(Copy, Clone)]
enum Reg {
    Eax,
    Ecx,
}

fn mov_imm(out: &mut Vec<u8>, reg: Reg, value: i32) {
    match reg {
        Reg::Eax => out.push(0xB8),
        Reg::Ecx => out.push(0xB9),
    }
    out.extend_from_slice(&value.to_le_bytes());
}

fn load_slot(out: &mut Vec<u8>, reg: Reg, offset: u8) -> Result<(), String> {
    if offset > 0x7F {
        return Err("栈槽偏移过大".to_string());
    }
    match reg {
        Reg::Eax => out.extend_from_slice(&[0x8B, 0x44, 0x24, offset]),
        Reg::Ecx => out.extend_from_slice(&[0x8B, 0x4C, 0x24, offset]),
    }
    Ok(())
}

fn store_slot(out: &mut Vec<u8>, offset: u8) -> Result<(), String> {
    if offset > 0x7F {
        return Err("栈槽偏移过大".to_string());
    }
    out.extend_from_slice(&[0x89, 0x44, 0x24, offset]); // mov [rsp+off], eax
    Ok(())
}

/// 取局部变量地址：lea rax, [rsp+off]（64 位地址进 rax）。
fn lea_slot_rax(out: &mut Vec<u8>, offset: u8) -> Result<(), String> {
    if offset > 0x7F {
        return Err("栈槽偏移过大".to_string());
    }
    out.extend_from_slice(&[0x48, 0x8D, 0x44, 0x24, offset]);
    Ok(())
}

/// 从栈槽加载 64 位指针到 rax：mov rax, [rsp+off]。
fn load_ptr_rax(out: &mut Vec<u8>, offset: u8) -> Result<(), String> {
    if offset > 0x7F {
        return Err("栈槽偏移过大".to_string());
    }
    out.extend_from_slice(&[0x48, 0x8B, 0x44, 0x24, offset]);
    Ok(())
}

/// 把 rax 的 64 位地址存入栈槽：mov [rsp+off], rax。
fn store_ptr_rax(out: &mut Vec<u8>, offset: u8) -> Result<(), String> {
    if offset > 0x7F {
        return Err("栈槽偏移过大".to_string());
    }
    out.extend_from_slice(&[0x48, 0x89, 0x44, 0x24, offset]);
    Ok(())
}

// ---- SSE double 辅助 ----
// xmm0 作为浮点表达式累加器；xmm1 作为暂存。

/// movsd xmm0, [rsp+off] —— 加载 double 局部变量。
fn load_double(out: &mut Vec<u8>, offset: u8) -> Result<(), String> {
    if offset > 0x7F {
        return Err("栈槽偏移过大".to_string());
    }
    out.extend_from_slice(&[0xF2, 0x0F, 0x10, 0x44, 0x24, offset]);
    Ok(())
}

/// movsd [rsp+off], xmm0 —— 保存 double 局部变量。
fn store_double(out: &mut Vec<u8>, offset: u8) -> Result<(), String> {
    if offset > 0x7F {
        return Err("栈槽偏移过大".to_string());
    }
    out.extend_from_slice(&[0xF2, 0x0F, 0x11, 0x44, 0x24, offset]);
    Ok(())
}

/// 把 64 位立即数（double 的位模式）装入 rax 再 movq 到 xmm0。
fn mov_double_imm(out: &mut Vec<u8>, value: f64) {
    out.push(0x48); // REX.W
    out.push(0xB8); // mov rax, imm64
    out.extend_from_slice(&value.to_bits().to_le_bytes());
    out.extend_from_slice(&[0x66, 0x48, 0x0F, 0x6E, 0xC0]); // movq xmm0, rax
}

/// 浮点二元运算：xmm0 = xmm0 op xmm1。
#[derive(Copy, Clone)]
enum FloatArith {
    Add,
    Sub,
    Mul,
    Div,
}

fn emit_float_arith(out: &mut Vec<u8>, op: FloatArith) {
    let opcodes: [u8; 4] = match op {
        FloatArith::Add => [0xF2, 0x0F, 0x58, 0xC5], // addsd xmm0, xmm5
        FloatArith::Sub => [0xF2, 0x0F, 0x5C, 0xC5], // subsd xmm0, xmm5
        FloatArith::Mul => [0xF2, 0x0F, 0x59, 0xC5], // mulsd xmm0, xmm5
        FloatArith::Div => [0xF2, 0x0F, 0x5E, 0xC5], // divsd xmm0, xmm5
    };
    out.extend_from_slice(&opcodes);
}

/// int -> double：cvtsi2sd xmm0, eax（eax 已在低位）。
fn emit_int_to_double(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0xF2, 0x0F, 0x2A, 0xC0]);
}

/// 拆分 `obj.field` / `obj->field` / `this->field`，返回 (对象名, 字段名)。
fn parse_member_ref(text: &str) -> Option<(&str, &str)> {
    if let Some(rest) = text.strip_prefix("this->") {
        if is_ident_name(rest) {
            return Some(("this", rest));
        }
    }
    if let Some((obj, field)) = text.split_once("->") {
        if is_ident_name(obj) && is_ident_name(field) {
            return Some((obj, field));
        }
    }
    if let Some((obj, field)) = text.split_once('.') {
        if is_ident_name(obj) && is_ident_name(field) {
            return Some((obj, field));
        }
    }
    None
}

/// lea rcx, [rsp+offset] —— 局部对象基址（不碰 eax）。
fn lea_rcx_rsp(out: &mut Vec<u8>, offset: u8) -> Result<(), String> {
    if offset > 0x7F {
        return Err("对象栈偏移过大".to_string());
    }
    out.extend_from_slice(&[0x48, 0x8D, 0x4C, 0x24, offset]);
    Ok(())
}

/// 把对象/this 的基址装入 RCX（Microsoft x64 ABI 的隐式 this 参数）。
fn emit_object_base_rcx(out: &mut Vec<u8>, obj: &str) -> Result<(), String> {
    if obj == "this" {
        let off = this_slot().ok_or_else(|| "this 只能在非静态成员函数中使用".to_string())?;
        out.extend_from_slice(&[0x48, 0x8B, 0x4C, 0x24, off]); // mov rcx,[rsp+off]
        Ok(())
    } else {
        let (_, base) = object_info(obj).ok_or_else(|| format!("未定义对象: {obj}"))?;
        lea_rcx_rsp(out, base)
    }
}

/// 把对象字段地址装入 RCX（不碰 eax），供随后的 mov eax,[rcx] / mov [rcx],eax 使用。
fn emit_field_address_rcx(out: &mut Vec<u8>, obj: &str, field: &str) -> Result<(), String> {
    let class = if obj == "this" {
        current_class().ok_or_else(|| "this 只能在非静态成员函数中使用".to_string())?
    } else {
        object_info(obj)
            .map(|(c, _)| c)
            .ok_or_else(|| format!("未定义对象: {obj}"))?
    };
    let offset = field_offset(&class, field)
        .ok_or_else(|| format!("类 {class} 没有字段 {field}"))?;
    if offset > 0x7F {
        return Err("字段偏移过大".to_string());
    }
    emit_object_base_rcx(out, obj)?;
    out.extend_from_slice(&[0x48, 0x83, 0xC1, offset as u8]); // add rcx, imm8
    Ok(())
}

/// 函数 prologue：sub rsp, FRAME_SIZE（imm32 形式）。
fn emit_prologue(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0x48, 0x81, 0xEC]);
    out.extend_from_slice(&FRAME_SIZE.to_le_bytes());
}

/// 函数 epilogue：add rsp, FRAME_SIZE; ret。
fn emit_epilogue(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0x48, 0x81, 0xC4]);
    out.extend_from_slice(&FRAME_SIZE.to_le_bytes());
    out.push(0xC3);
}

/// 把第 index 个参数寄存器（rcx/rdx/r8/r9 的低 32 位）存到 [rsp+offset]。
fn spill_param_reg(out: &mut Vec<u8>, index: usize, offset: u8) -> Result<(), String> {
    if offset > 0x7F {
        return Err("栈槽偏移过大".to_string());
    }
    match index {
        0 => out.extend_from_slice(&[0x89, 0x4C, 0x24, offset]), // mov [rsp+off], ecx
        1 => out.extend_from_slice(&[0x89, 0x54, 0x24, offset]), // mov [rsp+off], edx
        2 => out.extend_from_slice(&[0x44, 0x89, 0x44, 0x24, offset]), // mov [rsp+off], r8d
        3 => out.extend_from_slice(&[0x44, 0x89, 0x4C, 0x24, offset]), // mov [rsp+off], r9d
        _ => return Err("参数寄存器最多 4 个".to_string()),
    }
    Ok(())
}

/// 把第 index 个 XMM 参数寄存器（xmm0..3）的 double 存到 [rsp+offset]。
fn spill_xmm_param(out: &mut Vec<u8>, index: usize, offset: u8) -> Result<(), String> {
    if offset > 0x7F {
        return Err("栈槽偏移过大".to_string());
    }
    let modrm: [u8; 4] = match index {
        0 => [0x44, 0x24, offset, 0], // movsd [rsp+off], xmm0 = F2 0F 11 44 24 off
        1 => [0x4C, 0x24, offset, 0],
        2 => [0x54, 0x24, offset, 0],
        3 => [0x5C, 0x24, offset, 0],
        _ => return Err("XMM 参数寄存器最多 4 个".to_string()),
    };
    out.extend_from_slice(&[0xF2, 0x0F, 0x11, modrm[0], modrm[1], modrm[2]]);
    Ok(())
}

/// 把 [rsp+offset] 加载到第 index 个参数寄存器（ecx/edx/r8d/r9d）。
fn load_param_reg(out: &mut Vec<u8>, index: usize, offset: u8) -> Result<(), String> {
    if offset > 0x7F {
        return Err("栈槽偏移过大".to_string());
    }
    match index {
        0 => out.extend_from_slice(&[0x8B, 0x4C, 0x24, offset]), // mov ecx, [rsp+off]
        1 => out.extend_from_slice(&[0x8B, 0x54, 0x24, offset]), // mov edx, [rsp+off]
        2 => out.extend_from_slice(&[0x44, 0x8B, 0x44, 0x24, offset]), // mov r8d, [rsp+off]
        3 => out.extend_from_slice(&[0x44, 0x8B, 0x4C, 0x24, offset]), // mov r9d, [rsp+off]
        _ => return Err("参数寄存器最多 4 个".to_string()),
    }
    Ok(())
}

/// 把 [rsp+offset] 的 64 位值加载到第 index 个 GP 参数寄存器（rcx/rdx/r8/r9）。
/// Microsoft x64 变参调用要求浮点实参的 64 位 bit pattern 同时出现在对应 GP 寄存器。
fn load_param_reg_64(out: &mut Vec<u8>, index: usize, offset: u8) -> Result<(), String> {
    if offset > 0x7F {
        return Err("栈槽偏移过大".to_string());
    }
    match index {
        0 => out.extend_from_slice(&[0x48, 0x8B, 0x4C, 0x24, offset]), // mov rcx, [rsp+off]
        1 => out.extend_from_slice(&[0x48, 0x8B, 0x54, 0x24, offset]), // mov rdx, [rsp+off]
        2 => out.extend_from_slice(&[0x4C, 0x8B, 0x44, 0x24, offset]), // mov r8, [rsp+off]
        3 => out.extend_from_slice(&[0x4C, 0x8B, 0x4C, 0x24, offset]), // mov r9, [rsp+off]
        _ => return Err("参数寄存器最多 4 个".to_string()),
    }
    Ok(())
}

#[derive(Copy, Clone)]
enum Arith {
    Add,
    Sub,
    Mul,
    BitAnd,
    BitOr,
    BitXor,
}

fn emit_arith(out: &mut Vec<u8>, target: Reg, scratch: Reg, op: Arith) {
    match (op, target, scratch) {
        (Arith::Add, Reg::Eax, Reg::Ecx) => out.extend_from_slice(&[0x01, 0xC8]),
        (Arith::Add, Reg::Ecx, Reg::Eax) => out.extend_from_slice(&[0x01, 0xC1]),
        (Arith::Sub, Reg::Eax, Reg::Ecx) => out.extend_from_slice(&[0x29, 0xC8]),
        (Arith::Sub, Reg::Ecx, Reg::Eax) => out.extend_from_slice(&[0x29, 0xC1]),
        (Arith::Mul, Reg::Eax, Reg::Ecx) => out.extend_from_slice(&[0x0F, 0xAF, 0xC1]),
        (Arith::Mul, Reg::Ecx, Reg::Eax) => out.extend_from_slice(&[0x0F, 0xAF, 0xC8]),
        // 按位运算：eax = eax op ecx
        (Arith::BitAnd, Reg::Eax, Reg::Ecx) => out.extend_from_slice(&[0x21, 0xC8]),
        (Arith::BitOr, Reg::Eax, Reg::Ecx) => out.extend_from_slice(&[0x09, 0xC8]),
        (Arith::BitXor, Reg::Eax, Reg::Ecx) => out.extend_from_slice(&[0x31, 0xC8]),
        _ => unreachable!(),
    }
}

fn emit_neg(out: &mut Vec<u8>, reg: Reg) {
    match reg {
        Reg::Eax => out.extend_from_slice(&[0xF7, 0xD8]),
        Reg::Ecx => out.extend_from_slice(&[0xF7, 0xD9]),
    }
}

/// 按位取反 eax：not eax
fn emit_bit_not(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0xF7, 0xD0]);
}

/// 把 eax 归一化成布尔 0/1：test eax,eax; setne al; movzx eax,al
fn emit_bool_normalize(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0x85, 0xC0]); // test eax, eax
    out.extend_from_slice(&[0x0F, 0x95, 0xC0]); // setne al
    out.extend_from_slice(&[0x0F, 0xB6, 0xC0]); // movzx eax, al
}

/// 由 CmpOp 生成比较并置 eax 为 0/1：cmp eax,ecx（左-右）+ setcc。
/// 进入时 eax=左值，ecx=右值。
fn emit_setcc_cmp(out: &mut Vec<u8>, op: &CmpOp) {
    out.extend_from_slice(&[0x39, 0xC8]); // cmp eax, ecx (eax - ecx)
    let cc: [u8; 3] = match op {
        CmpOp::Lt => [0x0F, 0x9C, 0xC0], // setl al
        CmpOp::Le => [0x0F, 0x9E, 0xC0], // setle al
        CmpOp::Eq => [0x0F, 0x94, 0xC0], // sete al
        CmpOp::Ne => [0x0F, 0x95, 0xC0], // setne al
        CmpOp::Gt => [0x0F, 0x9F, 0xC0], // setg al
        CmpOp::Ge => [0x0F, 0x9D, 0xC0], // setge al
    };
    out.extend_from_slice(&cc);
    out.extend_from_slice(&[0x0F, 0xB6, 0xC0]); // movzx eax, al
}

/// 移位：eax = eax << cl 或 eax >> cl（算术右移 sar）。
fn emit_shift(out: &mut Vec<u8>, left: bool) {
    if left {
        out.extend_from_slice(&[0xD3, 0xE0]); // shl eax, cl
    } else {
        out.extend_from_slice(&[0xD3, 0xF8]); // sar eax, cl
    }
}

/// 有符号除法/取模：edx:eax = 左值符号扩展，idiv ecx，商在 eax / 余数在 edx。
fn emit_idiv(out: &mut Vec<u8>, modulo: bool) {
    out.push(0x99); // cdq: sign-extend eax into edx
    out.extend_from_slice(&[0xF7, 0xF9]); // idiv ecx
    if modulo {
        out.extend_from_slice(&[0x89, 0xD0]); // mov eax, edx
    }
}

/// 运行时表达式代码生成器。所有子表达式结果都约定留在 EAX，
/// 二元运算把左值先存入栈临时槽，再把右值留在 EAX，最后合成——
/// 这样嵌套表达式和函数调用都不会互相破坏寄存器。
struct RtExpr<'a> {
    bytes: &'a [u8],
    pos: usize,
    slots: &'a HashMap<String, u8>,
    funcs: &'a FuncTable,
    patches: &'a mut Vec<Patch>,
    out: &'a mut Vec<u8>,
    temp_next: u8,
    arg_stage_next: u8,
    /// 当前编译单元是否 C++：无定义的外部调用据此决定是否做名字改编。
    is_cpp: bool,
}

impl<'a> RtExpr<'a> {
    fn skip(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip();
        self.bytes.get(self.pos).copied()
    }

    fn eat(&mut self, byte: u8) -> bool {
        self.skip();
        if self.bytes.get(self.pos) == Some(&byte) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// 判断当前位置是否是双字节运算符 a b（跳过空白），不消费。
    fn at2(&mut self, a: u8, b: u8) -> bool {
        self.skip();
        self.bytes.get(self.pos) == Some(&a) && self.bytes.get(self.pos + 1) == Some(&b)
    }

    fn identifier(&mut self) -> Option<String> {
        self.skip();
        let start = self.pos;
        if self.pos < self.bytes.len()
            && (self.bytes[self.pos].is_ascii_alphabetic() || self.bytes[self.pos] == b'_')
        {
            self.pos += 1;
            while self.pos < self.bytes.len()
                && (self.bytes[self.pos].is_ascii_alphanumeric() || self.bytes[self.pos] == b'_')
            {
                self.pos += 1;
            }
            Some(String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned())
        } else {
            None
        }
    }

    /// 读取可能带 `Class::` 作用域链的标识符（如 Math::twice）。
    fn qualified_ident(&mut self) -> Option<String> {
        let mut name = self.identifier()?;
        loop {
            self.skip();
            if self.bytes.get(self.pos) == Some(&b':') && self.bytes.get(self.pos + 1) == Some(&b':') {
                self.pos += 2;
                let part = self.identifier()?;
                name.push_str("::");
                name.push_str(&part);
            } else {
                break;
            }
        }
        Some(name)
    }

    fn number(&mut self) -> Result<i32, String> {
        self.skip();
        let start = self.pos;
        if self.pos + 1 < self.bytes.len()
            && self.bytes[self.pos] == b'0'
            && (self.bytes[self.pos + 1] == b'x' || self.bytes[self.pos + 1] == b'X')
        {
            self.pos += 2;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_hexdigit() {
                self.pos += 1;
            }
            let digits = std::str::from_utf8(&self.bytes[start + 2..self.pos]).unwrap();
            return i32::from_str_radix(digits, 16).map_err(|e| e.to_string());
        }
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        if self.pos == start {
            return Err("期望整数或变量".to_string());
        }
        let digits = std::str::from_utf8(&self.bytes[start..self.pos]).unwrap();
        digits.parse::<i32>().map_err(|e| e.to_string())
    }

    /// 解析双引号字符串字面量，返回解码后的字节（含结尾 NUL）。
    fn string_literal(&mut self) -> Result<Vec<u8>, String> {
        self.skip();
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err("期望字符串字面量".to_string());
        }
        self.pos += 1;
        let mut data = Vec::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                data.push(0); // C 字符串以 NUL 结尾
                return Ok(data);
            }
            if b == b'\\' {
                let e = *self
                    .bytes
                    .get(self.pos)
                    .ok_or_else(|| "字符串转义未结束".to_string())?;
                self.pos += 1;
                data.push(match e {
                    b'n' => b'\n',
                    b't' => b'\t',
                    b'r' => b'\r',
                    b'0' => 0,
                    b'\\' => b'\\',
                    b'"' => b'"',
                    other => other,
                });
            } else {
                data.push(b);
            }
        }
        Err("字符串字面量缺少结尾引号".to_string())
    }

    /// 生成 lea <arg寄存器>,[rip+disp32]；字符串数据由 compile_object 在代码末尾统一追加。
    fn emit_string_arg(&mut self, data: &[u8], index: usize) -> Result<(), String> {
        // ModRM 的 reg 字段：rcx=001, rdx=010, r8=000(REX.R), r9=001(REX.R)
        let opcode: [u8; 3] = match index {
            0 => [0x48, 0x8D, 0x0D], // lea rcx, [rip + disp32]
            1 => [0x48, 0x8D, 0x15], // lea rdx, [rip + disp32]
            2 => [0x4C, 0x8D, 0x05], // lea r8,  [rip + disp32]
            3 => [0x4C, 0x8D, 0x0D], // lea r9,  [rip + disp32]
            _ => return Err("函数参数最多 4 个".to_string()),
        };
        self.out.extend_from_slice(&opcode);
        let imm = self.out.len();
        self.out.extend_from_slice(&[0, 0, 0, 0]);
        self.patches.push(Patch {
            imm_offset: imm,
            target: PatchTarget::StringData(data.to_vec()),
        });
        Ok(())
    }

    fn alloc_temp(&mut self) -> Result<u8, String> {
        let offset = self.temp_next;
        if offset + 4 > ARG_TEMP_BASE {
            return Err("表达式嵌套过深（临时槽耗尽）".to_string());
        }
        self.temp_next += 4;
        Ok(offset)
    }

    fn alloc_arg_stage(&mut self) -> Result<u8, String> {
        let offset = self.arg_stage_next;
        if offset > 0x7C {
            return Err("函数实参过多或嵌套过深（参数暂存槽耗尽）".to_string());
        }
        self.arg_stage_next += 4;
        Ok(offset)
    }

    /// 分配一个 8 字节浮点暂存槽（0x50/0x58/0x60），供 printf 变参 GP 镜像使用。
    fn float_stage(&mut self) -> Result<u8, String> {
        let offset = self.temp_next;
        if offset > 0x60 {
            return Err("浮点实参过多（暂存槽耗尽）".to_string());
        }
        self.temp_next += 8;
        Ok(offset)
    }

    /// 读取一个浮点实参文本（到顶层逗号或右括号），生成 SSE 代码，结果同时放进
    /// 第 xmm_index 个 XMM 寄存器和 save 栈槽（后者供变参 GP 镜像使用）。
    fn emit_float_arg(
        &mut self,
        save: u8,
        xmm_index: usize,
        funcs: &FuncTable,
    ) -> Result<(), String> {
        self.skip();
        let start = self.pos;
        let mut depth = 0i32;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            } else if b == b',' && depth == 0 {
                break;
            }
            self.pos += 1;
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|e| e.to_string())?
            .trim();
        emit_float_expr(text, self.slots, funcs, self.out, self.patches)?;
        if xmm_index > 0 {
            let modrm = 0xC0 | ((xmm_index as u8) << 3); // movsd xmmN, xmm0
            self.out.extend_from_slice(&[0xF2, 0x0F, 0x10, modrm]);
        }
        spill_xmm_param(self.out, xmm_index, save)
    }

    /// 顶层表达式入口：允许逗号表达式 a, b, c（逐个求值，最后值留在 eax）。
    /// 注意函数实参走 expr()（不含逗号），避免把实参分隔符吃掉。
    fn comma(&mut self) -> Result<(), String> {
        self.expr()?;
        while self.eat(b',') {
            self.expr()?;
        }
        Ok(())
    }

    fn expr(&mut self) -> Result<(), String> {
        self.ternary()
    }

    /// 运行时三元 cond ? a : b：cond 为 0 时跳到 else 分支，两个分支互斥执行。
    fn ternary(&mut self) -> Result<(), String> {
        let base = self.temp_next;
        self.log_or()?;
        if !self.eat(b'?') {
            self.temp_next = base;
            return Ok(());
        }
        emit_bool_normalize(self.out); // cond -> 0/1，据 ZF 判断
        // cond==0 -> 跳到 else
        let to_else = self.emit_jump(&[0x0F, 0x84])?; // je rel32
        self.comma()?; // yes 分支（完整表达式，可含逗号/递归三元）
        if !self.eat(b':') {
            return Err("三元运算符缺少 :".to_string());
        }
        let to_end = self.emit_jump(&[0xE9])?; // jmp rel32
        let else_label = self.out.len();
        self.patches[to_else].target = PatchTarget::Local(else_label);
        self.expr()?; // no 分支
        self.patches[to_end].target = PatchTarget::Local(self.out.len());
        self.temp_next = base;
        Ok(())
    }

    /// 生成一个 rel32 跳转占位，返回 patch 索引（目标稍后设为函数内绝对偏移）。
    fn emit_jump(&mut self, opcode: &[u8]) -> Result<usize, String> {
        self.out.extend_from_slice(opcode);
        let imm = self.out.len();
        self.out.extend_from_slice(&[0, 0, 0, 0]);
        let idx = self.patches.len();
        self.patches.push(Patch {
            imm_offset: imm,
            target: PatchTarget::Local(0),
        });
        Ok(idx)
    }

    /// 逻辑或 ||（短路）：仅当确有 || 时才归一化并生成跳转；否则操作数原样留在 eax。
    fn log_or(&mut self) -> Result<(), String> {
        let base = self.temp_next;
        self.log_and()?;
        if !self.at2(b'|', b'|') {
            self.temp_next = base;
            return Ok(());
        }
        emit_bool_normalize(self.out); // 左值归一化为 0/1 后才能据 ZF 判断
        let mut chain: Vec<usize> = Vec::new();
        while self.at2(b'|', b'|') {
            self.pos += 2;
            // 当前项非0 -> 短路，结果为 1
            chain.push(self.emit_jump(&[0x0F, 0x85])?); // jne rel32
            self.log_and()?;
            emit_bool_normalize(self.out); // 右值归一化为 0/1
        }
        // 全部为假：eax 已是最后一项的 0/1；跳过 true 块
        let skip_true = self.emit_jump(&[0xE9])?; // jmp rel32
        let true_label = self.out.len();
        mov_imm(self.out, Reg::Eax, 1);
        for idx in chain {
            self.patches[idx].target = PatchTarget::Local(true_label);
        }
        self.patches[skip_true].target = PatchTarget::Local(self.out.len());
        self.temp_next = base;
        Ok(())
    }

    /// 逻辑与 &&（短路）：仅当确有 && 时才归一化并生成跳转。
    fn log_and(&mut self) -> Result<(), String> {
        let base = self.temp_next;
        self.bit_or()?;
        if !self.at2(b'&', b'&') {
            self.temp_next = base;
            return Ok(());
        }
        emit_bool_normalize(self.out);
        let mut chain: Vec<usize> = Vec::new();
        while self.at2(b'&', b'&') {
            self.pos += 2;
            // 当前项为0 -> 短路，结果为 0
            chain.push(self.emit_jump(&[0x0F, 0x84])?); // je rel32
            self.bit_or()?;
            emit_bool_normalize(self.out);
        }
        // 全部为真：eax 已是最后一项的 0/1；跳过 false 块
        let skip_false = self.emit_jump(&[0xE9])?; // jmp rel32
        let false_label = self.out.len();
        mov_imm(self.out, Reg::Eax, 0);
        for idx in chain {
            self.patches[idx].target = PatchTarget::Local(false_label);
        }
        self.patches[skip_false].target = PatchTarget::Local(self.out.len());
        self.temp_next = base;
        Ok(())
    }

    fn bit_or(&mut self) -> Result<(), String> {
        let temp_base = self.temp_next;
        self.bit_xor()?;
        loop {
            // 双字符 || 由 log_or 处理，这里必须排除，否则会误认成单个 |
            if self.at2(b'|', b'|') || self.peek() != Some(b'|') {
                break;
            }
            self.pos += 1;
            let temp = self.alloc_temp()?;
            store_slot(self.out, temp)?;
            self.bit_xor()?;
            self.out.extend_from_slice(&[0x89, 0xC1]);
            load_slot(self.out, Reg::Eax, temp)?;
            emit_arith(self.out, Reg::Eax, Reg::Ecx, Arith::BitOr);
            self.temp_next = temp;
        }
        self.temp_next = temp_base;
        Ok(())
    }

    fn bit_xor(&mut self) -> Result<(), String> {
        let temp_base = self.temp_next;
        self.bit_and()?;
        loop {
            if self.peek() != Some(b'^') {
                break;
            }
            self.pos += 1;
            let temp = self.alloc_temp()?;
            store_slot(self.out, temp)?;
            self.bit_and()?;
            self.out.extend_from_slice(&[0x89, 0xC1]);
            load_slot(self.out, Reg::Eax, temp)?;
            emit_arith(self.out, Reg::Eax, Reg::Ecx, Arith::BitXor);
            self.temp_next = temp;
        }
        self.temp_next = temp_base;
        Ok(())
    }

    fn bit_and(&mut self) -> Result<(), String> {
        let temp_base = self.temp_next;
        self.equality()?;
        loop {
            if self.at2(b'&', b'&') {
                break;
            }
            if self.peek() != Some(b'&') {
                break;
            }
            self.pos += 1;
            let temp = self.alloc_temp()?;
            store_slot(self.out, temp)?;
            self.equality()?;
            self.out.extend_from_slice(&[0x89, 0xC1]);
            load_slot(self.out, Reg::Eax, temp)?;
            emit_arith(self.out, Reg::Eax, Reg::Ecx, Arith::BitAnd);
            self.temp_next = temp;
        }
        self.temp_next = temp_base;
        Ok(())
    }

    /// 比较层（== !=）：进入时操作数来自 relational，结果 0/1。
    fn equality(&mut self) -> Result<(), String> {
        let temp_base = self.temp_next;
        self.relational()?;
        loop {
            let op = if self.at2(b'=', b'=') {
                Some(CmpOp::Eq)
            } else if self.at2(b'!', b'=') {
                Some(CmpOp::Ne)
            } else {
                None
            };
            let op = match op {
                Some(op) => op,
                None => break,
            };
            self.pos += 2;
            let temp = self.alloc_temp()?;
            store_slot(self.out, temp)?;
            self.relational()?;
            self.out.extend_from_slice(&[0x89, 0xC1]); // mov ecx, eax
            load_slot(self.out, Reg::Eax, temp)?;
            emit_setcc_cmp(self.out, &op);
            self.temp_next = temp;
        }
        self.temp_next = temp_base;
        Ok(())
    }

    /// 关系层（< <= > >=）。
    fn relational(&mut self) -> Result<(), String> {
        let temp_base = self.temp_next;
        self.shift()?;
        loop {
            let op = if self.at2(b'<', b'=') {
                Some(CmpOp::Le)
            } else if self.at2(b'>', b'=') {
                Some(CmpOp::Ge)
            } else if self.peek() == Some(b'<') {
                Some(CmpOp::Lt)
            } else if self.peek() == Some(b'>') {
                Some(CmpOp::Gt)
            } else {
                None
            };
            let op = match op {
                Some(op) => op,
                None => break,
            };
            self.pos += if matches!(op, CmpOp::Le | CmpOp::Ge) { 2 } else { 1 };
            let temp = self.alloc_temp()?;
            store_slot(self.out, temp)?;
            self.shift()?;
            self.out.extend_from_slice(&[0x89, 0xC1]); // mov ecx, eax
            load_slot(self.out, Reg::Eax, temp)?;
            emit_setcc_cmp(self.out, &op);
            self.temp_next = temp;
        }
        self.temp_next = temp_base;
        Ok(())
    }

    /// 移位层（<< >>）。计数用 cl，因此左值存槽后把右值移到 ecx。
    fn shift(&mut self) -> Result<(), String> {
        let temp_base = self.temp_next;
        self.add()?;
        loop {
            let left = if self.at2(b'<', b'<') {
                true
            } else if self.at2(b'>', b'>') {
                false
            } else {
                break;
            };
            self.pos += 2;
            let temp = self.alloc_temp()?;
            store_slot(self.out, temp)?;
            self.add()?;
            self.out.extend_from_slice(&[0x89, 0xC1]); // mov ecx, eax（计数）
            load_slot(self.out, Reg::Eax, temp)?;
            emit_shift(self.out, left);
            self.temp_next = temp;
        }
        self.temp_next = temp_base;
        Ok(())
    }

    fn add(&mut self) -> Result<(), String> {
        // 同一层里的顺序运算复用同一个临时槽：左值合成后该槽已失效。
        let temp_base = self.temp_next;
        self.mul()?;
        loop {
            let op = match self.peek() {
                Some(b'+') => Arith::Add,
                Some(b'-') => Arith::Sub,
                _ => break,
            };
            self.pos += 1;
            let temp = self.alloc_temp()?;
            store_slot(self.out, temp)?;
            self.mul()?;
            self.out.extend_from_slice(&[0x89, 0xC1]);
            load_slot(self.out, Reg::Eax, temp)?;
            emit_arith(self.out, Reg::Eax, Reg::Ecx, op);
            self.temp_next = temp;
        }
        self.temp_next = temp_base;
        Ok(())
    }

    fn mul(&mut self) -> Result<(), String> {
        let temp_base = self.temp_next;
        self.unary()?;
        loop {
            let b = self.peek();
            if b != Some(b'*') && b != Some(b'/') && b != Some(b'%') {
                break;
            }
            self.pos += 1;
            let temp = self.alloc_temp()?;
            store_slot(self.out, temp)?;
            self.unary()?;
            self.out.extend_from_slice(&[0x89, 0xC1]); // mov ecx, eax（右值/除数）
            load_slot(self.out, Reg::Eax, temp)?; // 左值/被除数回到 eax
            match b {
                Some(b'*') => emit_arith(self.out, Reg::Eax, Reg::Ecx, Arith::Mul),
                Some(b'/') => emit_idiv(self.out, false),
                Some(b'%') => emit_idiv(self.out, true),
                _ => unreachable!(),
            }
            self.temp_next = temp;
        }
        self.temp_next = temp_base;
        Ok(())
    }

    /// 解析实参列表 `(a, b, ...)`，每个实参求值后存入独立暂存槽，返回槽偏移列表。
    fn parse_call_args(&mut self, name: &str) -> Result<Vec<u8>, String> {
        if !self.eat(b'(') {
            return Err(format!("函数 {name} 缺少 ("));
        }
        let mut stages = Vec::new();
        if !self.eat(b')') {
            loop {
                self.expr()?; // 实参求值到 eax
                let stage = self.alloc_arg_stage()?;
                store_slot(self.out, stage)?; // 每个实参存入独立暂存槽
                stages.push(stage);
                if self.eat(b',') {
                    continue;
                }
                if self.eat(b')') {
                    break;
                }
                return Err("函数实参后缺少 , 或 )".to_string());
            }
        }
        if stages.len() > 4 {
            return Err(format!(
                "函数 {name} 的实参超过 4 个，Microsoft x64 ABI 最多支持 4 个寄存器参数"
            ));
        }
        Ok(stages)
    }

    /// 按函数表中的定义取链接名；无定义（外部 obj）时按当前语言规则改编。
    fn resolve_link_name(&self, name: &str, argc: usize) -> String {
        if let Some(func) = resolve_func(self.funcs, name, argc) {
            return func.link_name.clone();
        }
        if !self.is_cpp {
            return name.to_string();
        }
        match name.rsplit_once("::") {
            Some((class, method)) => {
                mangle_member(class, method, argc, method_is_static(class, method).unwrap_or(true))
            }
            None => mangle_name(name, argc, true),
        }
    }

    /// 生成 call rel32，目标链接名由链接器/本对象回填。返回值按 ABI 留在 eax。
    fn emit_call(&mut self, link_name: String) -> Result<(), String> {
        self.out.push(0xE8);
        let imm = self.out.len();
        self.out.extend_from_slice(&[0, 0, 0, 0]);
        self.patches.push(Patch {
            imm_offset: imm,
            target: PatchTarget::Function(link_name),
        });
        Ok(())
    }

    /// 解析并生成一次函数调用 name(arg, arg, ...)，结果留在 eax。
    /// 内建 libc 函数（如 puts）通过 IAT 间接调用；其他函数按源码/外部符号生成 call rel32。
    fn function_call(&mut self, name: &str) -> Result<(), String> {
        // 库函数种类来自头文件声明，不再在解析器里硬编码 scanf 等名字。
        match declared_libc(name) {
            Some(LibcKind::StringArg) | Some(LibcKind::Length) => {
                return self.libc_string_call(name)
            }
            Some(LibcKind::Printf) => return self.libc_printf_call(name),
            Some(LibcKind::Scanf) => return self.scanf_call(name),
            Some(LibcKind::Win32) => return self.win32_call(name),
            _ => {}
        }
        if let Some((class, method)) = name.rsplit_once("::") {
            if method_is_static(class, method) == Some(false) {
                return Err(format!(
                    "非静态成员函数 {class}::{method} 必须通过对象调用（或把方法声明为 static）"
                ));
            }
        }
        let stages = self.parse_call_args(name)?;
        for (i, stage) in stages.iter().enumerate() {
            load_param_reg(self.out, i, *stage)?;
        }
        let link_name = self.resolve_link_name(name, stages.len());
        self.emit_call(link_name)
    }

    /// 生成对象上的成员调用 `obj.method(args)`：非静态方法把对象基址作为隐式 this 放进 RCX，
    /// 显式参数顺延到 RDX/R8/R9；静态方法无 this，按普通调用处理。
    fn member_call(&mut self, obj: &str, method: &str) -> Result<(), String> {
        let class = if obj == "this" {
            current_class().ok_or_else(|| "this 只能在非静态成员函数中使用".to_string())?
        } else {
            object_info(obj)
                .map(|(c, _)| c)
                .ok_or_else(|| format!("未定义对象: {obj}"))?
        };
        let full = format!("{class}::{method}");
        let declared_static = method_is_static(&class, method);
        // 类里没声明该方法时（可能定义在别的 .obj）：通过对象调用按非静态处理。
        let is_instance = declared_static.map(|s| !s).unwrap_or(true);
        let stages = self.parse_call_args(&full)?;
        let reg_base = if is_instance { 1 } else { 0 };
        if stages.len() + reg_base > 4 {
            return Err("成员调用参数过多（含 this 最多 4 个寄存器参数）".to_string());
        }
        for (i, stage) in stages.iter().enumerate() {
            load_param_reg(self.out, i + reg_base, *stage)?;
        }
        if is_instance {
            emit_object_base_rcx(self.out, obj)?;
        }
        let link_name = resolve_func(self.funcs, &full, stages.len())
            .map(|f| f.link_name.clone())
            .unwrap_or_else(|| mangle_member(&class, method, stages.len(), !is_instance));
        self.emit_call(link_name)
    }

    /// 生成对 libc 单字符串参数函数（puts）的调用：
    /// lea rcx,[rip+disp32]（指向字符串）→ call qword ptr [rip+disp32]（IAT 槽）。
    fn libc_string_call(&mut self, name: &str) -> Result<(), String> {
        if !self.eat(b'(') {
            return Err("函数调用缺少 (".to_string());
        }
        let data = self.string_literal()?;
        if !self.eat(b')') {
            return Err("puts 只接受一个字符串参数".to_string());
        }
        // 第一个参数（rcx）= 字符串地址
        self.emit_string_arg(&data, 0)?;
        self.emit_iat_call(name)
    }

    /// 生成 printf(const char* fmt, ...) 的调用。
    /// 整数实参先求值存入栈暂存槽；浮点实参直接求值到对应 XMM 寄存器，
    /// 调用前再把 64 位 bit pattern 镜像到对应 GP 寄存器（Microsoft x64 变参规则）。
    fn libc_printf_call(&mut self, name: &str) -> Result<(), String> {
        if !self.eat(b'(') {
            return Err("函数调用缺少 (".to_string());
        }
        let fmt = self.string_literal()?;
        // 从格式串推断每个实参是否为浮点：%f/%g/%e 视为 double。
        let specifiers = printf_specifiers(&fmt);
        let mut args: Vec<PrintfArg> = Vec::new();
        while self.eat(b',') {
            if self.peek() == Some(b'"') {
                args.push(PrintfArg::Str(self.string_literal()?));
            } else {
                let idx = args.len();
                let is_float = specifiers.get(idx).copied().unwrap_or(false);
                if is_float {
                    // 格式串占 arg0，所以第一个浮点实参进 xmm1/rdx。
                    let save = self.float_stage()?;
                    let funcs = self.funcs;
                    self.emit_float_arg(save, idx + 1, funcs)?;
                    args.push(PrintfArg::Float(save));
                } else {
                    self.expr()?;
                    let stage = self.alloc_arg_stage()?;
                    store_slot(self.out, stage)?;
                    args.push(PrintfArg::Int(stage));
                }
            }
        }
        if !self.eat(b')') {
            return Err("printf 实参后缺少 , 或 )".to_string());
        }
        if args.len() > 3 {
            return Err("printf 最多支持格式串 + 3 个实参（Microsoft x64 ABI 寄存器参数上限）".to_string());
        }
        // 格式串最后装入 rcx：整数表达式求值时会把 ecx 当暂存寄存器用。
        self.emit_string_arg(&fmt, 0)?;
        let mut xmm_used = 0usize;
        for (i, arg) in args.iter().enumerate() {
            match arg {
                PrintfArg::Int(stage) => load_param_reg(self.out, i + 1, *stage)?,
                PrintfArg::Str(data) => self.emit_string_arg(data, i + 1)?,
                PrintfArg::Float(save) => {
                    // 值已在 xmm(i+1)；栈槽里的 bit pattern 按变参规则镜像到 GP 寄存器。
                    load_param_reg_64(self.out, i + 1, *save)?;
                    xmm_used += 1;
                }
            }
        }
        // 变参调用：AL = 用到的 XMM 寄存器个数（影响 printf 保存 xmm6..）。
        if xmm_used == 0 {
            self.out.extend_from_slice(&[0x31, 0xC0]); // xor eax, eax
        } else {
            self.out.extend_from_slice(&[0xB0, xmm_used as u8]); // mov al, imm8
        }
        self.emit_iat_call(name)
    }

    /// 生成 scanf("%d", &local) 的调用：
    /// rcx = 格式串，rdx = 局部变量地址，变参调用前 AL=0；
    /// 读入的整数由 msvcrt!scanf 直接写回该变量的栈槽。
    fn scanf_call(&mut self, name: &str) -> Result<(), String> {
        if !self.eat(b'(') {
            return Err("scanf 缺少 (".to_string());
        }
        let fmt = self.string_literal()?;
        if !self.eat(b',') {
            return Err("scanf 需要 &变量名".to_string());
        }
        if !self.eat(b'&') {
            return Err("scanf 第二个参数必须是 &变量名".to_string());
        }
        let var = self
            .identifier()
            .ok_or_else(|| "scanf 缺少变量名".to_string())?;
        let offset = *self
            .slots
            .get(&var)
            .ok_or_else(|| format!("未定义变量: {var}"))?;
        if !self.eat(b')') {
            return Err("scanf 实参后缺少 )".to_string());
        }
        // 格式串最后装入 rcx：表达式求值不会像 printf 那样借用 rcx。
        self.emit_string_arg(&fmt, 0)?;
        // lea rdx, [rsp+offset] —— 局部变量地址作为第二个实参。
        self.out.extend_from_slice(&[0x48, 0x8D, 0x54, 0x24, offset]);
        self.out.extend_from_slice(&[0x31, 0xC0]); // xor eax, eax（变参调用 AL=0）
        self.emit_iat_call(name)
    }

    /// 生成 Win32 API 调用：实参可为字符串字面量或整数表达式，按 Microsoft x64
    /// 顺序放入 RCX/RDX/R8/R9，AL=0（非变参），再经 IAT 间接调用。返回值留在 eax。
    fn win32_call(&mut self, name: &str) -> Result<(), String> {
        if !self.eat(b'(') {
            return Err(format!("函数 {name} 缺少 ("));
        }
        enum Win32Arg {
            Int(u8),
            Str(Vec<u8>),
        }
        let mut args: Vec<Win32Arg> = Vec::new();
        if !self.eat(b')') {
            loop {
                if self.peek() == Some(b'"') {
                    let data = self.string_literal()?;
                    args.push(Win32Arg::Str(data));
                } else {
                    // 整数表达式先求值到 eax 再存入独立暂存槽，避免后续实参借用 rcx。
                    self.expr()?;
                    let stage = self.alloc_arg_stage()?;
                    store_slot(self.out, stage)?;
                    args.push(Win32Arg::Int(stage));
                }
                if self.eat(b',') {
                    continue;
                }
                if self.eat(b')') {
                    break;
                }
                return Err(format!("函数 {name} 实参后缺少 , 或 )"));
            }
        }
        if args.len() > 4 {
            return Err(format!(
                "Win32 函数 {name} 的实参超过 4 个（Microsoft x64 GP 寄存器上限）"
            ));
        }
        // 字符串参数最后装入寄存器：整数表达式求值会借用 ecx 作暂存。
        for (i, arg) in args.iter().enumerate() {
            match arg {
                Win32Arg::Int(stage) => load_param_reg(self.out, i, *stage)?,
                Win32Arg::Str(data) => self.emit_string_arg(data, i)?,
            }
        }
        self.out.extend_from_slice(&[0x31, 0xC0]); // xor eax, eax（非变参 AL=0）
        self.emit_iat_call(name)
    }

    /// call qword ptr [rip + disp32]，disp32 指向链接器分配的 IAT 槽。
    fn emit_iat_call(&mut self, name: &str) -> Result<(), String> {
        self.out.extend_from_slice(&[0xFF, 0x15]);
        let imm = self.out.len();
        self.out.extend_from_slice(&[0, 0, 0, 0]);
        self.patches.push(Patch {
            imm_offset: imm,
            target: PatchTarget::Import(format!("__imp_{name}")),
        });
        Ok(())
    }

    /// 消费 `a[i][j]...` 的全部下标，按行优先算出线性元素下标，结果留在 eax。
    fn emit_array_linear(&mut self, name: &str) -> Result<(), String> {
        let dims = ARRAY_DIMS.with(|m| m.borrow().get(name).cloned())
            .ok_or_else(|| format!("未定义数组: {name}"))?;
        let saved = self.temp_next;
        let linear_slot = 0x74u8; // 独立于表达式临时区，避免下标表达式覆盖
        mov_imm(self.out, Reg::Eax, 0);
        store_slot(self.out, linear_slot)?;
        let mut k = 0usize;
        loop {
            if k >= dims.len() {
                return Err("数组下标过多".to_string());
            }
            self.add()?; // index -> eax
            let stride = array_total(&dims[k + 1..]);
            load_slot(self.out, Reg::Ecx, linear_slot)?;
            if stride > 1 {
                if stride > 0x7F {
                    return Err("数组维度过大".to_string());
                }
                self.out.extend_from_slice(&[0x6B, 0xC9, stride as u8]); // imul ecx, ecx, imm8
            }
            self.out.extend_from_slice(&[0x01, 0xC8]); // add eax, ecx
            store_slot(self.out, linear_slot)?;
            if !self.eat(b']') {
                return Err("数组下标缺少 ]".to_string());
            }
            k += 1;
            if !self.eat(b'[') {
                break;
            }
        }
        if k != dims.len() {
            return Err("数组下标不足".to_string());
        }
        self.temp_next = saved;
        Ok(())
    }

    fn unary(&mut self) -> Result<(), String> {
        if self.eat(b'-') {
            self.unary()?;
            emit_neg(self.out, Reg::Eax);
            return Ok(());
        }
        if self.eat(b'+') {
            return self.unary();
        }
        // 逻辑非 !（排除 !=），按位取反 ~。
        if self.peek() == Some(b'!') && !self.at2(b'!', b'=') {
            self.pos += 1;
            self.unary()?;
            emit_bool_normalize(self.out); // 操作数归一化为 0/1
            // 逻辑非：0 -> 1，非0 -> 0。用 xor eax,1
            self.out.extend_from_slice(&[0x35, 0x01, 0x00, 0x00, 0x00]); // xor eax, 1
            return Ok(());
        }
        if self.eat(b'~') {
            self.unary()?;
            emit_bit_not(self.out);
            return Ok(());
        }
        // 取地址 &x：lea rax,[rsp+off]。结果作为 64 位地址留在 rax。
        if self.peek() == Some(b'&') && !self.at2(b'&', b'&') {
            self.pos += 1;
            let name = self
                .qualified_ident()
                .ok_or_else(|| "取地址缺少变量名".to_string())?;
            let offset = *self
                .slots
                .get(&name)
                .ok_or_else(|| format!("未定义变量: {name}"))?;
            return lea_slot_rax(self.out, offset);
        }
        // 解引用 *p：先取指针值到 rax，再 mov eax,[rax]（读 4 字节 int）。
        if self.eat(b'*') {
            let name = self
                .qualified_ident()
                .ok_or_else(|| "解引用缺少指针名".to_string())?;
            let offset = *self
                .slots
                .get(&name)
                .ok_or_else(|| format!("未定义指针: {name}"))?;
            load_ptr_rax(self.out, offset)?;
            self.out.extend_from_slice(&[0x8B, 0x00]); // mov eax, [rax]
            return Ok(());
        }
        if self.eat(b'(') {
            self.comma()?;
            if !self.eat(b')') {
                return Err("缺少 )".to_string());
            }
            return Ok(());
        }
        if let Some(name) = self.qualified_ident() {
            if name == "true" {
                mov_imm(self.out, Reg::Eax, 1);
                return Ok(());
            }
            if name == "false" {
                mov_imm(self.out, Reg::Eax, 0);
                return Ok(());
            }
            // 成员访问：obj.field / obj->field / this->field，或 obj.method(...)
            let member_sep = if self.eat(b'.') {
                true
            } else {
                self.skip();
                if self.bytes.get(self.pos) == Some(&b'-')
                    && self.bytes.get(self.pos + 1) == Some(&b'>')
                {
                    self.pos += 2;
                    true
                } else {
                    false
                }
            };
            if member_sep {
                let member = self
                    .identifier()
                    .ok_or_else(|| "成员访问缺少成员名".to_string())?;
                if self.peek() == Some(b'(') {
                    return self.member_call(&name, &member);
                }
                emit_field_address_rcx(self.out, &name, &member)?;
                self.out.extend_from_slice(&[0x8B, 0x01]); // mov eax, [rcx]
                return Ok(());
            }
            if self.peek() == Some(b'(') {
                return self.function_call(&name);
            }
            let offset = *self
                .slots
                .get(&name)
                .ok_or_else(|| format!("未定义变量: {name}"))?;
            // 数组下标读取 a[i][j]...：线性下标在 eax，用 [rsp + rax*4 + offset] 取值。
            if self.eat(b'[') {
                self.emit_array_linear(&name)?;
                if offset > 0x7F {
                    return Err("数组基址偏移过大".to_string());
                }
                // mov eax, [rsp + rax*4 + offset]
                // ModRM 44 = mod01 reg=eax rm=SIB；SIB 84 = scale4 index=rax(000) base=rsp(100)
                self.out.extend_from_slice(&[0x8B, 0x44, 0x84, offset]);
                return Ok(());
            }
            return load_slot(self.out, Reg::Eax, offset);
        }
        let value = self.number()?;
        mov_imm(self.out, Reg::Eax, value);
        Ok(())
    }
}

/// 浮点表达式解析/代码生成：结果留在 xmm0。支持 double 字面量、double 变量、
/// int 变量/字面量（隐式 cvtsi2sd）、+ - * /、括号、一元负号，以及返回 double 的函数调用。
struct FloatExpr<'a> {
    bytes: &'a [u8],
    pos: usize,
    slots: &'a HashMap<String, u8>,
    funcs: &'a FuncTable,
    patches: &'a mut Vec<Patch>,
    out: &'a mut Vec<u8>,
    temp_next: u8,
}

impl<'a> FloatExpr<'a> {
    fn skip(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }
    fn peek(&mut self) -> Option<u8> {
        self.skip();
        self.bytes.get(self.pos).copied()
    }
    fn eat(&mut self, byte: u8) -> bool {
        self.skip();
        if self.bytes.get(self.pos) == Some(&byte) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn identifier(&mut self) -> Option<String> {
        self.skip();
        let start = self.pos;
        if self.pos < self.bytes.len()
            && (self.bytes[self.pos].is_ascii_alphabetic() || self.bytes[self.pos] == b'_')
        {
            self.pos += 1;
            while self.pos < self.bytes.len()
                && (self.bytes[self.pos].is_ascii_alphanumeric() || self.bytes[self.pos] == b'_')
            {
                self.pos += 1;
            }
            Some(String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned())
        } else {
            None
        }
    }

    fn expr(&mut self) -> Result<(), String> {
        self.add()
    }

    /// add/mul 层：左值留在 xmm0，右值进 xmm1，合成 xmm0 = xmm0 op xmm1。
    /// 由于 xmm0 会被右值覆盖，左值先存入临时栈槽（8 字节）。
    fn binary_level<F>(&mut self, mut sub: F, op: FloatArith) -> Result<(), String>
    where
        F: FnMut(&mut Self) -> Result<(), String>,
    {
        let base = self.temp_next;
        sub(self)?;
        loop {
            let need = match op {
                FloatArith::Add => {
                    if self.peek() == Some(b'+') {
                        true
                    } else {
                        self.peek() == Some(b'-')
                    }
                }
                FloatArith::Mul => {
                    if self.peek() == Some(b'*') {
                        true
                    } else {
                        self.peek() == Some(b'/')
                    }
                }
                _ => false,
            };
            if !need {
                break;
            }
            let actual = self.bytes[self.pos];
            self.pos += 1;
            let temp = self.temp_next;
            if temp + 8 > 0x70 {
                return Err("浮点表达式嵌套过深（临时槽耗尽）".to_string());
            }
            self.temp_next += 8;
            store_double(self.out, temp)?;
            sub(self)?;
            // xmm5 = 右值, xmm0 = 左值（xmm1..3 留给函数实参，避免互相覆盖）
            self.out.extend_from_slice(&[0xF2, 0x0F, 0x10, 0xE8]); // movsd xmm5, xmm0
            load_double(self.out, temp)?; // xmm0 = 左值
            let real_op = match (op, actual) {
                (FloatArith::Add, b'+') => FloatArith::Add,
                (FloatArith::Add, b'-') => FloatArith::Sub,
                (FloatArith::Mul, b'*') => FloatArith::Mul,
                (FloatArith::Mul, b'/') => FloatArith::Div,
                _ => unreachable!(),
            };
            emit_float_arith(self.out, real_op);
            self.temp_next = temp; // 归还本轮槽
        }
        self.temp_next = base;
        Ok(())
    }

    fn add(&mut self) -> Result<(), String> {
        self.binary_level(|s| s.mul(), FloatArith::Add)
    }

    fn mul(&mut self) -> Result<(), String> {
        self.binary_level(|s| s.unary(), FloatArith::Mul)
    }

    fn unary(&mut self) -> Result<(), String> {
        if self.eat(b'-') {
            self.unary()?;
            self.out.extend_from_slice(&[0xF2, 0x0F, 0x57, 0xED]); // xorpd xmm5, xmm5
            self.out.extend_from_slice(&[0xF2, 0x0F, 0x5C, 0xE8]); // subsd xmm5, xmm0
            self.out.extend_from_slice(&[0x66, 0x0F, 0x28, 0xC5]); // movapd xmm0, xmm5
            return Ok(());
        }
        if self.eat(b'+') {
            return self.unary();
        }
        if self.eat(b'(') {
            self.expr()?;
            if !self.eat(b')') {
                return Err("浮点表达式缺少 )".to_string());
            }
            return Ok(());
        }
        if let Some(name) = self.identifier() {
            if self.peek() == Some(b'(') {
                // 返回 double 的函数调用：复用整数调用生成，结果在 eax，再转 double。
                return self.float_call(&name);
            }
            let offset = *self
                .slots
                .get(&name)
                .ok_or_else(|| format!("未定义变量: {name}"))?;
            let is_float = FLOAT_VARS.with(|s| s.borrow().contains(&name));
            if is_float {
                return load_double(self.out, offset);
            }
            // int 变量 -> double
            load_slot(self.out, Reg::Eax, offset)?;
            emit_int_to_double(self.out);
            return Ok(());
        }
        // 数字：判断有无小数点。
        self.skip();
        let start = self.pos;
        while self.pos < self.bytes.len()
            && (self.bytes[self.pos].is_ascii_digit() || self.bytes[self.pos] == b'.')
        {
            self.pos += 1;
        }
        if self.pos == start {
            return Err("浮点表达式期望数字或变量".to_string());
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos]).unwrap();
        if text.contains('.') {
            let value: f64 = text.parse().map_err(|e| format!("浮点数字无效: {e}"))?;
            mov_double_imm(self.out, value);
        } else {
            let value: i32 = text.parse().map_err(|e| format!("数字无效: {e}"))?;
            mov_imm(self.out, Reg::Eax, value);
            emit_int_to_double(self.out);
        }
        Ok(())
    }

    /// 调用返回 double 的函数：按形参类型把 double 实参送入 XMM0..3、
    /// int 实参送入 RCX/RDX/R8/R9，然后 call。double 返回值留在 xmm0。
    fn float_call(&mut self, name: &str) -> Result<(), String> {
        if !self.eat(b'(') {
            return Err("浮点函数调用缺少 (".to_string());
        }
        // 先记录每个实参的源码区间（按顶层逗号切分，括号内的逗号不切）。
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        self.skip();
        if self.peek() == Some(b')') {
            self.pos += 1;
        } else {
            loop {
                self.skip();
                let start = self.pos;
                let mut depth = 0i32;
                while self.pos < self.bytes.len() {
                    let b = self.bytes[self.pos];
                    if b == b'(' {
                        depth += 1;
                    } else if b == b')' {
                        if depth == 0 {
                            break;
                        }
                        depth -= 1;
                    } else if b == b',' && depth == 0 {
                        break;
                    }
                    self.pos += 1;
                }
                ranges.push((start, self.pos));
                if self.peek() == Some(b',') {
                    self.pos += 1;
                    continue;
                }
                if self.peek() == Some(b')') {
                    self.pos += 1;
                    break;
                }
                return Err("浮点函数调用实参后缺少 , 或 )".to_string());
            }
        }
        let argc = ranges.len();
        if argc > 4 {
            return Err("浮点函数调用参数最多 4 个".to_string());
        }
        let (param_float, ret_float, link) = if let Some(f) = resolve_func(self.funcs, name, argc) {
            (f.param_float.clone(), f.ret_float, f.link_name.clone())
        } else {
            (vec![false; argc], false, name.to_string())
        };

        let mut gp_stages: Vec<(usize, u8)> = Vec::new();
        let mut gp_index = 0usize;
        let mut first_float = false;
        for (i, (start, end)) in ranges.iter().enumerate() {
            let is_float = param_float.get(i).copied().unwrap_or(false);
            if is_float {
                let saved_pos = self.pos;
                self.pos = *start;
                self.expr()?;
                self.skip();
                if self.pos != *end {
                    return Err("浮点调用实参解析不完整".to_string());
                }
                self.pos = saved_pos;
                // Microsoft x64：第 i 个 double 形参走 xmm[i]。
                // arg0 必须暂存到 xmm6，否则后续实参求值会覆盖 xmm0。
                if i == 0 {
                    self.out.extend_from_slice(&[0xF2, 0x0F, 0x10, 0xF0]); // movsd xmm6, xmm0
                    first_float = true;
                } else {
                    let modrm = 0xC0 | ((i as u8) << 3); // movsd xmmN, xmm0
                    self.out.extend_from_slice(&[0xF2, 0x0F, 0x10, modrm]);
                }
            } else {
                let text = std::str::from_utf8(&self.bytes[*start..*end])
                    .map_err(|e| e.to_string())?
                    .trim();
                emit_runtime_expr(text, self.slots, self.funcs, self.out, self.patches)?;
                let stage = ARG_TEMP_BASE.saturating_add((gp_index as u8) * 4);
                if stage > 0x7C {
                    return Err("浮点调用整数实参过多".to_string());
                }
                store_slot(self.out, stage)?;
                gp_stages.push((gp_index, stage));
                gp_index += 1;
            }
        }
        // 整数实参最后统一装入 GP 寄存器，避免表达式求值时把 ecx 当暂存覆盖。
        for (index, stage) in gp_stages {
            load_param_reg(self.out, index, stage)?;
        }
        if first_float {
            self.out.extend_from_slice(&[0xF2, 0x0F, 0x10, 0xC6]); // movsd xmm0, xmm6
        }
        self.out.push(0xE8); // call rel32
        let imm = self.out.len();
        self.out.extend_from_slice(&[0, 0, 0, 0]);
        self.patches.push(Patch {
            imm_offset: imm,
            target: PatchTarget::Function(link),
        });
        if !ret_float {
            emit_int_to_double(self.out); // 未知函数按 int 返回处理：eax -> xmm0
        }
        Ok(())
    }

}

/// 生成浮点表达式代码，结果留在 xmm0。
fn emit_float_expr(
    text: &str,
    slots: &HashMap<String, u8>,
    funcs: &FuncTable,
    out: &mut Vec<u8>,
    patches: &mut Vec<Patch>,
) -> Result<(), String> {
    let mut parser = FloatExpr {
        bytes: text.as_bytes(),
        pos: 0,
        slots,
        funcs,
        patches,
        out,
        temp_next: 0x58,
    };
    parser.expr()?;
    parser.skip();
    if parser.pos != parser.bytes.len() {
        return Err("浮点表达式有无法识别的内容".to_string());
    }
    Ok(())
}

fn emit_runtime_expr(
    text: &str,
    slots: &HashMap<String, u8>,
    funcs: &FuncTable,
    out: &mut Vec<u8>,
    patches: &mut Vec<Patch>,
) -> Result<(), String> {
    let mut parser = RtExpr {
        bytes: text.as_bytes(),
        pos: 0,
        slots,
        funcs,
        patches,
        out,
        temp_next: EXPR_TEMP_BASE,
        arg_stage_next: ARG_TEMP_BASE,
        is_cpp: compiling_cpp(),
    };
    parser.comma()?;
    parser.skip();
    if parser.pos != parser.bytes.len() {
        return Err("表达式有无法识别的内容".to_string());
    }
    Ok(())
}

/// 为多维数组写回计算线性下标，结果留在 eax。
fn emit_array_linear_index(
    indices: &[String],
    dims: &[usize],
    slots: &HashMap<String, u8>,
    funcs: &FuncTable,
    out: &mut Vec<u8>,
    patches: &mut Vec<Patch>,
) -> Result<(), String> {
    if indices.len() != dims.len() {
        return Err(format!(
            "数组下标数量不匹配：需要 {} 个，实际 {} 个",
            dims.len(),
            indices.len()
        ));
    }
    const LINEAR_SLOT: u8 = 0x74;
    mov_imm(out, Reg::Eax, 0);
    store_slot(out, LINEAR_SLOT)?;
    for (k, idx) in indices.iter().enumerate() {
        emit_runtime_expr(idx, slots, funcs, out, patches)?; // idx -> eax
        let stride = array_total(&dims[k + 1..]);
        load_slot(out, Reg::Ecx, LINEAR_SLOT)?;
        if stride > 1 {
            if stride > 0x7F {
                return Err("数组维度过大".to_string());
            }
            out.extend_from_slice(&[0x6B, 0xC9, stride as u8]); // imul ecx, ecx, imm8
        }
        out.extend_from_slice(&[0x01, 0xC8]); // add eax, ecx
        store_slot(out, LINEAR_SLOT)?;
    }
    load_slot(out, Reg::Eax, LINEAR_SLOT)
}

fn gen_stmts(
    stmts: &[Stmt],
    values: &mut HashMap<String, i32>,
    slots: &HashMap<String, u8>,
    funcs: &FuncTable,
    out: &mut Vec<u8>,
    patches: &mut Vec<Patch>,
) -> Result<(), String> {
    for stmt in stmts {
        match stmt {
            Stmt::Decl { name, init } => {
                let offset = *slots
                    .get(name)
                    .ok_or_else(|| format!("未定义变量: {name}"))?;
                match init {
                    Some(expr) => emit_runtime_expr(expr, slots, funcs, out, patches)?,
                    None => mov_imm(out, Reg::Eax, 0),
                }
                store_slot(out, offset)?;
                let value = match init {
                    Some(expr) => eval_with_vars(expr, values, funcs)?,
                    None => 0,
                };
                values.insert(name.clone(), value);
            }
            Stmt::PtrDecl { name, init } => {
                let offset = *slots
                    .get(name)
                    .ok_or_else(|| format!("未定义指针: {name}"))?;
                match init {
                    Some(expr) => {
                        emit_runtime_expr(expr, slots, funcs, out, patches)?;
                        // 取地址表达式把 64 位地址留在 rax，直接存 8 字节。
                        store_ptr_rax(out, offset)?;
                    }
                    None => {
                        mov_imm(out, Reg::Eax, 0);
                        store_ptr_rax(out, offset)?;
                    }
                }
                values.insert(name.clone(), 0);
            }
            Stmt::FloatDecl { name, init } => {
                let offset = *slots
                    .get(name)
                    .ok_or_else(|| format!("未定义浮点变量: {name}"))?;
                match init {
                    Some(expr) => emit_float_expr(expr, slots, funcs, out, patches)?,
                    None => mov_double_imm(out, 0.0),
                }
                store_double(out, offset)?;
                let value = match init {
                    Some(expr) => eval_with_vars(expr, values, funcs)?,
                    None => 0,
                };
                values.insert(name.clone(), value);
            }
            Stmt::ObjDecl { name, class } => {
                let offset = *slots
                    .get(name)
                    .ok_or_else(|| format!("未定义对象: {name}"))?;
                let size = class_def(class).map(|c| c.size).unwrap_or(4);
                for i in 0..(size / 4) {
                    mov_imm(out, Reg::Eax, 0);
                    store_slot(out, offset + (i as u8) * 4)?;
                }
                values.insert(name.clone(), 0);
            }
            Stmt::Assign { name, expr } => {
                // 解引用写 *p = expr：先算值到 eax，取指针到 rcx，写 [rcx]。
                if let Some(ptr_name) = name.strip_prefix('*') {
                    let ptr_name = ptr_name.trim();
                    let poff = *slots
                        .get(ptr_name)
                        .ok_or_else(|| format!("未定义指针: {ptr_name}"))?;
                    emit_runtime_expr(expr, slots, funcs, out, patches)?;
                    // rax 与 eax 同一寄存器：先保存值，再加载指针到 rcx，最后写回。
                    const DEREF_SCRATCH: u8 = 0x70;
                    store_slot(out, DEREF_SCRATCH)?;
                    load_ptr_rax(out, poff)?; // rax = 指针地址
                    out.extend_from_slice(&[0x48, 0x89, 0xC1]); // mov rcx, rax
                    load_slot(out, Reg::Eax, DEREF_SCRATCH)?; // eax = 值
                    out.extend_from_slice(&[0x89, 0x01]); // mov [rcx], eax
                    values.insert(name.clone(), eval_with_vars(expr, values, funcs)?);
                    continue;
                }
                // 指针变量赋值 p = &x：取地址表达式已把 64 位地址留在 rax。
                if PTR_VARS.with(|s| s.borrow().contains(name)) {
                    let offset = *slots
                        .get(name)
                        .ok_or_else(|| format!("未定义指针: {name}"))?;
                    emit_runtime_expr(expr, slots, funcs, out, patches)?;
                    store_ptr_rax(out, offset)?;
                    values.insert(name.clone(), 0);
                    continue;
                }
                // double 变量赋值：用 SSE 表达式，结果存 8 字节。
                if FLOAT_VARS.with(|s| s.borrow().contains(name)) {
                    let offset = *slots
                        .get(name)
                        .ok_or_else(|| format!("未定义浮点变量: {name}"))?;
                    emit_float_expr(expr, slots, funcs, out, patches)?;
                    store_double(out, offset)?;
                    values.insert(name.clone(), eval_with_vars(expr, values, funcs)?);
                    continue;
                }
                // 数组下标写 a[i][j]... = expr：下标可为运行时表达式。
                if let Some((arr, indices)) = parse_subscript_lvalue(name) {
                    let dims = ARRAY_DIMS.with(|m| m.borrow().get(&arr).cloned())
                        .ok_or_else(|| format!("未定义数组: {arr}"))?;
                    let base = *slots
                        .get(&arr)
                        .ok_or_else(|| format!("未定义数组: {arr}"))?;
                    if base > 0x7F {
                        return Err("数组基址偏移过大".to_string());
                    }
                    const VALUE_SCRATCH: u8 = 0x70;
                    emit_runtime_expr(expr, slots, funcs, out, patches)?;
                    store_slot(out, VALUE_SCRATCH)?; // 先保存值，避免下标计算覆盖 eax
                    emit_array_linear_index(&indices, &dims, slots, funcs, out, patches)?;
                    load_slot(out, Reg::Ecx, VALUE_SCRATCH)?;
                    out.extend_from_slice(&[0x89, 0x4C, 0x84, base]); // mov [rsp+rax*4+base], ecx

                    let mut key = arr.clone();
                    for idx in &indices {
                        let v = eval_with_vars(idx, values, funcs).unwrap_or(0);
                        key.push_str(&format!("[{v}]"));
                    }
                    let value = eval_with_vars(expr, values, funcs).unwrap_or(0);
                    values.insert(key, value);
                    continue;
                }
                if let Some((obj, field)) = parse_member_ref(name) {
                    // 先算值到 eax，再取字段地址到 rcx（不破坏 eax），最后写回。
                    emit_runtime_expr(expr, slots, funcs, out, patches)?;
                    emit_field_address_rcx(out, obj, field)?;
                    out.extend_from_slice(&[0x89, 0x01]); // mov [rcx], eax
                } else {
                    let offset = *slots
                        .get(name)
                        .ok_or_else(|| format!("未定义变量: {name}"))?;
                    emit_runtime_expr(expr, slots, funcs, out, patches)?;
                    store_slot(out, offset)?;
                }
                let value = eval_with_vars(expr, values, funcs)?;
                values.insert(name.clone(), value);
            }
            Stmt::Expr(expr) => {
                // 表达式语句：生成运行时调用（如 puts），结果丢弃。
                emit_runtime_expr(expr, slots, funcs, out, patches)?;
            }
            Stmt::Return(expr) => {
                if CURRENT_IS_FLOAT.with(|c| c.get()) {
                    emit_float_expr(expr, slots, funcs, out, patches)?;
                } else {
                    emit_runtime_expr(expr, slots, funcs, out, patches)?;
                }
                emit_epilogue(out);
            }
            Stmt::Label(name) => {
                // 记录标签在当前函数代码中的偏移，供 goto 回填。
                LABEL_DEFS.with(|m| {
                    m.borrow_mut().insert(name.clone(), out.len());
                });
            }
            Stmt::Goto(name) => {
                // 生成 jmp rel32 占位，函数生成结束后按标签名统一回填。
                out.push(0xE9);
                let imm = out.len();
                out.extend_from_slice(&[0, 0, 0, 0]);
                let idx = patches.len();
                patches.push(Patch {
                    imm_offset: imm,
                    target: PatchTarget::Local(0),
                });
                LABEL_GOTOS.with(|g| g.borrow_mut().push((name.clone(), idx)));
            }
            Stmt::Break | Stmt::Continue => {
                // 生成一条 jmp rel32 占位，稍后由最近的循环回填目标。
                out.push(0xE9);
                let imm = out.len();
                out.extend_from_slice(&[0, 0, 0, 0]);
                let idx = patches.len();
                patches.push(Patch {
                    imm_offset: imm,
                    target: PatchTarget::Local(0),
                });
                let is_break = matches!(stmt, Stmt::Break);
                LOOP_STACK.with(|stack| {
                    let mut stack = stack.borrow_mut();
                    if let Some(ctx) = stack.last_mut() {
                        if is_break {
                            ctx.break_patches.push(idx);
                        } else {
                            ctx.continue_patches.push(idx);
                        }
                    }
                });
                // 不在任何循环里：jmp 目标保持 0，等同跳到函数开头（视为 misuse）；
                // 由 parse 层之外的语义检查兜底，这里不额外报错以保持简单。
            }
            Stmt::If {
                lhs,
                op,
                rhs,
                then,
                els,
            } => {
                emit_runtime_expr(lhs, slots, funcs, out, patches)?;
                out.push(0x89); // mov ecx, eax（左值）——右值随后进 eax
                out.push(0xC1);
                emit_runtime_expr(rhs, slots, funcs, out, patches)?;
                out.extend_from_slice(&[0x39, 0xC1]); // cmp ecx, eax  (lhs - rhs)
                out.extend_from_slice(&inverted_jcc_opcode(op)); // 条件为假时跳走

                let cond_imm = out.len();
                out.extend_from_slice(&[0, 0, 0, 0]);
                let cond_idx = patches.len();
                patches.push(Patch {
                    imm_offset: cond_imm,
                    target: PatchTarget::Local(0),
                });

                let mut then_values = values.clone();
                gen_stmts(then, &mut then_values, slots, funcs, out, patches)?;

                let jmp_idx = if els.is_some() {
                    out.push(0xE9); // jmp rel32
                    let imm = out.len();
                    out.extend_from_slice(&[0, 0, 0, 0]);
                    let idx = patches.len();
                    patches.push(Patch {
                        imm_offset: imm,
                        target: PatchTarget::Local(0),
                    });
                    Some(idx)
                } else {
                    None
                };

                let else_start = out.len();
                patches[cond_idx].target = PatchTarget::Local(else_start);

                if let Some(else_stmts) = els {
                    let mut else_values = values.clone();
                    gen_stmts(else_stmts, &mut else_values, slots, funcs, out, patches)?;
                }

                let end = out.len();
                if let Some(idx) = jmp_idx {
                    patches[idx].target = PatchTarget::Local(end);
                } else {
                    patches[cond_idx].target = PatchTarget::Local(end);
                }
            }
            Stmt::While {
                lhs,
                op,
                rhs,
                body,
            } => {
                LOOP_STACK.with(|s| s.borrow_mut().push(LoopCtx::default()));
                let loop_start = out.len();
                emit_runtime_expr(lhs, slots, funcs, out, patches)?;
                out.extend_from_slice(&[0x89, 0xC1]); // mov ecx, eax
                emit_runtime_expr(rhs, slots, funcs, out, patches)?;
                out.extend_from_slice(&[0x39, 0xC1]); // cmp ecx, eax
                out.extend_from_slice(&inverted_jcc_opcode(op)); // 条件为假时跳走

                let cond_imm = out.len();
                out.extend_from_slice(&[0, 0, 0, 0]);
                let cond_idx = patches.len();
                patches.push(Patch {
                    imm_offset: cond_imm,
                    target: PatchTarget::Local(0),
                });

                let mut body_values = values.clone();
                gen_stmts(body, &mut body_values, slots, funcs, out, patches)?;

                out.push(0xE9); // jmp loop_start
                let back_imm = out.len();
                out.extend_from_slice(&[0, 0, 0, 0]);
                patches.push(Patch {
                    imm_offset: back_imm,
                    target: PatchTarget::Local(loop_start),
                });

                let loop_end = out.len();
                patches[cond_idx].target = PatchTarget::Local(loop_end);
                let ctx = LOOP_STACK.with(|s| s.borrow_mut().pop().unwrap_or_default());
                for idx in ctx.break_patches {
                    patches[idx].target = PatchTarget::Local(loop_end);
                }
                for idx in ctx.continue_patches {
                    patches[idx].target = PatchTarget::Local(loop_start);
                }
            }
            Stmt::DoWhile {
                lhs,
                op,
                rhs,
                body,
            } => {
                LOOP_STACK.with(|s| s.borrow_mut().push(LoopCtx::default()));
                let body_start = out.len();
                let mut body_values = values.clone();
                gen_stmts(body, &mut body_values, slots, funcs, out, patches)?;

                // continue 跳到条件判断处；条件为假时退出
                let cond_label = out.len();
                emit_runtime_expr(lhs, slots, funcs, out, patches)?;
                out.extend_from_slice(&[0x89, 0xC1]); // mov ecx, eax
                emit_runtime_expr(rhs, slots, funcs, out, patches)?;
                out.extend_from_slice(&[0x39, 0xC1]); // cmp ecx, eax
                // 条件为真时回跳 body_start：用 inverted jcc 跳到结束
                out.extend_from_slice(&inverted_jcc_opcode(op));
                let cond_imm = out.len();
                out.extend_from_slice(&[0, 0, 0, 0]);
                let cond_idx = patches.len();
                patches.push(Patch {
                    imm_offset: cond_imm,
                    target: PatchTarget::Local(0),
                });

                out.push(0xE9); // jmp body_start
                let back_imm = out.len();
                out.extend_from_slice(&[0, 0, 0, 0]);
                patches.push(Patch {
                    imm_offset: back_imm,
                    target: PatchTarget::Local(body_start),
                });

                let loop_end = out.len();
                patches[cond_idx].target = PatchTarget::Local(loop_end);
                let ctx = LOOP_STACK.with(|s| s.borrow_mut().pop().unwrap_or_default());
                for idx in ctx.break_patches {
                    patches[idx].target = PatchTarget::Local(loop_end);
                }
                for idx in ctx.continue_patches {
                    patches[idx].target = PatchTarget::Local(cond_label);
                }
            }
            Stmt::For {
                init,
                lhs,
                op,
                rhs,
                step,
                body,
            } => {
                LOOP_STACK.with(|s| s.borrow_mut().push(LoopCtx::default()));
                if let Some(init_stmt) = init {
                    gen_stmts(
                        std::slice::from_ref(init_stmt.as_ref()),
                        values,
                        slots,
                        funcs,
                        out,
                        patches,
                    )?;
                }

                let loop_start = out.len();
                emit_runtime_expr(lhs, slots, funcs, out, patches)?;
                out.extend_from_slice(&[0x89, 0xC1]); // mov ecx, eax
                emit_runtime_expr(rhs, slots, funcs, out, patches)?;
                out.extend_from_slice(&[0x39, 0xC1]); // cmp ecx, eax
                out.extend_from_slice(&inverted_jcc_opcode(op)); // 条件为假时跳走

                let cond_imm = out.len();
                out.extend_from_slice(&[0, 0, 0, 0]);
                let cond_idx = patches.len();
                patches.push(Patch {
                    imm_offset: cond_imm,
                    target: PatchTarget::Local(0),
                });

                let mut body_values = values.clone();
                gen_stmts(body, &mut body_values, slots, funcs, out, patches)?;

                // continue 跳到 step 处；step 可能为空，此时 step_label 即回跳点。
                let step_label = out.len();
                if let Some(step_text) = step {
                    let step_stmt = parse_inline_stmt(step_text)?;
                    gen_stmts(
                        std::slice::from_ref(&step_stmt),
                        &mut body_values,
                        slots,
                        funcs,
                        out,
                        patches,
                    )?;
                }

                out.push(0xE9); // jmp loop_start
                let back_imm = out.len();
                out.extend_from_slice(&[0, 0, 0, 0]);
                patches.push(Patch {
                    imm_offset: back_imm,
                    target: PatchTarget::Local(loop_start),
                });

                let loop_end = out.len();
                patches[cond_idx].target = PatchTarget::Local(loop_end);
                let ctx = LOOP_STACK.with(|s| s.borrow_mut().pop().unwrap_or_default());
                for idx in ctx.break_patches {
                    patches[idx].target = PatchTarget::Local(loop_end);
                }
                for idx in ctx.continue_patches {
                    patches[idx].target = PatchTarget::Local(step_label);
                }
            }
            Stmt::Switch {
                expr,
                cases,
                default,
            } => {
                LOOP_STACK.with(|s| s.borrow_mut().push(LoopCtx::default()));
                const KEY_SLOT: u8 = 0x78;
                // 计算 switch 表达式并存槽
                emit_runtime_expr(expr, slots, funcs, out, patches)?;
                store_slot(out, KEY_SLOT)?;

                // 为每个 case 生成一个 je rel32 跳到其 body
                let mut case_jumps: Vec<usize> = Vec::new();
                for (val, _) in cases.iter() {
                    load_slot(out, Reg::Eax, KEY_SLOT)?; // eax = key
                    mov_imm(out, Reg::Ecx, *val); // ecx = case 常量
                    out.extend_from_slice(&[0x39, 0xC8]); // cmp eax, ecx
                    out.extend_from_slice(&[0x0F, 0x84]); // je rel32
                    let imm = out.len();
                    out.extend_from_slice(&[0, 0, 0, 0]);
                    let idx = patches.len();
                    patches.push(Patch {
                        imm_offset: imm,
                        target: PatchTarget::Local(0),
                    });
                    case_jumps.push(idx);
                }

                // 无匹配：始终生成一条跳走，避免落入第一个 case body。
                // 有 default 时目标稍后设为 default 入口，否则设为 switch_end。
                out.push(0xE9); // jmp rel32
                let imm = out.len();
                out.extend_from_slice(&[0, 0, 0, 0]);
                let no_match_idx = patches.len();
                patches.push(Patch {
                    imm_offset: imm,
                    target: PatchTarget::Local(0),
                });

                // 生成各 case body，记录入口地址并回填 je；末尾统一 jmp end（隐式 break）
                let mut body_end_jumps: Vec<usize> = Vec::new();
                for (idx, (_, body)) in cases.iter().enumerate() {
                    let entry = out.len();
                    patches[case_jumps[idx]].target = PatchTarget::Local(entry);
                    let mut body_values = values.clone();
                    gen_stmts(body, &mut body_values, slots, funcs, out, patches)?;
                    out.push(0xE9); // jmp end
                    let imm = out.len();
                    out.extend_from_slice(&[0, 0, 0, 0]);
                    let jidx = patches.len();
                    patches.push(Patch {
                        imm_offset: imm,
                        target: PatchTarget::Local(0),
                    });
                    body_end_jumps.push(jidx);
                }

                // default body
                if let Some(def) = default {
                    patches[no_match_idx].target = PatchTarget::Local(out.len());
                    let mut body_values = values.clone();
                    gen_stmts(def, &mut body_values, slots, funcs, out, patches)?;
                    out.push(0xE9); // jmp end
                    let imm = out.len();
                    out.extend_from_slice(&[0, 0, 0, 0]);
                    let jidx = patches.len();
                    patches.push(Patch {
                        imm_offset: imm,
                        target: PatchTarget::Local(0),
                    });
                    body_end_jumps.push(jidx);
                }

                let switch_end = out.len();
                if default.is_none() {
                    patches[no_match_idx].target = PatchTarget::Local(switch_end);
                }
                for idx in body_end_jumps {
                    patches[idx].target = PatchTarget::Local(switch_end);
                }
                let ctx = LOOP_STACK.with(|s| s.borrow_mut().pop().unwrap_or_default());
                for idx in ctx.break_patches {
                    patches[idx].target = PatchTarget::Local(switch_end);
                }
                // switch 内的 continue 没有意义（不是循环），若出现则忽略目标。
            }
            Stmt::ArrayDecl { name, dims } => {
                let base = *slots
                    .get(name)
                    .ok_or_else(|| format!("未定义数组: {name}"))?;
                // 多维数组按行优先线性化，栈上连续清零。
                for i in 0..array_total(dims) {
                    mov_imm(out, Reg::Eax, 0);
                    store_slot(out, base + (i as u8) * 4)?;
                }
                for key in array_element_keys(name, dims) {
                    values.insert(key, 0);
                }
            }
            Stmt::Block(inner) => {
                gen_stmts(inner, values, slots, funcs, out, patches)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
fn apply_patches(code: &mut [u8], patches: &[Patch], func_offsets: &HashMap<String, usize>) {
    for patch in patches {
        let target_offset = match &patch.target {
            PatchTarget::Local(offset) => *offset,
            PatchTarget::Function(name) => func_offsets.get(name).copied().unwrap_or(0),
            PatchTarget::Import(_) | PatchTarget::StringData(_) => 0, // 测试辅助函数不处理
        };
        let displacement = target_offset as i64 - (patch.imm_offset + 4) as i64;
        let bytes = (displacement as i32).to_le_bytes();
        code[patch.imm_offset..patch.imm_offset + 4].copy_from_slice(&bytes);
    }
}

/// 编译单个函数：prologue → 形参 spill → 函数体 → 兜底 epilogue。
/// 返回模拟执行得到的返回值（用于日志与兜底出口）。
fn compile_function(
    func: &FunctionDef,
    funcs: &FuncTable,
    out: &mut Vec<u8>,
    global_patches: &mut Vec<Patch>,
) -> Result<i32, String> {
    emit_prologue(out);

    // 每个函数独占一组对象/this 上下文；thread_local 在编译期单线程顺序使用。
    set_local_objects(HashMap::new());
    THIS_SLOT.with(|s| s.set(None));
    CURRENT_CLASS.with(|c| *c.borrow_mut() = func.class_name.clone());
    LABEL_DEFS.with(|m| m.borrow_mut().clear());
    LABEL_GOTOS.with(|g| g.borrow_mut().clear());
    PTR_VARS.with(|s| s.borrow_mut().clear());
    ARRAY_DIMS.with(|s| s.borrow_mut().clear());
    FLOAT_VARS.with(|s| s.borrow_mut().clear());
    CURRENT_IS_FLOAT.with(|c| c.set(func.ret_float));

    // 局部变量与形参统一分配栈槽，从 shadow space 之后开始。
    let mut slots = HashMap::new();
    let mut next_offset = SHADOW_END;
    let is_instance = func.class_name.is_some() && !func.is_static;
    if is_instance {
        // Microsoft x64：非静态成员函数的 this 走 RCX，占 8 字节存完整 64 位地址。
        let off = next_offset;
        out.extend_from_slice(&[0x48, 0x89, 0x4C, 0x24, off]); // mov [rsp+off], rcx
        slots.insert("this".to_string(), off);
        THIS_SLOT.with(|s| s.set(Some(off)));
        next_offset += 8;
    }
    let param_reg_base = if is_instance { 1 } else { 0 };
    for (index, param) in func.params.iter().enumerate() {
        if slots.contains_key(param) {
            return Err(format!("形参重复: {param}"));
        }
        let is_float = func.param_float.get(index).copied().unwrap_or(false);
        if is_float {
            spill_xmm_param(out, index, next_offset)?; // xmm0..3 -> 8 字节槽
            FLOAT_VARS.with(|s| {
                s.borrow_mut().insert(param.clone());
            });
            slots.insert(param.clone(), next_offset);
            next_offset += 8;
        } else {
            spill_param_reg(out, index + param_reg_base, next_offset)?; // rcx/rdx/r8/r9
            slots.insert(param.clone(), next_offset);
            next_offset += 4;
        }
    }
    collect_slots(&func.body, &mut slots, &mut next_offset)?;

    // 编译期模拟：形参初始为 0，求出兜底返回值（每个函数都有 return 时不生效）。
    let mut sim_values = HashMap::new();
    for param in &func.params {
        sim_values.insert(param.clone(), 0);
    }
    let return_value = simulate(&func.body, &mut sim_values, funcs)?.unwrap_or(0);

    // 代码生成阶段也需要形参/局部变量的编译期值（如 `this->x = this->x + 参数`）。
    let mut values = sim_values.clone();
    gen_stmts(&func.body, &mut values, &slots, funcs, out, global_patches)?;

    // 回填本函数所有 goto：按标签名查定义偏移，未定义则报错。
    let gotos = LABEL_GOTOS.with(|g| std::mem::take(&mut *g.borrow_mut()));
    for (name, idx) in gotos {
        let target = LABEL_DEFS.with(|m| m.borrow().get(&name).copied());
        let target = target.ok_or_else(|| format!("goto 指向未定义的标签: {name}"))?;
        global_patches[idx].target = PatchTarget::Local(target);
    }

    // 兜底出口：正常落到函数末尾时返回模拟得到的值。
    mov_imm(out, Reg::Eax, return_value);
    emit_epilogue(out);
    Ok(return_value)
}

/// 把单个源文件编译成可重定位的 COFF 对象。
/// - 本文件定义的函数：写入 .text，登记为「已定义」符号（section=1）。
/// - 函数内局部跳转（Local patch）：偏移在本对象内已知，直接回填。
/// - 跨函数调用（Function patch）：目标地址未知，生成 REL32 重定位记录，
///   若目标不在本文件定义，则登记为「未定义外部」符号（section=0），交给链接器解析。
/// global_funcs 汇总所有源文件的函数，用于编译期模拟求返回值；跨文件可见性由链接器保证。
fn compile_object(source: &str, global_funcs: &FuncTable, is_cpp: bool) -> Result<CoffObject, String> {
    COMPILING_CPP.with(|c| c.set(is_cpp));
    let func_list = if is_cpp {
        parse_functions_cpp(source)?
    } else {
        parse_functions(source)?
    };
    if func_list.is_empty() {
        return Err("源码里没有函数定义".to_string());
    }

    let mut obj = CoffObject::default();
    let mut patches = Vec::new();

    for func in &func_list {
        let offset = obj.text.len();
        obj.symbols.push(ObjSymbol {
            name: func.link_name.clone(),
            value: offset,
            section: 1,
            external: true,
        });
        compile_function(func, global_funcs, &mut obj.text, &mut patches)?;
    }

    // 所有函数代码已生成，函数入口偏移现在都已知。
    let local_offsets: HashMap<String, usize> = obj
        .symbols
        .iter()
        .filter(|s| s.section == 1)
        .map(|s| (s.name.clone(), s.value))
        .collect();
    let defined: HashSet<String> = local_offsets.keys().cloned().collect();

    for patch in patches {
        let place = patch.imm_offset;
        match patch.target {
            PatchTarget::Local(target) => {
                // 对象内局部跳转：直接按本对象代码偏移回填。
                let disp = target as i64 - (place + 4) as i64;
                obj.text[place..place + 4].copy_from_slice(&(disp as i32).to_le_bytes());
            }
            PatchTarget::Function(name) => {
                // 跨函数 call：本文件内的可直接回填，跨文件的留重定位给链接器。
                if let Some(&target) = local_offsets.get(&name) {
                    let disp = target as i64 - (place + 4) as i64;
                    obj.text[place..place + 4].copy_from_slice(&(disp as i32).to_le_bytes());
                } else {
                    if !defined.contains(&name)
                        && !obj.symbols.iter().any(|s| s.name == name)
                    {
                        obj.symbols.push(ObjSymbol {
                            name: name.clone(),
                            value: 0,
                            section: 0,
                            external: true,
                        });
                    }
                    obj.relocs.push(ObjReloc {
                        offset: place,
                        symbol: name,
                        kind: RelocKind::Code,
                    });
                }
            }
            PatchTarget::Import(name) => {
                // IAT 调用：登记 __imp_xxx 未定义符号，生成 IAT 重定位。
                if !obj.symbols.iter().any(|s| s.name == name) {
                    obj.symbols.push(ObjSymbol {
                        name: name.clone(),
                        value: 0,
                        section: 0,
                        external: true,
                    });
                }
                obj.relocs.push(ObjReloc {
                    offset: place,
                    symbol: name,
                    kind: RelocKind::Iat,
                });
            }
            PatchTarget::StringData(data) => {
                // 字符串数据统一追加到对象代码末尾，避免 CPU 顺序执行到数据字节。
                let str_offset = obj.text.len();
                obj.text.extend_from_slice(&data);
                let disp = str_offset as i64 - (place + 4) as i64;
                obj.text[place..place + 4].copy_from_slice(&(disp as i32).to_le_bytes());
            }
        }
    }

    Ok(obj)
}

#[cfg(test)]
fn compile_body_for_test(body: &str, out: &mut Vec<u8>) -> Result<i32, String> {
    let main_func = FunctionDef {
        name: "main".to_string(),
        params: Vec::new(),
        body: parse_stmts(body.as_bytes(), &mut 0usize)?,
        ret_float: false,
        param_float: Vec::new(),
        link_name: "main".to_string(),
        is_static: true,
        class_name: None,
    };
    let mut funcs: FuncTable = HashMap::new();
    funcs.insert("main".to_string(), vec![main_func.clone()]);
    let mut patches = Vec::new();
    let value = compile_function(&main_func, &funcs, out, &mut patches)?;
    let mut offsets = HashMap::new();
    offsets.insert("main".to_string(), 0usize);
    apply_patches(out, &patches, &offsets);
    Ok(value)
}

/// 链接结果：.text 内容、.idata 导入表内容、.edata 导出表内容、入口在 .text 内的偏移。
struct LinkResult {
    code: Vec<u8>,
    idata: Vec<u8>,
    edata: Vec<u8>,     // DLL 导出表；EXE 为空
    entry: usize,
    import_size: usize, // IMPORT_DESCRIPTOR 数组字节数（含 null 结尾）
    export_size: usize, // .edata 字节数；EXE 为 0
    is_dll: bool,
}

/// crt0 启动桩（放在 .text 偏移 0）：
///   sub rsp, 0x28       48 83 EC 28
///   call main           E8 rel32      （imm 在偏移 4）
///   add rsp, 0x28       48 83 C4 28
///   ret                 C3
/// Windows 加载器把入口函数的返回值作为进程退出码，故无需调用 ExitProcess。
const CRT0: [u8; 14] = [
    0x48, 0x83, 0xEC, 0x28, 0xE8, 0, 0, 0, 0, 0x48, 0x83, 0xC4, 0x28, 0xC3,
];
const CRT0_CALL_IMM: usize = 5; // call rel32 的立即数在 CRT0 中的偏移（E8 在索引 4）
const TEXT_RVA: u32 = 0x1000;

/// DllMain 桩（放在 .text 偏移 0）：mov eax, 1; ret —— 永远返回 TRUE。
/// Windows 加载器以 (hinstDLL, fdwReason, lpvReserved) 调用它，x64 下无需清理参数。
const DLLMAIN: [u8; 6] = [0xB8, 0x01, 0x00, 0x00, 0x00, 0xC3];

/// 导入符号所属的 DLL（内置系统库白名单）。
fn builtin_import_dll(name: &str) -> &'static str {
    match name {
        // kernel32.dll
        "ExitProcess" | "GetStdHandle" | "WriteFile" | "GetLastError" | "Sleep"
        | "Beep" | "LoadLibraryA" | "LoadLibraryW" | "GetProcAddress"
        | "GetModuleHandleA" | "GetModuleHandleW" | "GetModuleHandle"
        | "GetTickCount" | "GetCurrentProcessId" | "GetCurrentThreadId"
        | "GetACP" | "GetConsoleMode" | "SetConsoleMode" | "FlushConsoleInputBuffer"
            => "kernel32.dll",
        // user32.dll
        "MessageBoxA" | "MessageBoxW" | "MessageBox" | "MessageBoxExA"
        | "MessageBoxExW" | "MessageBeep" | "GetSystemMetrics" | "GetDesktopWindow"
        | "GetForegroundWindow" | "GetFocus" | "GetActiveWindow" | "GetKeyState"
        | "GetAsyncKeyState" => "user32.dll",
        // advapi32.dll
        "GetCurrentProcess" | "GetUserNameA" | "GetUserNameW" => "advapi32.dll",
        // 其余（C 运行库整数/字符串函数）默认 msvcrt.dll
        _ => "msvcrt.dll",
    }
}

/// 导入符号所属的 DLL：优先 @dllimport 声明，其次内置白名单。
fn import_dll(symbol: &str) -> String {
    let name = symbol.strip_prefix("__imp_").unwrap_or(symbol);
    if let Some(dll) = symbol_dll(name) {
        return dll;
    }
    builtin_import_dll(name).to_string()
}

/// 构造 PE 导入表（.idata）。返回 (idata 字节, IAT 槽 RVA 表, 描述符数组大小)。
/// 布局：IMPORT_DESCRIPTOR[] + null，INT[]，IAT[]，IMAGE_IMPORT_BY_NAME[]，DLL 名字符串。
fn build_import_table(
    imports: &[String],
    idata_rva: u32,
) -> (Vec<u8>, HashMap<String, u32>, usize) {
    // 按 DLL 分组，保持首次出现顺序。
    let mut dlls: Vec<String> = Vec::new();
    let mut by_dll: HashMap<String, Vec<String>> = HashMap::new();
    for sym in imports {
        let dll = import_dll(sym);
        if !by_dll.contains_key(&dll) {
            dlls.push(dll.clone());
        }
        by_dll.entry(dll).or_default().push(sym.clone());
    }

    let n_desc = dlls.len() + 1; // 末尾 null 描述符
    let mut cursor = 0usize;
    let desc_off = cursor;
    cursor += n_desc * 20;

    // 每个 DLL 的 INT / IAT 数组（每项 8 字节 + 8 字节 null 结尾）。
    let mut int_off: HashMap<String, usize> = HashMap::new();
    for dll in &dlls {
        int_off.insert(dll.clone(), cursor);
        cursor += (by_dll[dll].len() + 1) * 8;
    }
    let mut iat_off: HashMap<String, usize> = HashMap::new();
    for dll in &dlls {
        iat_off.insert(dll.clone(), cursor);
        cursor += (by_dll[dll].len() + 1) * 8;
    }

    // IMAGE_IMPORT_BY_NAME: u16 hint + 名字 + NUL，2 字节对齐。
    let mut hint_off: HashMap<String, usize> = HashMap::new();
    for sym in imports {
        let plain = sym.strip_prefix("__imp_").unwrap_or(sym);
        hint_off.insert(sym.clone(), cursor);
        cursor += 2 + plain.len() + 1;
        cursor = align_up(cursor, 2);
    }

    // DLL 名字符串。
    let mut dll_name_off: HashMap<String, usize> = HashMap::new();
    for dll in &dlls {
        dll_name_off.insert(dll.clone(), cursor);
        cursor += dll.len() + 1;
    }

    let mut idata = vec![0u8; cursor];
    let mut iat_slots = HashMap::new();

    for (di, dll) in dlls.iter().enumerate() {
        let p = desc_off + di * 20;
        write_u32(&mut idata, p, idata_rva + int_off[dll] as u32); // OriginalFirstThunk
        write_u32(&mut idata, p + 12, idata_rva + dll_name_off[dll] as u32); // Name
        write_u32(&mut idata, p + 16, idata_rva + iat_off[dll] as u32); // FirstThunk

        for (fi, sym) in by_dll[dll].iter().enumerate() {
            let hva = idata_rva + hint_off[sym] as u32;
            let int_slot = int_off[dll] + fi * 8;
            let iat_slot = iat_off[dll] + fi * 8;
            write_u32(&mut idata, int_slot, hva);
            write_u32(&mut idata, int_slot + 4, 0);
            write_u32(&mut idata, iat_slot, hva);
            write_u32(&mut idata, iat_slot + 4, 0);
            iat_slots.insert(sym.clone(), idata_rva + iat_slot as u32);
        }

        let np = dll_name_off[dll];
        idata[np..np + dll.len()].copy_from_slice(dll.as_bytes());
    }

    for sym in imports {
        let plain = sym.strip_prefix("__imp_").unwrap_or(sym);
        let hp = hint_off[sym];
        idata[hp..hp + 2].copy_from_slice(&0u16.to_le_bytes()); // Hint
        idata[hp + 2..hp + 2 + plain.len()].copy_from_slice(plain.as_bytes());
    }

    (idata, iat_slots, n_desc * 20)
}

/// 构造 PE 导出表（.edata）。
/// 布局：IMAGE_EXPORT_DIRECTORY(40) + EAT(u32[n]) + ENT(u32[n]) + Ordinals(u16[n])
///       + 导出名字符串 + DLL 名字符串。所有 RVA 相对 ImageBase。
fn build_export_table(exports: &[(String, u32)], dll_name: &str, edata_rva: u32) -> Vec<u8> {
    let n = exports.len();
    let dir_size = 40usize;
    let eat_off = dir_size;
    let ent_off = eat_off + n * 4;
    let ord_off = ent_off + n * 4;
    let strings_off = ord_off + n * 2;

    let mut name_str_off = Vec::with_capacity(n);
    let mut cursor = strings_off;
    for (name, _) in exports {
        name_str_off.push(cursor);
        cursor += name.len() + 1;
    }
    let dll_name_off = cursor;
    cursor += dll_name.len() + 1;

    let mut edata = vec![0u8; cursor];
    // IMAGE_EXPORT_DIRECTORY
    write_u32(&mut edata, 0, 0); // Characteristics
    write_u32(&mut edata, 4, 0); // TimeDateStamp
    write_u16(&mut edata, 8, 0); // MajorVersion
    write_u16(&mut edata, 10, 0); // MinorVersion
    write_u32(&mut edata, 12, edata_rva + dll_name_off as u32); // Name
    write_u32(&mut edata, 16, 1); // Base (起始序号)
    write_u32(&mut edata, 20, n as u32); // NumberOfFunctions
    write_u32(&mut edata, 24, n as u32); // NumberOfNames
    write_u32(&mut edata, 28, edata_rva + eat_off as u32); // AddressOfFunctions
    write_u32(&mut edata, 32, edata_rva + ent_off as u32); // AddressOfNames
    write_u32(&mut edata, 36, edata_rva + ord_off as u32); // AddressOfNameOrdinals

    for (i, (name, func_rva)) in exports.iter().enumerate() {
        write_u32(&mut edata, eat_off + i * 4, *func_rva);
        write_u32(&mut edata, ent_off + i * 4, edata_rva + name_str_off[i] as u32);
        write_u16(&mut edata, ord_off + i * 2, i as u16);
        let p = name_str_off[i];
        edata[p..p + name.len()].copy_from_slice(name.as_bytes());
    }
    edata[dll_name_off..dll_name_off + dll_name.len()].copy_from_slice(dll_name.as_bytes());
    edata
}

/// 把多个 COFF 对象链接为最终代码：前缀桩（crt0 或 DllMain）在最前，
/// 回填代码与 IAT 重定位，生成导入表；DLL 模式额外生成导出表。
fn link_objects(
    objects: &[CoffObject],
    is_dll: bool,
    exports: &[String],
    dll_name: &str,
) -> Result<LinkResult, String> {
    // 1. 收集已定义符号并查重。
    let mut definitions: HashMap<String, (usize, usize)> = HashMap::new();
    for (i, obj) in objects.iter().enumerate() {
        for sym in &obj.symbols {
            if sym.section == 1 && sym.external {
                if definitions.contains_key(&sym.name) {
                    return Err(format!("符号重复定义: {}", sym.name));
                }
                definitions.insert(sym.name.clone(), (i, sym.value));
            }
        }
    }
    // EXE 必须有 main；DLL 由 DllMain 桩作入口，不强制 main。
    let main_offset_in_objects = if is_dll {
        None
    } else {
        let (main_obj, main_value) = definitions
            .get("main")
            .ok_or_else(|| "链接输入里没有定义 main 函数".to_string())?;
        Some(bases_offset(objects, *main_obj) + *main_value)
    };

    // 2. 收集导入符号（__imp_ 未定义符号），去重排序以保证布局稳定。
    let mut imports: Vec<String> = Vec::new();
    for obj in objects {
        for sym in &obj.symbols {
            if sym.section == 0 && sym.name.starts_with("__imp_") && !imports.contains(&sym.name) {
                imports.push(sym.name.clone());
            }
        }
    }
    imports.sort();

    // 3. 拼接：前缀桩（crt0 或 DllMain）+ 各对象 .text。
    let mut code = Vec::new();
    if is_dll {
        code.extend_from_slice(&DLLMAIN);
    } else {
        code.extend_from_slice(&CRT0);
    }
    let prefix_len = code.len();
    let mut bases = vec![0usize; objects.len()];
    for (i, obj) in objects.iter().enumerate() {
        bases[i] = code.len();
        code.extend_from_slice(&obj.text);
    }

    // 4. 计算 .idata 位置并构造导入表。
    let idata_rva = TEXT_RVA + align_up(code.len(), 0x1000) as u32;
    let (idata, iat_slots, import_size) = build_import_table(&imports, idata_rva);

    // 5. 回填 crt0 的 call main（DLL 模式跳过）。
    if let Some(main_offset) = main_offset_in_objects {
        let main_target = prefix_len + main_offset;
        let call_disp = main_target as i64 - (CRT0_CALL_IMM + 4) as i64;
        code[CRT0_CALL_IMM..CRT0_CALL_IMM + 4].copy_from_slice(&(call_disp as i32).to_le_bytes());
    }

    // 6. 回填各对象重定位。
    for (i, obj) in objects.iter().enumerate() {
        for reloc in &obj.relocs {
            let place = bases[i] + reloc.offset; // 相对 .text 起始的字节偏移
            if place + 4 > code.len() {
                return Err("重定位位置越界".to_string());
            }
            let target_rva: u32 = match reloc.kind {
                RelocKind::Code => {
                    let (def_obj, def_value) = definitions
                        .get(&reloc.symbol)
                        .ok_or_else(|| format!("未解析的外部符号: {}", reloc.symbol))?;
                    TEXT_RVA + (bases[*def_obj] + *def_value) as u32
                }
                RelocKind::Iat => *iat_slots
                    .get(&reloc.symbol)
                    .ok_or_else(|| format!("未解析的导入符号: {}", reloc.symbol))?,
            };
            let place_rva = TEXT_RVA + place as u32;
            let disp = target_rva as i64 - (place_rva + 4) as i64;
            code[place..place + 4].copy_from_slice(&(disp as i32).to_le_bytes());
        }
    }

    // 7. DLL 模式：把 /EXPORT 名字解析为函数 RVA，构造 .edata 导出表。
    let (edata, export_size) = if is_dll {
        let mut resolved: Vec<(String, u32)> = Vec::new();
        for spec in exports {
            let (alias, internal) = parse_export_spec(spec);
            let (obj_idx, value) = definitions.get(&internal).ok_or_else(|| {
                format!("/EXPORT:{spec} 找不到内部符号 {internal}（注意 C++ 改编名）")
            })?;
            let func_rva = TEXT_RVA + (bases[*obj_idx] + *value) as u32;
            resolved.push((alias, func_rva));
        }
        let edata_rva = idata_rva + align_up(idata.len(), 0x1000) as u32;
        let table = build_export_table(&resolved, dll_name, edata_rva);
        let size = table.len();
        (table, size)
    } else {
        (Vec::new(), 0)
    };

    Ok(LinkResult {
        code,
        idata,
        edata,
        entry: 0, // 前缀桩在 .text 偏移 0
        import_size,
        export_size,
        is_dll,
    })
}

/// 计算第 idx 个对象在拼接后的 .text 中的起始偏移（不含 crt0，仅对象之间）。
fn bases_offset(objects: &[CoffObject], idx: usize) -> usize {
    objects[..idx].iter().map(|o| o.text.len()).sum()
}

/// 生成一个 Windows x64 PE：段 .text（代码+数据）、.idata（导入表），
/// DLL 模式额外追加 .edata（导出表）。数据目录 [0]=Export、[1]=Import。
fn build_pe(result: &LinkResult) -> Vec<u8> {
    const FILE_ALIGN: usize = 0x200;
    const SECTION_ALIGN: usize = 0x1000;
    const PE_OFFSET: usize = 0x80;
    const OPTIONAL_SIZE: usize = 0xF0;
    const HEADERS: usize = 0x200;

    let code = &result.code;
    let idata = &result.idata;
    let edata = &result.edata;
    let idata_rva = TEXT_RVA + align_up(code.len(), SECTION_ALIGN) as u32;
    let edata_rva = idata_rva + align_up(idata.len(), SECTION_ALIGN) as u32;

    let text_raw = align_up(code.len(), FILE_ALIGN);
    let idata_raw = align_up(idata.len(), FILE_ALIGN);
    let edata_raw = if result.is_dll {
        align_up(edata.len(), FILE_ALIGN)
    } else {
        0
    };
    let text_ptr = HEADERS;
    let idata_ptr = text_ptr + text_raw;
    let edata_ptr = idata_ptr + idata_raw;
    let total_size = if result.is_dll {
        edata_ptr + edata_raw
    } else {
        idata_ptr + idata_raw
    };
    let image_size = if result.is_dll {
        edata_rva as usize + align_up(edata.len(), SECTION_ALIGN)
    } else {
        idata_rva as usize + align_up(idata.len(), SECTION_ALIGN)
    };
    let num_sections: u16 = if result.is_dll { 3 } else { 2 };

    let mut image = vec![0u8; total_size];

    image[0] = b'M';
    image[1] = b'Z';
    write_u32(&mut image, 0x3C, PE_OFFSET as u32);

    image[PE_OFFSET..PE_OFFSET + 4].copy_from_slice(b"PE\0\0");
    let coff = PE_OFFSET + 4;
    write_u16(&mut image, coff, 0x8664); // Machine: AMD64
    write_u16(&mut image, coff + 2, num_sections);
    write_u16(&mut image, coff + 16, OPTIONAL_SIZE as u16);
    let characteristics: u16 = if result.is_dll {
        0x2022 // EXECUTABLE_IMAGE | LARGE_ADDRESS_AWARE | DLL
    } else {
        0x0022
    };
    write_u16(&mut image, coff + 18, characteristics);

    let opt = coff + 20;
    write_u16(&mut image, opt, 0x020B); // PE32+
    image[opt + 2] = 0;
    image[opt + 3] = 1;
    write_u32(&mut image, opt + 4, text_raw as u32); // SizeOfCode
    write_u32(&mut image, opt + 16, TEXT_RVA + result.entry as u32); // AddressOfEntryPoint
    write_u32(&mut image, opt + 20, TEXT_RVA); // BaseOfCode
    write_u64(&mut image, opt + 24, 0x0000000140000000); // ImageBase
    write_u32(&mut image, opt + 32, SECTION_ALIGN as u32);
    write_u32(&mut image, opt + 36, FILE_ALIGN as u32);
    write_u16(&mut image, opt + 40, 6); // MajorOSVersion
    write_u16(&mut image, opt + 48, 6); // MajorSubsystemVersion
    write_u32(&mut image, opt + 56, image_size as u32); // SizeOfImage
    write_u32(&mut image, opt + 60, HEADERS as u32); // SizeOfHeaders
    write_u16(&mut image, opt + 68, 3); // Subsystem: console
    write_u64(&mut image, opt + 72, 0x100000); // Stack reserve
    write_u64(&mut image, opt + 80, 0x1000); // Stack commit
    write_u64(&mut image, opt + 88, 0x100000); // Heap reserve
    write_u64(&mut image, opt + 96, 0x1000); // SizeOfHeapCommit
    write_u32(&mut image, opt + 108, 16); // NumberOfRvaAndSizes

    // 数据目录 [0] = Export Table（DLL），[1] = Import Table
    let dirs = opt + 112;
    if result.is_dll {
        write_u32(&mut image, dirs, edata_rva);
        write_u32(&mut image, dirs + 4, result.export_size as u32);
    }
    write_u32(&mut image, dirs + 8, idata_rva);
    write_u32(&mut image, dirs + 12, result.import_size as u32);

    // 段头表
    let sections = opt + OPTIONAL_SIZE;
    // .text
    image[sections..sections + 8].copy_from_slice(b".text\0\0\0");
    write_u32(&mut image, sections + 8, code.len() as u32);
    write_u32(&mut image, sections + 12, TEXT_RVA);
    write_u32(&mut image, sections + 16, text_raw as u32);
    write_u32(&mut image, sections + 20, text_ptr as u32);
    write_u32(&mut image, sections + 36, 0x60000020); // CODE | EXECUTE | READ
    // .idata
    let s2 = sections + 40;
    image[s2..s2 + 8].copy_from_slice(b".idata\0\0");
    write_u32(&mut image, s2 + 8, idata.len() as u32);
    write_u32(&mut image, s2 + 12, idata_rva);
    write_u32(&mut image, s2 + 16, idata_raw as u32);
    write_u32(&mut image, s2 + 20, idata_ptr as u32);
    write_u32(&mut image, s2 + 36, 0x40000040); // INITIALIZED_DATA | READ
    // .edata（仅 DLL）
    if result.is_dll {
        let s3 = sections + 80;
        image[s3..s3 + 8].copy_from_slice(b".edata\0\0");
        write_u32(&mut image, s3 + 8, edata.len() as u32);
        write_u32(&mut image, s3 + 12, edata_rva);
        write_u32(&mut image, s3 + 16, edata_raw as u32);
        write_u32(&mut image, s3 + 20, edata_ptr as u32);
        write_u32(&mut image, s3 + 36, 0x40000040); // INITIALIZED_DATA | READ
    }

    image[text_ptr..text_ptr + code.len()].copy_from_slice(code);
    image[idata_ptr..idata_ptr + idata.len()].copy_from_slice(idata);
    if result.is_dll {
        image[edata_ptr..edata_ptr + edata.len()].copy_from_slice(edata);
    }
    image
}

fn execute(parsed: &ParsedArgs) -> Result<ExitCode, String> {
    if !parsed.link_options.is_empty() {
        println!("[rcl] 注意: 内置链接器忽略 /link 选项");
    }

    // 按扩展名分成「待编译源码」与「已编译 COFF 对象」。
    let mut sources: Vec<String> = Vec::new();
    let mut obj_inputs: Vec<String> = Vec::new();
    for path in &parsed.sources {
        if path.to_ascii_lowercase().ends_with(".obj") {
            obj_inputs.push(path.clone());
        } else {
            sources.push(path.clone());
        }
    }

    // /I 指定的额外头文件目录（RCL 自带 include/ 始终可用）。
    let include_dirs: Vec<PathBuf> = parsed
        .compile_options
        .iter()
        .filter_map(|opt| opt.strip_prefix("/I"))
        .map(PathBuf::from)
        .collect();

    // 汇总所有源文件的函数表（编译期模拟与实参个数校验用；跨文件可见性由链接器保证）。
    // prepared 额外记录该文件是否 C++（.cpp），用于名字改编与重载解析。
    let mut prepared: Vec<(String, String, bool)> = Vec::new();
    let mut global_funcs: FuncTable = HashMap::new();
    for path in &sources {
        let raw = fs::read_to_string(path).map_err(|e| format!("读取 {path} 失败: {e}"))?;
        let source = preprocess_source(&raw, Path::new(path), &include_dirs)?;
        let is_cpp = Path::new(path)
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.eq_ignore_ascii_case("cpp"))
            .unwrap_or(false);
        let parsed = if is_cpp {
            parse_functions_cpp(&source)?
        } else {
            parse_functions(&source)?
        };
        for f in parsed {
            global_funcs.entry(f.name.clone()).or_default().push(f);
        }
        prepared.push((path.clone(), source, is_cpp));
    }

    // 编译源码 -> COFF；读取 .obj 输入 -> COFF。
    let mut objects: Vec<CoffObject> = Vec::new();
    let mut compiled_from: Vec<String> = Vec::new();
    for (path, source, is_cpp) in &prepared {
        objects.push(compile_object(source, &global_funcs, *is_cpp)?);
        compiled_from.push(path.clone());
    }
    for path in &obj_inputs {
        let bytes = fs::read(path).map_err(|e| format!("读取 {path} 失败: {e}"))?;
        objects.push(read_coff_object(&bytes)?);
    }
    if objects.is_empty() {
        return Err("没有可编译或链接的输入文件".to_string());
    }

    // /c：把每个源文件编译成 .obj，不链接。
    if parsed.compile_only {
        for (i, obj) in objects.iter().enumerate() {
            let name = if i < compiled_from.len() {
                let path = &compiled_from[i];
                if compiled_from.len() == 1 {
                    option_value(parsed, "/FO")
                        .unwrap_or_else(|| format!("{}.obj", source_stem(path)))
                } else {
                    format!("{}.obj", source_stem(path))
                }
            } else {
                // .obj 输入在 /c 下原样保留。
                obj_inputs[i - compiled_from.len()].clone()
            };
            let bytes = write_coff_object(obj);
            fs::write(&name, bytes).map_err(|e| format!("写入 {name} 失败: {e}"))?;
            println!("[rcl] 已生成目标文件 {name}");
        }
        return Ok(ExitCode::SUCCESS);
    }

    // 链接所有对象并写出 PE。
    let exe = fe_value(parsed).unwrap_or_else(|| default_exe(parsed));
    let dll_name = Path::new(&exe)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("rcl.dll")
        .to_string();
    let result = link_objects(&objects, parsed.build_dll, &parsed.exports, &dll_name)?;
    let image = build_pe(&result);
    fs::write(&exe, image).map_err(|e| format!("写入 {exe} 失败: {e}"))?;
    let kind = if parsed.build_dll { "DLL" } else { "EXE" };
    let sections = if parsed.build_dll { 3 } else { 2 };
    println!(
        "[rcl] 已生成 {kind} {exe}（链接 {} 个目标文件，入口 RVA 0x{:X}，{} 个段{}）",
        objects.len(),
        TEXT_RVA + result.entry as u32,
        sections,
        if parsed.build_dll {
            format!("，导出 {} 个函数", parsed.exports.len())
        } else {
            String::new()
        }
    );
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();

    // 直接敲 rcl、不带任何参数时，只显示版本横幅和用法，不报错。
    if args.is_empty() {
        println!("{}", banner());
        return ExitCode::SUCCESS;
    }

    match parse_args(&args) {
        Ok(parsed) => {
            if parsed.help {
                print_help();
                return ExitCode::SUCCESS;
            }
            if !parsed.nologo {
                println!("{}", banner());
                println!();
            }
            match execute(&parsed) {
                Ok(code) => code,
                Err(message) => {
                    eprintln!("RCL 错误: {message}");
                    ExitCode::FAILURE
                }
            }
        }
        Err(message) => {
            eprintln!("RCL 错误: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    // 既有测试都以 EXE 模式链接；这里统一适配新增的 DLL 参数。
    fn link_exe(objects: &[CoffObject]) -> Result<LinkResult, String> {
        link_objects(objects, false, &[], "rcl.dll")
    }

    #[test]
    fn parses_typical_command() {
        let parsed = parse_args(&v(&[
            "/nologo",
            "/O2",
            "/DDEBUG=1",
            "main.c",
            "/link",
            "/OUT:app.exe",
        ]))
        .unwrap();
        assert!(parsed.nologo);
        assert_eq!(parsed.sources, vec!["main.c"]);
        assert_eq!(parsed.compile_options, vec!["/O2", "/DDEBUG=1"]);
        assert_eq!(parsed.link_options, vec!["/OUT:app.exe"]);
    }

    #[test]
    fn supports_separated_define_and_include() {
        let parsed = parse_args(&v(&["/D", "DEBUG=1", "/I", "include", "main.c"])).unwrap();
        assert_eq!(parsed.compile_options, vec!["/DDEBUG=1", "/Iinclude"]);
    }

    #[test]
    fn normalizes_dash_options() {
        let parsed = parse_args(&v(&["-c", "-O2", "main.c"])).unwrap();
        assert!(parsed.compile_only);
        assert_eq!(parsed.compile_options, vec!["/O2"]);
    }

    #[test]
    fn accepts_cpp_source() {
        let parsed = parse_args(&v(&["main.cpp"])).unwrap();
        assert_eq!(parsed.sources, vec!["main.cpp"]);
    }

    #[test]
    fn rejects_unknown_option() {
        let err = parse_args(&v(&["/Qunknown", "main.c"])).unwrap_err();
        assert!(err.contains("未知选项"));
    }

    #[test]
    fn rejects_fo_with_multiple_sources() {
        let err = parse_args(&v(&["/Fo", "a.obj", "a.c", "b.c"])).unwrap_err();
        assert!(err.contains("/Fo"));
    }

    #[test]
    fn extracts_fe() {
        let parsed = parse_args(&v(&["/Foa.obj", "/Feapp.exe", "main.c"])).unwrap();
        assert_eq!(fe_value(&parsed).as_deref(), Some("app.exe"));
    }

    #[test]
    fn builtin_evaluates_integer_expressions() {
        assert_eq!(eval_expr("0").unwrap(), 0);
        assert_eq!(eval_expr(" 1 + 2 * 3 ").unwrap(), 7);
        assert_eq!(eval_expr("-(4 + 6) / 2").unwrap(), -5);
        assert_eq!(eval_expr("0x2a").unwrap(), 42);
    }

    #[test]
    fn pointer_read_write_and_retarget_compiles() {
        let src = "int main(void){ int x; int y; int *p; x = 2; y = 8; \
                   p = &x; *p = *p + 1; p = &y; *p = *p + 1; return x + y; }";
        let mut out = Vec::new();
        assert!(compile_body_for_test(
            "int x; int y; int *p; x = 2; y = 8; p = &x; *p = *p + 1; p = &y; *p = *p + 1; return x + y;",
            &mut out,
        )
        .is_ok());
        assert!(parse_functions(src).is_ok());
    }

    #[test]
    fn goto_and_label_parse_and_compile() {
        let body = "int i; i = 0; loop: i = i + 1; if (i < 3) goto loop; return i;";
        let stmts = parse_stmts(body.as_bytes(), &mut 0usize).unwrap();
        assert!(stmts.iter().any(|s| matches!(s, Stmt::Label(n) if n == "loop")));
        // goto 位于 if 的 then 分支内，递归检查。
        fn has_goto(stmts: &[Stmt]) -> bool {
            stmts.iter().any(|s| match s {
                Stmt::Goto(n) => n == "loop",
                Stmt::If { then, els, .. } => {
                    has_goto(then) || els.as_ref().is_some_and(|v| has_goto(v))
                }
                _ => false,
            })
        }
        assert!(has_goto(&stmts));
        let mut out = Vec::new();
        assert!(compile_body_for_test(body, &mut out).is_ok());
    }

    #[test]
    fn recursion_compiles_and_simulates() {
        let src = "int fact(int n){ if (n <= 1) return 1; return n * fact(n - 1); } \
                   int main(void){ return fact(5); }";
        let funcs = parse_functions(src).unwrap();
        let mut table: FuncTable = HashMap::new();
        for f in funcs {
            table.entry(f.name.clone()).or_default().push(f);
        }
        let args = vec![5];
        assert_eq!(call_function("fact", &args, &table, 0).unwrap(), 120);
        let obj = compile_object(src, &table, false).unwrap();
        assert!(!obj.text.is_empty());
    }

    #[test]
    fn comma_expression_evaluates_left_to_right() {
        assert_eq!(eval_expr("1, 2, 3").unwrap(), 3);
        assert_eq!(eval_expr("(1, 4) + 2").unwrap(), 6);
        assert_eq!(eval_expr("1 ? 2, 3 : 4").unwrap(), 3);
    }

    #[test]
    fn evaluates_new_operators_at_compile_time() {
        // 取模、按位、移位、比较、逻辑、一元非/取反
        assert_eq!(eval_expr("17 % 5").unwrap(), 2);
        assert_eq!(eval_expr("6 & 3").unwrap(), 2);
        assert_eq!(eval_expr("5 | 2").unwrap(), 7);
        assert_eq!(eval_expr("6 ^ 3").unwrap(), 5);
        assert_eq!(eval_expr("~0").unwrap(), -1);
        assert_eq!(eval_expr("1 << 4").unwrap(), 16);
        assert_eq!(eval_expr("32 >> 2").unwrap(), 8);
        assert_eq!(eval_expr("!0").unwrap(), 1);
        assert_eq!(eval_expr("!7").unwrap(), 0);
        assert_eq!(eval_expr("3 < 5").unwrap(), 1);
        assert_eq!(eval_expr("5 >= 5").unwrap(), 1);
        assert_eq!(eval_expr("4 != 4").unwrap(), 0);
        assert_eq!(eval_expr("1 && 0").unwrap(), 0);
        assert_eq!(eval_expr("0 || 9").unwrap(), 1);
        assert_eq!(eval_expr("1 + 2 * 3 & 7").unwrap(), 7 & 7);
    }

    #[test]
    fn runtime_codegen_handles_full_operator_set() {
        // 运行时代码生成必须能编译每条新语法（不崩溃、无非法组合）。
        let cases = [
            "return 17 % 5;",
            "return 6 & 3;",
            "return 5 | 2 ^ 1;",
            "return 1 << 4 >> 1;",
            "return ~3;",
            "return !x;",
            "return a < b && c >= d;",
            "return x || y && z;",
            "return (a + b) * c % 7;",
        ];
        for body in cases {
            let src = format!("int f(int a,int b,int c,int d){{int x;int y;int z;{body}}}");
            let src = strip_comments(&src);
            let funcs = func_map(&src);
            let obj = compile_object(&src, &funcs, false)
                .unwrap_or_else(|e| panic!("编译失败 [{body}]: {e}"));
            assert!(!obj.text.is_empty(), "无代码生成 [{body}]");
        }
    }

    #[test]
    fn builtin_compiles_local_variables() {
        let src = strip_comments(
            "/* hi */ int main(void) { // c\n  int x; x = 3; return x + 2;\n}\n",
        );
        let body = find_main_body(&src).unwrap();
        let mut code = Vec::new();
        let value = compile_body_for_test(body, &mut code).unwrap();
        assert_eq!(value, 5);
        // prologue 用 imm32: sub rsp, 0x88
        assert!(code.starts_with(&[0x48, 0x81, 0xEC, 0x88, 0, 0, 0]));
        // 第一个局部变量槽从 shadow space 之后 (0x20) 开始
        assert!(code.windows(4).any(|w| w == [0x89, 0x44, 0x24, 0x20]));
    }

    #[test]
    fn builtin_generates_if_else_jumps() {
        let taken = strip_comments(
            "int main(){ int x = 2; if (x < 5) return 10; else return 20; }",
        );
        let body = find_main_body(&taken).unwrap();
        let mut code = Vec::new();
        let value = compile_body_for_test(body, &mut code).unwrap();
        assert_eq!(value, 10);
        assert!(code.windows(2).any(|w| {
            w[0] == 0x0F && matches!(w[1], 0x84 | 0x85 | 0x8C | 0x8D | 0x8E | 0x8F)
        })); // 条件跳转
        assert!(code.contains(&0xE9)); // jmp rel32

        let not_taken = strip_comments(
            "int main(){ int x = 9; if (x < 5) return 10; else return 20; }",
        );
        let body = find_main_body(&not_taken).unwrap();
        let mut code = Vec::new();
        assert_eq!(compile_body_for_test(body, &mut code).unwrap(), 20);
    }

    #[test]
    fn builtin_generates_loops() {
        let while_src = strip_comments(
            "int main(){ int i = 0; while (i < 3) i = i + 1; return i; }",
        );
        let body = find_main_body(&while_src).unwrap();
        let mut code = Vec::new();
        assert_eq!(compile_body_for_test(body, &mut code).unwrap(), 3);
        assert!(code.contains(&0xE9)); // 回跳 jmp

        let for_src = strip_comments(
            "int main(){ int s = 0; for (int i = 0; i < 4; i = i + 1) s = s + i; return s; }",
        );
        let body = find_main_body(&for_src).unwrap();
        let mut code = Vec::new();
        assert_eq!(compile_body_for_test(body, &mut code).unwrap(), 6);
        assert!(code.contains(&0xE9)); // 回跳 jmp
    }

    fn func_map(src: &str) -> FuncTable {
        let mut table: FuncTable = HashMap::new();
        for f in parse_functions(src).unwrap() {
            table.entry(f.name.clone()).or_default().push(f);
        }
        table
    }

    #[test]
    fn compiles_object_with_local_call_resolved() {
        let src = strip_comments(
            "int add(int a, int b) { return a + b; } int main(void){ return add(2, 3); }",
        );
        let funcs = func_map(&src);
        let obj = compile_object(&src, &funcs, false).unwrap();
        assert!(obj.text.contains(&0xE8)); // call rel32
        assert!(obj.relocs.is_empty(), "同文件调用应在对象内直接回填");
        assert!(obj
            .symbols
            .iter()
            .any(|s| s.name == "main" && s.section == 1));
        assert!(obj
            .symbols
            .iter()
            .any(|s| s.name == "add" && s.section == 1));
        let result = link_exe(&[obj]).unwrap();
        assert_eq!(result.entry, 0, "crt0 位于 .text 偏移 0");
        assert_eq!(&result.code[0..4], &[0x48, 0x83, 0xEC, 0x28]); // crt0 sub rsp
        assert_eq!(result.code[4], 0xE8); // crt0 call main
        assert!(result.code.contains(&0xE8)); // call rel32
    }

    #[test]
    fn builtin_evaluates_compile_time_function_calls() {
        let funcs = parse_functions(&strip_comments(
            "int add(int a, int b){ return a + b; } int main(){ return add(6, 7); }",
        ))
        .unwrap();
        let mut map: FuncTable = HashMap::new();
        for f in funcs {
            map.entry(f.name.clone()).or_default().push(f);
        }
        let vars = HashMap::new();
        assert_eq!(eval_with_vars("add(6, 7)", &vars, &map).unwrap(), 13);
        assert_eq!(
            eval_with_vars("add(1, 2) * add(3, 4)", &vars, &map).unwrap(),
            21
        );
    }

    #[test]
    fn coff_object_round_trips_through_bytes() {
        // 用超过 8 字节的函数名覆盖字符串表路径。
        let src = strip_comments(
            "int a_very_long_function(void){ return 42; } int main(void){ return a_very_long_function(); }",
        );
        let funcs = func_map(&src);
        let obj = compile_object(&src, &funcs, false).unwrap();
        let bytes = write_coff_object(&obj);
        assert_eq!(&bytes[0..2], &0x8664u16.to_le_bytes()); // Machine AMD64
        assert_eq!(&bytes[20..28], b".text\0\0\0"); // section name
        let back = read_coff_object(&bytes).unwrap();
        assert_eq!(back.text, obj.text);
        assert_eq!(back.symbols.len(), obj.symbols.len());
        assert_eq!(back.relocs.len(), obj.relocs.len());
        for (a, b) in obj.symbols.iter().zip(back.symbols.iter()) {
            assert_eq!(a.name, b.name);
            assert_eq!(a.value, b.value);
            assert_eq!(a.section, b.section);
        }
    }

    #[test]
    fn links_two_objects_and_resolves_external_call() {
        let a_src = strip_comments("int main(void){ return add(2, 3); }");
        let b_src = strip_comments("int add(int a, int b){ return a + b; }");
        let mut funcs = func_map(&a_src);
        funcs.extend(func_map(&b_src));

        let a = compile_object(&a_src, &funcs, false).unwrap();
        let b = compile_object(&b_src, &funcs, false).unwrap();
        assert!(
            a.relocs.iter().any(|r| r.symbol == "add"),
            "main.obj 应有对 add 的外部重定位"
        );
        assert!(a
            .symbols
            .iter()
            .any(|s| s.name == "add" && s.section == 0));

        // 模拟真实磁盘往返：写出 .obj 再读回。
        let a = read_coff_object(&write_coff_object(&a)).unwrap();
        let b = read_coff_object(&write_coff_object(&b)).unwrap();
        let result = link_exe(&[a, b]).unwrap();
        assert_eq!(result.entry, 0);
        let code = &result.code;
        let call_pos = code.iter().position(|&byte| byte == 0xE8).unwrap();
        let rel32 = i32::from_le_bytes([
            code[call_pos + 1],
            code[call_pos + 2],
            code[call_pos + 3],
            code[call_pos + 4],
        ]);
        assert!(rel32 > 0, "跨对象 call 应回填到后面的 add 函数");
    }

    #[test]
    fn linker_rejects_duplicate_and_undefined_symbols() {
        let src = strip_comments("int main(void){ return 0; }");
        let funcs = func_map(&src);
        let obj = compile_object(&src, &funcs, false).unwrap();
        assert!(
            link_exe(&[obj.clone(), obj.clone()]).is_err(),
            "重复定义应报错"
        );

        let mut bad = obj;
        bad.relocs.push(ObjReloc {
            offset: 0,
            symbol: "missing".to_string(),
            kind: RelocKind::Code,
        });
        assert!(link_exe(&[bad]).is_err(), "未解析符号应报错");
    }

    #[test]
    fn builtin_builds_valid_pe_headers() {
        let result = LinkResult {
            code: vec![0xB8, 0x2A, 0, 0, 0, 0xC3],
            idata: Vec::new(),
            edata: Vec::new(),
            entry: 0,
            import_size: 0,
            export_size: 0,
            is_dll: false,
        };
        let image = build_pe(&result);
        assert_eq!(&image[0..2], b"MZ");
        assert_eq!(&image[0x80..0x84], b"PE\0\0");
        let opt = 0x80 + 4 + 20;
        assert_eq!(read_u32(&image, opt + 16), 0x1000); // 入口 RVA
        assert_eq!(read_u16(&image, 0x80 + 4 + 2), 2); // 两个段
    }

    #[test]
    fn compiles_puts_with_string_argument() {
        let src = strip_comments("int main(void){ puts(\"hi\"); return 0; }");
        let funcs = func_map(&src);
        let obj = compile_object(&src, &funcs, false).unwrap();
        // 有 __imp_puts 未定义符号与 IAT 重定位。
        assert!(obj
            .symbols
            .iter()
            .any(|s| s.name == "__imp_puts" && s.section == 0));
        assert!(obj
            .relocs
            .iter()
            .any(|r| r.kind == RelocKind::Iat && r.symbol == "__imp_puts"));
        // 字符串数据 "hi\0" 出现在对象代码里。
        assert!(obj
            .text
            .windows(3)
            .any(|w| w == b"hi\0"));

        let result = link_exe(&[obj]).unwrap();
        // 导入表中有 msvcrt.dll 与 puts。
        assert!(result
            .idata
            .windows(10)
            .any(|w| w == b"msvcrt.dll"));
        assert!(result.idata.windows(4).any(|w| w == b"puts"));
        // call qword ptr [rip+disp32] = FF 15
        assert!(result.code.windows(2).any(|w| w == [0xFF, 0x15]));
    }

    #[test]
    fn strlen_folds_string_literals_at_compile_time() {
        let vars = HashMap::new();
        let funcs = HashMap::new();
        assert_eq!(eval_with_vars("strlen(\"\")", &vars, &funcs).unwrap(), 0);
        assert_eq!(eval_with_vars("strlen(\"hello\")", &vars, &funcs).unwrap(), 5);
        assert_eq!(
            eval_with_vars("strlen(\"a\\nb\")", &vars, &funcs).unwrap(),
            3
        );
        assert_eq!(
            eval_with_vars("strlen(\"abc\") + 2", &vars, &funcs).unwrap(),
            5
        );
    }

    #[test]
    fn compiles_printf_and_strlen_with_iat() {
        let src = strip_comments(
            "int main(void){ printf(\"n=%d\\n\", strlen(\"abc\")); return 0; }",
        );
        let funcs = func_map(&src);
        let obj = compile_object(&src, &funcs, false).unwrap();
        for sym in ["__imp_printf", "__imp_strlen"] {
            assert!(
                obj.symbols.iter().any(|s| s.name == sym && s.section == 0),
                "缺少导入符号 {sym}"
            );
            assert!(
                obj.relocs.iter().any(|r| r.kind == RelocKind::Iat && r.symbol == sym),
                "缺少 IAT 重定位 {sym}"
            );
        }
        assert!(obj.text.windows(3).any(|w| w == b"n=%"));
        let result = link_exe(&[obj]).unwrap();
        assert!(result.idata.windows(6).any(|w| w == b"printf"));
        assert!(result.idata.windows(6).any(|w| w == b"strlen"));
        // lea rdx,[rip+disp32] 用于第二个实参（strlen 结果来自 eax，经 edx 传入）
        assert!(result.code.windows(3).any(|w| w == [0x8B, 0x54, 0x24]));
    }

    #[test]
    fn win32_api_declared_in_header_uses_iat() {
        let table = parse_libc_declarations(
            "int MessageBoxA(void*, const char*, const char*, unsigned int);",
        );
        assert_eq!(table.get("MessageBoxA"), Some(&LibcKind::Win32));
        assert_eq!(import_dll("__imp_MessageBoxA"), "user32.dll");
        assert_eq!(import_dll("__imp_GetModuleHandleA"), "kernel32.dll");
    }

    #[test]
    fn compiles_messagebox_with_string_args() {
        merge_libc_decls(parse_libc_declarations(
            "int MessageBoxA(void*, const char*, const char*, unsigned int);",
        ));
        let src = strip_comments(
            "int show(void){ return MessageBoxA(0, \"hello\", \"title\", 0); } \
             int main(void){ return show(); }",
        );
        let funcs = func_map(&src);
        let obj = compile_object(&src, &funcs, false).unwrap();
        assert!(
            obj.symbols
                .iter()
                .any(|s| s.name == "__imp_MessageBoxA" && s.section == 0)
        );
        assert!(
            obj.relocs
                .iter()
                .any(|r| r.kind == RelocKind::Iat && r.symbol == "__imp_MessageBoxA")
        );
        assert!(obj.text.windows(5).any(|w| w == b"hello"));
        assert!(obj.text.windows(5).any(|w| w == b"title"));
        let result = link_exe(&[obj]).unwrap();
        assert!(result.idata.windows(10).any(|w| w == b"user32.dll"));
        assert!(result.idata.windows(11).any(|w| w == b"MessageBoxA"));
    }

    #[test]
    fn compiles_scanf_with_address_argument() {
        let src = strip_comments(
            "int main(void){ int n; scanf(\"%d\", &n); printf(\"you=%d\\n\", n); return 0; }",
        );
        let vars: HashMap<String, i32> = [("n".to_string(), 0)].into_iter().collect();
        let no_funcs = HashMap::new();
        assert_eq!(
            eval_with_vars("scanf(\"%d\", &n)", &vars, &no_funcs).unwrap(),
            0
        );

        let funcs = func_map(&src);
        let obj = compile_object(&src, &funcs, false).unwrap();
        assert!(obj
            .symbols
            .iter()
            .any(|s| s.name == "__imp_scanf" && s.section == 0));
        assert!(obj
            .relocs
            .iter()
            .any(|r| r.kind == RelocKind::Iat && r.symbol == "__imp_scanf"));
        assert!(obj.text.windows(3).any(|w| w == b"%d\0"));
        // lea rdx,[rsp+disp8] = 48 8D 54 24 xx
        assert!(obj
            .text
            .windows(4)
            .any(|w| w == [0x48, 0x8D, 0x54, 0x24]));

        let result = link_exe(&[obj]).unwrap();
        assert!(result.idata.windows(5).any(|w| w == b"scanf"));
    }

    #[test]
    fn parses_msvc_style_stdio_declarations() {
        let header = "#ifndef _INC_STDIO\n#define _INC_STDIO\ntypedef unsigned long long size_t;\n\
                      int puts(const char *s);\nint printf(const char *fmt, ...);\n\
                      int scanf(const char *fmt, ...);\nsize_t strlen(const char *s);\n#endif\n";
        let table = parse_libc_declarations(&strip_directives(header));
        assert_eq!(table.get("puts"), Some(&LibcKind::StringArg));
        assert_eq!(table.get("printf"), Some(&LibcKind::Printf));
        assert_eq!(table.get("scanf"), Some(&LibcKind::Scanf));
        assert_eq!(table.get("strlen"), Some(&LibcKind::Length));
        assert_eq!(table.get("size_t"), None);
    }

    #[test]
    fn preprocess_expands_stdio_header() {
        let src = "#include <stdio.h>\nint main(void){ puts(\"ok\"); return 0; }";
        let out = preprocess_source(src, Path::new("main.c"), &[PathBuf::from("include")]).unwrap();
        assert!(!out.contains("#include"));
        assert_eq!(declared_libc("printf"), Some(LibcKind::Printf));
        assert_eq!(declared_libc("scanf"), Some(LibcKind::Scanf));
    }

    #[test]
    fn cpp_mangles_names_msvc_style() {
        assert_eq!(mangle_name("add", 2, false), "add"); // C 不改编
        assert_eq!(mangle_name("main", 0, true), "main"); // 入口不改编
        assert_eq!(mangle_name("add", 2, true), "?add@@YAHHH@Z");
        assert_eq!(mangle_name("add", 3, true), "?add@@YAHHHH@Z");
        assert_eq!(mangle_name("foo", 0, true), "?foo@@YAHXZ");
        // 成员函数：静态 SA，非静态 QEAA（MSVC x64）
        assert_eq!(mangle_member("Math", "add", 2, true), "?add@Math@@SAHHH@Z");
        assert_eq!(mangle_member("Math", "twice", 1, false), "?twice@Math@@QEAAHH@Z");
        assert_eq!(mangle_member("Math", "go", 0, false), "?go@Math@@QEAAHXZ");
    }

    #[test]
    fn cpp_parses_class_methods_and_overloads() {
        let src = strip_comments(
            "class Math { public: int add(int a, int b){ return a + b; } \
             int add(int a, int b, int c){ return a + b + c; } }; \
             int twice(int x){ return x + x; } int main(void){ return 0; }",
        );
        let funcs = parse_functions_cpp(&src).unwrap();
        let add_count = funcs.iter().filter(|f| f.name == "Math::add").count();
        assert_eq!(add_count, 2, "class 内两个重载都应被解析");
        assert!(funcs
            .iter()
            .any(|f| f.name == "Math::add" && f.link_name == "?add@Math@@QEAAHHH@Z"));
        assert!(funcs
            .iter()
            .any(|f| f.name == "Math::add" && f.link_name == "?add@Math@@QEAAHHHH@Z"));
        assert!(funcs.iter().any(|f| f.name == "twice" && f.link_name == "?twice@@YAHH@Z"));
        assert!(funcs.iter().any(|f| f.name == "main" && f.link_name == "main"));
    }

    #[test]
    fn cpp_compiles_overload_calls_to_distinct_symbols() {
        let src = strip_comments(
            "int add(int a, int b){ return a + b; } \
             int add(int a, int b, int c){ return a + b + c; } \
             int main(void){ return add(1, 2) + add(1, 2, 3); }",
        );
        let mut table: FuncTable = HashMap::new();
        for f in parse_functions_cpp(&src).unwrap() {
            table.entry(f.name.clone()).or_default().push(f);
        }
        let obj = compile_object(&src, &table, true).unwrap();
        // 两个重载各有一个已定义符号。
        assert!(obj.symbols.iter().any(|s| s.name == "?add@@YAHHH@Z" && s.section == 1));
        assert!(obj.symbols.iter().any(|s| s.name == "?add@@YAHHHH@Z" && s.section == 1));
        assert!(obj.symbols.iter().any(|s| s.name == "main" && s.section == 1));
        // 同文件调用应在对象内直接回填，不产生跨对象重定位。
        assert!(obj.relocs.is_empty(), "重载均在本文件定义，调用应直接回填");
        let result = link_exe(&[obj]).unwrap();
        assert_eq!(result.entry, 0);
    }

    #[test]
    fn cpp_static_method_call_compiles() {
        let src = strip_comments(
            "class Math { public: static int twice(int x){ return x + x; } }; \
             int main(void){ return Math::twice(4); }",
        );
        let mut table: FuncTable = HashMap::new();
        for f in parse_functions_cpp(&src).unwrap() {
            table.entry(f.name.clone()).or_default().push(f);
        }
        let obj = compile_object(&src, &table, true).unwrap();
        assert!(obj
            .symbols
            .iter()
            .any(|s| s.name == "?twice@Math@@SAHH@Z" && s.section == 1));
        assert!(obj.relocs.is_empty(), "同文件调用应直接回填");
    }

    #[test]
    fn cpp_rejects_non_static_call_without_object() {
        let src = strip_comments(
            "class Math { public: int twice(int x){ return x + x; } }; \
             int main(void){ return Math::twice(4); }",
        );
        let mut table: FuncTable = HashMap::new();
        for f in parse_functions_cpp(&src).unwrap() {
            table.entry(f.name.clone()).or_default().push(f);
        }
        let err = compile_object(&src, &table, true).unwrap_err();
        assert!(err.contains("必须通过对象调用"), "实际错误: {err}");
    }

    #[test]
    fn cpp_instance_call_uses_this_and_fields() {
        let src = strip_comments(
            "class Box { public: int value; int add(int x){ this->value = this->value + x; return this->value; } }; \
             int main(void){ Box b; return b.add(7); }",
        );
        let mut table: FuncTable = HashMap::new();
        for f in parse_functions_cpp(&src).unwrap() {
            table.entry(f.name.clone()).or_default().push(f);
        }
        let class = class_def("Box").expect("应记录 Box 类信息");
        assert_eq!(class.size, 4);
        assert_eq!(field_offset("Box", "value"), Some(0));
        assert_eq!(method_is_static("Box", "add"), Some(false));
        let obj = compile_object(&src, &table, true).unwrap();
        assert!(obj
            .symbols
            .iter()
            .any(|s| s.name == "?add@Box@@QEAAHH@Z" && s.section == 1));
        assert!(obj.relocs.is_empty(), "同文件对象调用应直接回填");
        let result = link_exe(&[obj]).unwrap();
        assert_eq!(result.entry, 0);
    }

    #[test]
    fn cpp_bool_literals_evaluate() {
        let vars = HashMap::new();
        let funcs: FuncTable = HashMap::new();
        assert_eq!(eval_with_vars("true", &vars, &funcs).unwrap(), 1);
        assert_eq!(eval_with_vars("false", &vars, &funcs).unwrap(), 0);
        assert_eq!(eval_with_vars("true + true + false", &vars, &funcs).unwrap(), 2);
    }

    #[test]
    fn double_arithmetic_and_varargs_compile() {
        let src = strip_comments(
            "double add(double x, double y){ return x + y; } \
             int main(void){ double a; a = 1.5; printf(\"%f\\n\", add(a, 2.25)); return 0; }",
        );
        let parsed = parse_functions(&src).unwrap();
        let add = parsed.iter().find(|f| f.name == "add").expect("应解析 add");
        assert!(add.ret_float, "add 应返回 double");
        assert_eq!(add.param_float, vec![true, true]);
        assert_eq!(printf_specifiers(b"%f\n"), vec![true]);

        let mut table: FuncTable = HashMap::new();
        for f in parsed {
            table.entry(f.name.clone()).or_default().push(f);
        }
        let obj = compile_object(&src, &table, false).unwrap();
        assert!(
            obj.text.windows(4).any(|w| w == [0xF2, 0x0F, 0x58, 0xC5]),
            "应生成 addsd xmm0, xmm5"
        );
    }

    #[test]
    fn multidim_array_linearized_row_major() {
        let src = strip_comments(
            "int main(void){ int a[2][3]; int i; int j; a[0][2]=7; i=1; j=1; \
             a[i][j]=a[i][j]+1; return a[0][2]+a[i][j]; }",
        );
        let parsed = parse_functions(&src).unwrap();
        assert!(parsed[0].body.iter().any(|s| matches!(
            s,
            Stmt::ArrayDecl { name, dims } if name == "a" && dims.as_slice() == [2, 3]
        )));
        assert_eq!(array_total(&[2, 3]), 6);
        assert_eq!(array_element_keys("a", &[2, 3]).len(), 6);

        let mut table: FuncTable = HashMap::new();
        for f in parsed {
            table.entry(f.name.clone()).or_default().push(f);
        }
        let obj = compile_object(&src, &table, false).unwrap();
        assert!(
            obj.text.windows(3).any(|w| w == [0x6B, 0xC9, 0x03]),
            "二维 [2][3] 应生成 imul ecx, 3（行优先 stride）"
        );
    }

    #[test]
    fn parses_dll_and_export_options() {
        let parsed = parse_args(&v(&[
            "/dll",
            "/export:add",
            "/export:MyAdd=add",
            "lib.c",
            "-Femylib.dll",
        ]))
        .unwrap();
        assert!(parsed.build_dll);
        assert_eq!(parsed.exports, vec!["add", "MyAdd=add"]);
        assert_eq!(fe_value(&parsed), Some("mylib.dll".to_string()));
        assert_eq!(default_exe(&parsed), "lib.dll");
        assert_eq!(parse_export_spec("add"), ("add".to_string(), "add".to_string()));
        assert_eq!(
            parse_export_spec("MyAdd=add"),
            ("MyAdd".to_string(), "add".to_string())
        );
    }

    #[test]
    fn links_dll_with_export_table() {
        let src = strip_comments(
            "int add(int a, int b){ return a + b; } int main(void){ return 0; }",
        );
        let funcs = func_map(&src);
        let obj = compile_object(&src, &funcs, false).unwrap();
        let exports = vec!["add".to_string(), "MyAdd=add".to_string()];
        let result = link_objects(&[obj], true, &exports, "mylib.dll").unwrap();

        assert!(result.is_dll);
        assert!(result.export_size > 40);
        // 前缀是 DllMain 桩 mov eax,1; ret
        assert_eq!(&result.code[..6], &DLLMAIN);
        // .edata 含导出名与 DLL 名
        let edata = &result.edata;
        assert!(edata.windows(3).any(|w| w == b"add"));
        assert!(edata.windows(9).any(|w| w == b"mylib.dll"));
        assert_eq!(read_u32(edata, 20), 2); // NumberOfFunctions
        assert_eq!(read_u32(edata, 24), 2); // NumberOfNames

        let image = build_pe(&result);
        let coff = 0x84;
        assert_eq!(read_u16(&image, coff + 2), 3); // 三个段
        assert_eq!(read_u16(&image, coff + 18) & 0x2000, 0x2000); // IMAGE_FILE_DLL
        let opt = coff + 20;
        let dirs = opt + 112;
        assert!(read_u32(&image, dirs) > 0); // Export RVA 非零
        assert!(read_u32(&image, dirs + 4) > 0); // Export Size 非零
        assert!(image.windows(6).any(|w| w == b".edata"));
    }

    #[test]
    fn dllimport_declaration_routes_to_custom_dll() {
        let header = "@dllimport mylib.dll add mul square\nint add(int a, int b);\n";
        let mut decls = LibcTable::new();
        let mut seen = HashSet::new();
        let _ = preprocess_text(header, Path::new("."), &[], &mut seen, &mut decls).unwrap();
        assert_eq!(declared_libc("add"), Some(LibcKind::Win32));
        assert_eq!(import_dll("__imp_add"), "mylib.dll");
        assert_eq!(import_dll("__imp_mul"), "mylib.dll");
        // 未声明的仍走默认库
        assert_eq!(import_dll("__imp_puts"), "msvcrt.dll");
    }

    #[test]
    fn dll_needs_no_main_but_export_must_exist() {
        let src = strip_comments("int square(int x){ return x * x; }");
        let funcs = func_map(&src);
        let obj = compile_object(&src, &funcs, false).unwrap();
        // 无 main 也能链接成 DLL
        assert!(link_objects(&[obj.clone()], true, &["square".to_string()], "m.lib").is_ok());
        // 导出名不存在要报错
        match link_objects(&[obj], true, &["missing".to_string()], "m.lib") {
            Err(err) => assert!(err.contains("missing")),
            Ok(_) => panic!("不存在的导出名应报错"),
        }
    }
}
