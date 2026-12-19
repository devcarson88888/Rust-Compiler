/* RCL 混合语言窗口示例 —— C 部分（C 用了 1 次）
 * 编译：rcl.exe -nologo -I include window.c window.cpp -Fewindow.exe
 * 本文件只提供 main，弹窗逻辑在 window.cpp（C++ 用了 1 次）。
 * C 调用 C++ 函数靠链接器的全局函数表解析改编名，无需 extern "C"。
 */

int show_window(void); /* C++ 侧实现，链接器跨文件解析 */

int main(void) {
    return show_window();
}
