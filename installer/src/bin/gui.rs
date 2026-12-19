//! Native Win32 GUI installer for RCL, styled after the Visual Studio Installer:
//! tabs (已安装 / 可用), an installed-product card with 修改 / 启动 / 更多
//! buttons, and a developer-news side panel.
//!
//! Zero dependencies — every control is custom-drawn with raw Win32 GDI.

#![windows_subsystem = "windows"]

use rcl_setup::{default_install_dir, install, installed_dir, uninstall, PRODUCT, VERSION};
use std::cell::RefCell;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr;

type HWND = isize;
type HDC = isize;
type HBRUSH = isize;
type HGDIOBJ = isize;
type HFONT = isize;
type HCURSOR = isize;
type HMENU = isize;
type HINSTANCE = isize;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;
type LPCWSTR = *const u16;
type LPVOID = *mut std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: u32,
    w_param: WPARAM,
    l_param: LPARAM,
    time: u32,
    pt: POINT,
}

#[repr(C)]
struct PAINTSTRUCT {
    hdc: HDC,
    erase: i32,
    rc_paint: RECT,
    restore: i32,
    inc_update: i32,
    reserved: [u8; 32],
}

type WndProc = extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

#[repr(C)]
struct WNDCLASSEXW {
    cb_size: u32,
    style: u32,
    wnd_proc: Option<WndProc>,
    cls_extra: i32,
    wnd_extra: i32,
    instance: HINSTANCE,
    icon: isize,
    cursor: HCURSOR,
    background: HBRUSH,
    menu_name: LPCWSTR,
    class_name: LPCWSTR,
    icon_small: isize,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    fn CreateWindowExW(
        ex: u32,
        class: LPCWSTR,
        title: LPCWSTR,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: HWND,
        menu: HMENU,
        instance: HINSTANCE,
        param: LPVOID,
    ) -> HWND;
    fn AdjustWindowRectEx(rect: *mut RECT, style: u32, menu: i32, ex: u32) -> i32;
    fn ShowWindow(hwnd: HWND, cmd: i32) -> bool;
    fn UpdateWindow(hwnd: HWND) -> bool;
    fn GetMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const MSG) -> bool;
    fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    fn PostQuitMessage(code: i32);
    fn DefWindowProcW(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    fn DestroyWindow(hwnd: HWND) -> bool;
    fn BeginPaint(hwnd: HWND, ps: *mut PAINTSTRUCT) -> HDC;
    fn EndPaint(hwnd: HWND, ps: *const PAINTSTRUCT) -> bool;
    fn InvalidateRect(hwnd: HWND, rect: *const RECT, erase: i32) -> bool;
    fn SetCursor(cursor: HCURSOR) -> HCURSOR;
    fn LoadCursorW(instance: HINSTANCE, name: LPCWSTR) -> HCURSOR;
    fn GetCursorPos(point: *mut POINT) -> bool;
    fn CreatePopupMenu() -> HMENU;
    fn AppendMenuW(menu: HMENU, flags: u32, id: usize, data: LPCWSTR) -> bool;
    fn DestroyMenu(menu: HMENU) -> bool;
    fn TrackPopupMenu(
        menu: HMENU,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        hwnd: HWND,
        rect: *const RECT,
    ) -> i32;
    fn MessageBoxW(hwnd: HWND, text: LPCWSTR, caption: LPCWSTR, kind: u32) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: HWND,
        op: LPCWSTR,
        file: LPCWSTR,
        params: LPCWSTR,
        dir: LPCWSTR,
        show: i32,
    ) -> isize;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> HBRUSH;
    fn DeleteObject(obj: HGDIOBJ) -> bool;
    fn FillRect(hdc: HDC, rect: *const RECT, brush: HBRUSH) -> i32;
    fn DrawTextW(hdc: HDC, text: LPCWSTR, count: i32, rect: *mut RECT, flags: u32) -> i32;
    fn SetTextColor(hdc: HDC, color: u32) -> u32;
    fn SetBkMode(hdc: HDC, mode: i32) -> i32;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: i32,
        underline: i32,
        strikeout: i32,
        charset: i32,
        out_precision: i32,
        clip_precision: i32,
        quality: i32,
        pitch_family: i32,
        face: LPCWSTR,
    ) -> HFONT;
    fn SelectObject(hdc: HDC, obj: HGDIOBJ) -> HGDIOBJ;
    fn MoveToEx(hdc: HDC, x: i32, y: i32, old: *mut POINT) -> bool;
    fn LineTo(hdc: HDC, x: i32, y: i32) -> bool;
    fn CreatePen(style: i32, width: i32, color: u32) -> isize;
}

