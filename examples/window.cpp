// RCL 混合语言窗口示例 —— C++ 部分（C++ 用了 1 次）
// 与 window.c 一起编译链接成一个 exe：
//   rcl.exe -nologo -I include window.c window.cpp -Fewindow.exe
// 窗口是真正的 Win32 MessageBox 对话框（user32.dll），标题栏 + 文本 + 按钮。
#include <windows.h>

class Window {
public:
    // static 成员：用 Class::method() 调用，无隐式 this。
    static int show(void) {
        // MB_OK | MB_ICONINFORMATION = 0 | 0x40 = 64
        return MessageBoxA(0, "Hello from RCL C++ + C!", "RCL Window", 64);
    }
};

// 供 window.c 的 main 调用；C++ 源文件里函数名按 MSVC 规则改编，
// 链接器凭全局函数表把 C 侧的 call 解析到这个改编名。
int show_window(void) {
    return Window::show();
}
