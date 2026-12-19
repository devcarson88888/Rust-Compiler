/* RCL DLL 示例：导出多个整数函数，供 EXE 通过 IAT 导入调用。
 * 编译：rcl -nologo -dll -export:add -export:mul -export:square -Femylib.dll mylib.c
 */

int add(int a, int b) {
    return a + b;
}

int mul(int a, int b) {
    return a * b;
}

int square(int x) {
    return x * x;
}
