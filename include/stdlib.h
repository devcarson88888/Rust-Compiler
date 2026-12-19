/* RCL 标准库声明整数子集（msvcrt.dll，IAT 导入）。
 * 只收录 rcl 能正确传参的函数；malloc/free 等返回指针的可声明，
 * 但 rcl 的 int 变量槽存 64 位指针，暂按整数处理。
 */
int abs(int n);
int labs(int n);
int atoi(const char* str);
int atol(const char* str);
int atoi64(const char* str);
int rand(void);
void srand(int seed);
void exit(int code);
