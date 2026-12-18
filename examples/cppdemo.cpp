// RCL C++ 子集样例：对象实例 + this + static 成员 + 重载 + bool。
// 用 rcl.exe cppdemo.cpp -Fecppdemo.exe 编译运行。

// 普通成员函数必须通过对象调用，编译器自动把对象地址作为 this 传入 RCX。
class Math {
public:
    int twice(int x) { return x + x; }
    int add(int a, int b) { return a + b; }
};

// 只有 static 成员函数才能写成 Class::method(...)，没有隐式 this。
class StaticMath {
public:
    static int twice(int x) { return x + x; }
    static int add(int a, int b) { return a + b; }
};

// 字段 + this->field：对象本体在调用方栈帧上，字段读写经 this 指针。
class Counter {
public:
    int value;
    int add(int x) { this->value = this->value + x; return this->value; }
};

// 全局函数重载：同名不同参数个数
int add(int a, int b) { return a + b; }
int add(int a, int b, int c) { return a + b + c; }

int main(void) {
    bool flag = true;                 // bool 字面量
    Math m;                           // 对象实例
    Counter counter;
    int a = add(2, 3);                // 2 参重载 -> 5
    int b = add(1, 2, 3);             // 3 参重载 -> 6
    int c = m.twice(4);               // 实例成员 -> 8
    int d = m.add(10, 20);            // 实例成员 -> 30
    int e = StaticMath::twice(4);     // 静态成员 -> 8
    int f = StaticMath::add(10, 20);  // 静态成员 -> 30
    int g = counter.add(7);           // this->value -> 7
    if (flag == true) {
        return a + b + c + d + e + f + g; // 5+6+8+30+8+30+7 = 94
    }
    return 0;
}
