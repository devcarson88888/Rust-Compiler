/* RCL 字符串库声明（声明来自 msvcrt.dll，由 rcl 生成 IAT 导入）。
 * 函数原型取自 Microsoft CRT；rcl 预处理器只收集声明，忽略 # 指令与宏。
 * 支持整数/字符串/指针实参（<=4 个），浮点形参函数暂不收录。
 */
int strlen(const char* str);
int strcmp(const char* a, const char* b);
int stricmp(const char* a, const char* b);
int strncmp(const char* a, const char* b, int n);
char* strchr(const char* str, int c);
char* strrchr(const char* str, int c);