const WM_DESTROY: u32 = 0x0002;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WM_COMMAND: u32 = 0x0111;

const CS_HREDRAW: u32 = 0x0002;
const CS_VREDRAW: u32 = 0x0001;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const SW_SHOW: i32 = 5;

const DT_LEFT: u32 = 0x0000;
const DT_CENTER: u32 = 0x0001;
const DT_VCENTER: u32 = 0x0004;
const DT_SINGLELINE: u32 = 0x0020;
const DT_WORDBREAK: u32 = 0x0010;
const TRANSPARENT_BK: i32 = 1;

const IDC_ARROW: isize = 32512;
const IDC_HAND: isize = 32649;
const TPM_RETURNCMD: u32 = 0x0100;
const MF_STRING: u32 = 0x0000;
const MF_SEPARATOR: u32 = 0x0800;
const SW_SHOWNORMAL: i32 = 1;
const MB_OK: u32 = 0x0000;
const MB_ICONINFORMATION: u32 = 0x0040;
const MB_ICONERROR: u32 = 0x0010;

const CLIENT_W: i32 = 1080;
const CLIENT_H: i32 = 680;
const SPLIT: i32 = 752;

const C_BG: u32 = 0x1E1E1E;
const C_CARD: u32 = 0x2B2B2B;
const C_BORDER: u32 = 0x3F3F3F;
const C_TEXT: u32 = 0xFFFFFF;
const C_SUB: u32 = 0xB0B0B0;
const C_BLUE: u32 = 0x4FC1FF;
const C_ACCENT: u32 = 0x0078D4;
const C_BTN: u32 = 0x333333;
const C_BTN_BORDER: u32 = 0x555555;

#[derive(Default)]
struct AppState {
    tab: u8, // 0 = 已安装, 1 = 可用
    installed: bool,
    dir: Option<PathBuf>,
}

thread_local! {
    static STATE: RefCell<AppState> = RefCell::new(AppState::default());
    static HAND: HCURSOR = unsafe { LoadCursorW(0, IDC_HAND as LPCWSTR) };
    static ARROW: HCURSOR = unsafe { LoadCursorW(0, IDC_ARROW as LPCWSTR) };
}

fn refresh() {
    let dir = installed_dir();
    let installed = dir.as_ref().map(|p| p.exists()).unwrap_or(false);
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.installed = installed;
        st.dir = dir;
    });
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn font(height: i32, weight: i32) -> HFONT {
    let name = wide("Microsoft YaHei");
    unsafe {
        CreateFontW(
            height, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 2, 0, name.as_ptr(),
        )
    }
}

fn text(hdc: HDC, s: &str, rect: &mut RECT, size: i32, weight: i32, color: u32, flags: u32) {
    unsafe {
        let f = font(size, weight);
        let old = SelectObject(hdc, f as HGDIOBJ);
        SetTextColor(hdc, color);
        SetBkMode(hdc, TRANSPARENT_BK);
        let w = wide(s);
        DrawTextW(hdc, w.as_ptr(), -1, rect, flags);
        SelectObject(hdc, old);
        DeleteObject(f as HGDIOBJ);
    }
}

fn line(hdc: HDC, x1: i32, y1: i32, x2: i32, y2: i32, color: u32) {
    unsafe {
        let pen = CreatePen(0, 1, color);
        let old = SelectObject(hdc, pen as HGDIOBJ);
        MoveToEx(hdc, x1, y1, ptr::null_mut());
        LineTo(hdc, x2, y2);
        SelectObject(hdc, old);
        DeleteObject(pen as HGDIOBJ);
    }
}

fn in_rect(pt: POINT, r: RECT) -> bool {
    pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom
}

// ---------- layout ----------

#[derive(Clone, Copy)]
struct Layout {
    tab_installed: RECT,
    tab_available: RECT,
    card: RECT,
    btn_a: RECT,
    btn_b: RECT,
    btn_more: RECT,
    notes: RECT,
    news: [RECT; 4],
}

