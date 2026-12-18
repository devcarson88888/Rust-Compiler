// RCL C++ 子集样例：函数重载 + class 静态成员函数 + bool 字面量。
// 用 rcl.exe cppdemo.cpp -Fecppdemo.exe 编译运行。

class Math {
public:
    int twice(int x) { return x + x; }
    int add(int a, int b) { return a + b; }
};

// 全局函数重载：同名不同参数个数
int add(int a, int b) { return a + b; }
int add(int a, int b, int c) { return a + b + c; }

int main(void) {
    bool flag = true;              // bool 字面量
    int a = add(2, 3);             // 2 参重载 -> 5
    int b = add(1, 2, 3);          // 3 参重载 -> 6
    int c = Math::twice(4);        // class 成员函数 -> 8
    int d = Math::add(10, 20);     // class 成员函数 -> 30
    if (flag == true) return a + b + c + d; // 5 + 6 + 8 + 30 = 49
    return 0;
}
