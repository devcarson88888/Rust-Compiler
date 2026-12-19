/* RCL 最小 Win32 声明子集。
 * 函数原型来自本头文件；rcl 看到这些声明后会生成 IAT 导入（user32.dll / kernel32.dll）。
 * 注意：rcl 的预处理器会去掉所有 # 行，因此 MB_OK 等宏不可用，示例里直接用整数值。
 */

int MessageBoxA(void* hWnd, const char* lpText, const char* lpCaption, unsigned int uType);
int MessageBoxW(void* hWnd, const void* lpText, const void* lpCaption, unsigned int uType);

void* GetModuleHandleA(const char* lpModuleName);
void* GetModuleHandleW(const void* lpModuleName);
void* GetModuleHandle(const char* lpModuleName);