fn layout() -> Layout {
    let left = 40;
    let right = SPLIT - 24;
    Layout {
        tab_installed: RECT { left: 40, top: 84, right: 136, bottom: 118 },
        tab_available: RECT { left: 150, top: 84, right: 230, bottom: 118 },
        card: RECT { left, top: 176, right, bottom: 292 },
        btn_a: RECT { left: right - 316, top: 208, right: right - 212, bottom: 248 },
        btn_b: RECT { left: right - 204, top: 208, right: right - 100, bottom: 248 },
        btn_more: RECT { left: right - 92, top: 208, right, bottom: 248 },
        notes: RECT { left: 64, top: 254, right: 200, bottom: 280 },
        news: [
            RECT { left: SPLIT + 24, top: 166, right: CLIENT_W - 40, bottom: 192 },
            RECT { left: SPLIT + 24, top: 208, right: CLIENT_W - 40, bottom: 234 },
            RECT { left: SPLIT + 24, top: 250, right: CLIENT_W - 40, bottom: 276 },
            RECT { left: SPLIT + 24, top: 300, right: CLIENT_W - 40, bottom: 326 },
        ],
    }
}

fn draw_button(hdc: HDC, r: RECT, label: &str, enabled: bool) {
    unsafe {
        let brush = CreateSolidBrush(if enabled { C_BTN } else { 0x292929 });
        FillRect(hdc, &r, brush);
        DeleteObject(brush as HGDIOBJ);
        line(
            hdc,
            r.left,
            r.top,
            r.right,
            r.top,
            C_BTN_BORDER,
        );
        line(
            hdc,
            r.left,
            r.bottom,
            r.right,
            r.bottom,
            C_BTN_BORDER,
        );
        line(hdc, r.left, r.top, r.left, r.bottom, C_BTN_BORDER);
        line(hdc, r.right, r.top, r.right, r.bottom, C_BTN_BORDER);
    }
    let mut tr = r;
    text(
        hdc,
        label,
        &mut tr,
        15,
        500,
        if enabled { C_TEXT } else { 0x777777 },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    if hdc == 0 {
        return;
    }

    let lay = layout();
    let (tab, installed, dir) = STATE.with(|s| {
        let st = s.borrow();
        (st.tab, st.installed, st.dir.clone())
    });

    unsafe {
        let brush = CreateSolidBrush(C_BG);
        let full = RECT { left: 0, top: 0, right: CLIENT_W, bottom: CLIENT_H };
        FillRect(hdc, &full, brush);
        DeleteObject(brush as HGDIOBJ);
    }

    // Title
    let mut r = RECT { left: 40, top: 24, right: 700, bottom: 68 };
    text(hdc, "RCL 安装器", &mut r, 30, 600, C_TEXT, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    // Tabs
    let mut r1 = lay.tab_installed;
    let mut r2 = lay.tab_available;
    text(
        hdc,
        "已安装",
        &mut r1,
        17,
        if tab == 0 { 600 } else { 400 },
        if tab == 0 { C_TEXT } else { C_SUB },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    text(
        hdc,
        "可用",
        &mut r2,
        17,
        if tab == 1 { 600 } else { 400 },
        if tab == 1 { C_TEXT } else { C_SUB },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    let active = if tab == 0 { lay.tab_installed } else { lay.tab_available };
    unsafe {
        let brush = CreateSolidBrush(C_ACCENT);
        let bar = RECT { left: active.left, top: 116, right: active.right, bottom: 118 };
        FillRect(hdc, &bar, brush);
        DeleteObject(brush as HGDIOBJ);
        line(hdc, 40, 124, CLIENT_W - 40, 124, C_BORDER);
    }

    if tab == 0 {
        // Status line
        let mut st = RECT { left: 40, top: 138, right: SPLIT - 24, bottom: 168 };
        text(
            hdc,
            if installed { "所有安装都是最新的。" } else { "尚未安装 RCL。" },
            &mut st,
            15,
            400,
            C_SUB,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        // Product card
        unsafe {
            let brush = CreateSolidBrush(C_CARD);
            FillRect(hdc, &lay.card, brush);
            DeleteObject(brush as HGDIOBJ);
            line(hdc, lay.card.left, lay.card.top, lay.card.right, lay.card.top, C_BORDER);
            line(hdc, lay.card.left, lay.card.bottom, lay.card.right, lay.card.bottom, C_BORDER);
            line(hdc, lay.card.left, lay.card.top, lay.card.left, lay.card.bottom, C_BORDER);
            line(hdc, lay.card.right, lay.card.top, lay.card.right, lay.card.bottom, C_BORDER);
        }
        let mut name = RECT { left: 64, top: 192, right: lay.btn_a.left - 12, bottom: 224 };
        text(hdc, "RCL C/C++ 编译器", &mut name, 20, 600, C_TEXT, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        let mut ver = RECT { left: 64, top: 224, right: lay.btn_a.left - 12, bottom: 250 };
        let ver_s = format!("{VERSION} · x64 · {}", dir.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
        text(hdc, &ver_s, &mut ver, 13, 400, C_SUB, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        let mut notes = lay.notes;
        text(hdc, "发行说明", &mut notes, 13, 400, C_BLUE, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        if installed {
            draw_button(hdc, lay.btn_a, "修改(M)", true);
            draw_button(hdc, lay.btn_b, "启动(L)", true);
            draw_button(hdc, lay.btn_more, "更多 ▾", true);
        } else {
            draw_button(hdc, lay.btn_a, "安装(I)", true);
            draw_button(hdc, lay.btn_b, "打开主页", false);
            draw_button(hdc, lay.btn_more, "更多 ▾", true);
        }
    } else {
        // Available tab
        let mut st = RECT { left: 40, top: 138, right: SPLIT - 24, bottom: 168 };
        text(hdc, "可安装的组件:", &mut st, 15, 400, C_SUB, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        unsafe {
            let brush = CreateSolidBrush(C_CARD);
            FillRect(hdc, &lay.card, brush);
            DeleteObject(brush as HGDIOBJ);
        }
        let mut name = RECT { left: 64, top: 192, right: lay.btn_a.left - 12, bottom: 224 };
        text(hdc, "RCL C/C++ 编译器", &mut name, 20, 600, C_TEXT, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        let mut ver = RECT { left: 64, top: 224, right: lay.btn_a.left - 12, bottom: 250 };
        text(hdc, "稳定版 0.00.00001 · x64", &mut ver, 13, 400, C_SUB, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        let mut notes = lay.notes;
        text(hdc, "发行说明", &mut notes, 13, 400, C_BLUE, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        draw_button(hdc, lay.btn_a, "安装(I)", true);
        draw_button(hdc, lay.btn_b, "安装到...", false);
        draw_button(hdc, lay.btn_more, "更多 ▾", true);
    }

    // Right panel
    line(hdc, SPLIT, 40, SPLIT, CLIENT_H - 24, C_BORDER);
    let mut news_title = RECT { left: SPLIT + 24, top: 138, right: CLIENT_W - 40, bottom: 166 };
    text(hdc, "开发人员新闻", &mut news_title, 17, 600, C_TEXT, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    let headlines = [
        "RCL 0.00.00001 发布说明",
        "从零构建 C/C++ 编译器",
        "VS Code 集成与 DLL 支持",
        "查看 更多 RCL 开发者新闻...",
    ];
    let bodies = [
        "逗号表达式 / 递归 / goto / 指针 / 浮点 / 多维数组",
        "纯 Rust：词法、语法、x64 后端、COFF、PE、链接器",
        "Ctrl+Shift+B 构建；/dll 导出表；@dllimport",
        "前往 GitHub 仓库与 Issue",
    ];
    for (i, r) in lay.news.iter().enumerate() {
        let mut head = *r;
        text(hdc, headlines[i], &mut head, 14, 500, C_BLUE, DT_LEFT | DT_SINGLELINE);
        let mut body = RECT { left: r.left, top: r.top + 24, right: r.right, bottom: r.top + 58 };
        text(hdc, bodies[i], &mut body, 12, 400, C_SUB, DT_LEFT | DT_WORDBREAK);
    }
    line(hdc, SPLIT + 24, 372, CLIENT_W - 40, 372, C_BORDER);
    let mut help = RECT { left: SPLIT + 24, top: 392, right: CLIENT_W - 40, bottom: 420 };
    text(hdc, "需要帮助?", &mut help, 15, 600, C_TEXT, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    let mut help_body = RECT { left: SPLIT + 24, top: 424, right: CLIENT_W - 40, bottom: 470 };
    text(
        hdc,
        "请查看 Microsoft 开发者社区 或通过 Visual Studio 支持 联系我们。",
        &mut help_body,
        12,
        400,
        C_SUB,
        DT_LEFT | DT_WORDBREAK,
    );
    let mut ver_label = RECT { left: SPLIT + 24, top: CLIENT_H - 48, right: CLIENT_W - 40, bottom: CLIENT_H - 20 };
    text(
        hdc,
        &format!("安装程序版本 {VERSION}"),
        &mut ver_label,
        12,
        400,
        C_SUB,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );

    unsafe {
        EndPaint(hwnd, &ps);
    }
}

// ---------- actions ----------

fn message(hwnd: HWND, msg: &str, is_err: bool) {
    let t = wide(msg);
    let c = wide("RCL 安装器");
    unsafe {
        MessageBoxW(hwnd, t.as_ptr(), c.as_ptr(), MB_OK | if is_err { MB_ICONERROR } else { MB_ICONINFORMATION });
    }
}

fn run_install(hwnd: HWND) {
    match install(&default_install_dir(), false, true) {
        Ok(()) => {
            refresh();
            message(hwnd, "RCL 安装完成。新开终端即可运行 rcl。", false);
        }
        Err(e) => message(hwnd, &format!("安装失败: {e}"), true),
    }
    unsafe {
        InvalidateRect(hwnd, ptr::null(), 1);
    }
}

fn run_modify(hwnd: HWND) {
    let dir = STATE.with(|s| s.borrow().dir.clone().unwrap_or_else(default_install_dir));
    match install(&dir, false, true) {
        Ok(()) => {
            refresh();
            message(hwnd, "RCL 已更新到最新版本。", false);
        }
        Err(e) => message(hwnd, &format!("修改失败: {e}"), true),
    }
    unsafe {
        InvalidateRect(hwnd, ptr::null(), 1);
    }
}

fn run_uninstall(hwnd: HWND) {
    let dir = STATE.with(|s| s.borrow().dir.clone());
    let Some(dir) = dir else {
        message(hwnd, "没有找到已安装的 RCL。", true);
        return;
    };
    match uninstall(&dir, true) {
        Ok(()) => {
            refresh();
            message(hwnd, "RCL 已卸载。重新打开终端使 PATH 生效。", false);
        }
        Err(e) => message(hwnd, &format!("卸载失败: {e}"), true),
    }
    unsafe {
        InvalidateRect(hwnd, ptr::null(), 1);
    }
}

fn shell_open(op: &str, file: &str, params: &str, dir: &str) {
    let op = wide(op);
    let file = wide(file);
    let params = wide(params);
    let dir = wide(dir);
    unsafe {
        ShellExecuteW(0, op.as_ptr(), file.as_ptr(), params.as_ptr(), dir.as_ptr(), SW_SHOWNORMAL);
    }
}

fn run_launch(hwnd: HWND) {
    let dir = STATE.with(|s| s.borrow().dir.clone());
    let Some(dir) = dir else {
        message(hwnd, "没有找到已安装的 RCL。", true);
        return;
    };
    let bat = dir.join("rclvars.bat");
    if !bat.exists() {
        message(hwnd, "找不到 rclvars.bat，请先用 修改 修复安装。", true);
        return;
    }
    shell_open(
        "open",
        "cmd.exe",
        &format!("/k \"{}\" x64", bat.display()),
        &dir.to_string_lossy(),
    );
}

fn run_open_folder(hwnd: HWND) {
    let dir = STATE.with(|s| s.borrow().dir.clone());
    let Some(dir) = dir else {
        message(hwnd, "没有找到已安装的 RCL。", true);
        return;
    };
    shell_open("open", "explorer.exe", &dir.to_string_lossy(), "");
}

fn run_release_notes() {
    shell_open(
        "open",
        "https://github.com/devcarson88888/Rust-Compiler/releases",
        "",
        "",
    );
}

fn show_more_menu(hwnd: HWND, pt: POINT) {
    let installed = STATE.with(|s| s.borrow().installed);
    unsafe {
        let menu = CreatePopupMenu();
        if menu == 0 {
            return;
        }
        if installed {
            AppendMenuW(menu, MF_STRING, 1, wide("卸载(U)").as_ptr());
            AppendMenuW(menu, MF_STRING, 2, wide("打开安装目录(O)").as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
        } else {
            AppendMenuW(menu, MF_STRING, 3, wide("安装(I)").as_ptr());
        }
        AppendMenuW(menu, MF_STRING, 4, wide("查看发行说明(N)").as_ptr());
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD, pt.x, pt.y, 0, hwnd, ptr::null());
        DestroyMenu(menu);
        match cmd {
            1 => run_uninstall(hwnd),
            2 => run_open_folder(hwnd),
            3 => run_install(hwnd),
            4 => run_release_notes(),
            _ => {}
        }
    }
}

// ---------- window proc ----------

extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_MOUSEMOVE => {
            let pt = POINT {
                x: (lp & 0xFFFF) as i16 as i32,
                y: ((lp >> 16) & 0xFFFF) as i16 as i32,
            };
            let lay = layout();
            let clickable = in_rect(pt, lay.tab_installed)
                || in_rect(pt, lay.tab_available)
                || in_rect(pt, lay.btn_a)
                || in_rect(pt, lay.btn_b)
                || in_rect(pt, lay.btn_more)
                || in_rect(pt, lay.notes)
                || lay.news.iter().any(|r| in_rect(pt, *r));
            let cur = if clickable {
                HAND.with(|h| *h)
            } else {
                ARROW.with(|a| *a)
            };
            unsafe {
                SetCursor(cur);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let pt = POINT {
                x: (lp & 0xFFFF) as i16 as i32,
                y: ((lp >> 16) & 0xFFFF) as i16 as i32,
            };
            let lay = layout();
            let (tab, installed) = STATE.with(|s| {
                let st = s.borrow();
                (st.tab, st.installed)
            });
            if in_rect(pt, lay.tab_installed) {
                STATE.with(|s| s.borrow_mut().tab = 0);
            } else if in_rect(pt, lay.tab_available) {
                STATE.with(|s| s.borrow_mut().tab = 1);
            } else if in_rect(pt, lay.notes) || lay.news.iter().any(|r| in_rect(pt, *r)) {
                run_release_notes();
            } else if in_rect(pt, lay.btn_more) {
                let mut screen = POINT { x: 0, y: 0 };
                unsafe {
                    GetCursorPos(&mut screen);
                }
                show_more_menu(hwnd, screen);
            } else if in_rect(pt, lay.btn_a) {
                if tab == 0 && installed {
                    run_modify(hwnd);
                } else {
                    run_install(hwnd);
                }
            } else if in_rect(pt, lay.btn_b) {
                if tab == 0 && installed {
                    run_launch(hwnd);
                }
            }
            unsafe {
                InvalidateRect(hwnd, ptr::null(), 1);
            }
            0
        }
        WM_COMMAND => 0,
        WM_CLOSE => {
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn main() {
    refresh();

    unsafe {
        let instance = 0usize as HINSTANCE;
        let class_name = wide("RclInstallerWindow");
        let cursor = LoadCursorW(0, IDC_ARROW as LPCWSTR);
        let wc = WNDCLASSEXW {
            cb_size: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            wnd_proc: Some(wnd_proc),
            cls_extra: 0,
            wnd_extra: 0,
            instance,
            icon: 0,
            cursor,
            background: 0,
            menu_name: ptr::null(),
            class_name: class_name.as_ptr(),
            icon_small: 0,
        };
        let atom = RegisterClassExW(&wc);
        if atom == 0 {
            return;
        }

        let mut rect = RECT { left: 0, top: 0, right: CLIENT_W, bottom: CLIENT_H };
        AdjustWindowRectEx(
            &mut rect,
            WS_OVERLAPPEDWINDOW,
            0,
            0,
        );
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        let screen_w = GetSystemMetrics(0);
        let screen_h = GetSystemMetrics(1);
        let x = (screen_w - w) / 2;
        let y = (screen_h - h) / 2;

        let title = wide(&format!("{PRODUCT} - 安装器"));
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            w,
            h,
            0,
            0,
            instance,
            ptr::null_mut(),
        );
        if hwnd == 0 {
            return;
        }
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
