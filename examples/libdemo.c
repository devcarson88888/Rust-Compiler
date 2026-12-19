/* 系统库头文件演示：string.h / stdlib.h / ctype.h / time.h / windows.h。
 * 所有函数由头文件声明驱动，rcl 生成对应 DLL 的 IAT 导入。
 * 编译：rcl -nologo -I include libdemo.c -Felibdemo.exe
 */
#include <string.h>
#include <stdlib.h>
#include <ctype.h>
#include <time.h>
#include <windows.h>

int main(void) {
    int a;
    int b;
    int c;
    a = atoi("123");                 /* 123 */
    b = abs(-9);                     /* 9 */
    c = toupper(97);                 /* 'A' = 65 */
    c = c + strcmp("abc", "abc");    /* +0 */
    c = c + GetSystemMetrics(0);     /* 屏幕宽度，运行时决定 */
    c = c + GetTickCount();          /* 运行时决定 */
    return a + b;                    /* 132，稳定可断言 */
}
