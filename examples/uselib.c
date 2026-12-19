/* 从 mylib.dll 导入 add/mul/square 并调用。
 * 编译：rcl -nologo -I include uselib.c -Feuselib.exe
 * 运行：把 uselib.exe 与 mylib.dll 放在同一目录。
 * 期望退出码：add(2,3)=5 + mul(6,7)=42 + square(9)=81 = 128。
 */
#include <mylib.h>

int main(void) {
    int a;
    int b;
    int c;
    a = add(2, 3);
    b = mul(6, 7);
    c = square(9);
    return a + b + c;
}
