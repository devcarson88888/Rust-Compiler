/* RCL 自定义 DLL 导入声明示例（配合 examples/mylib.dll）。
 * @dllimport <dll> <符号...> 告诉 rcl 这些函数来自指定 DLL，
 * 调用时生成 IAT 间接调用（Microsoft x64，最多 4 个整数/字符串实参）。
 */
@dllimport mylib.dll add mul square

int add(int a, int b);
int mul(int a, int b);
int square(int x);
