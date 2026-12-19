/* RCL Win32 声明子集（IAT 导入，由头文件原型驱动）。
 * rcl 预处理器去掉所有 # 行并只收集函数声明，因此 MB_OK 等宏不可用，
 * 示例里直接用整数值。导入表按 is_win32_api/import_dll 映射到对应系统 DLL。
 */

/* ---- user32.dll ---- */
int MessageBoxA(void* hWnd, const char* lpText, const char* lpCaption, unsigned int uType);
int MessageBoxW(void* hWnd, const void* lpText, const void* lpCaption, unsigned int uType);
int MessageBoxExA(void* hWnd, const char* lpText, const char* lpCaption, unsigned int uType, unsigned short wLanguageId);
int MessageBoxExW(void* hWnd, const void* lpText, const void* lpCaption, unsigned int uType, unsigned short wLanguageId);
int MessageBeep(unsigned int uType);
int GetSystemMetrics(int nIndex);
void* GetDesktopWindow(void);
void* GetForegroundWindow(void);
void* GetFocus(void);
void* GetActiveWindow(void);
int GetKeyState(int nVirtKey);
int GetAsyncKeyState(int vKey);

/* ---- kernel32.dll ---- */
void* GetModuleHandleA(const char* lpModuleName);
void* GetModuleHandleW(const void* lpModuleName);
void* GetModuleHandle(const char* lpModuleName);
void* GetStdHandle(int nStdHandle);
int WriteFile(void* hFile, const void* lpBuffer, int nNumberOfBytesToWrite, int lpNumberOfBytesWritten, void* lpOverlapped);
void ExitProcess(int uExitCode);
void Sleep(int dwMilliseconds);
int Beep(int dwFreq, int dwDuration);
int GetLastError(void);
void* LoadLibraryA(const char* lpLibFileName);
void* LoadLibraryW(const void* lpLibFileName);
void* GetProcAddress(void* hModule, const char* lpProcName);
int GetTickCount(void);
int GetCurrentProcessId(void);
int GetCurrentThreadId(void);
int GetACP(void);
int GetConsoleMode(void* hConsoleHandle, int lpMode);
int SetConsoleMode(void* hConsoleHandle, int dwMode);
int FlushConsoleInputBuffer(void* hConsoleHandle);

/* ---- advapi32.dll ---- */
void* GetCurrentProcess(void);
int GetUserNameA(char* lpBuffer, int lpnSize);
int GetUserNameW(void* lpBuffer, int lpnSize);
