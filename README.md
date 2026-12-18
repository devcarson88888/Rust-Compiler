# RCL — DevCarson88888 (R) C/C++ 优化编译器 / 链接器

`RCL [选项] 文件 [/link ...]`

一个 **完全自构建** 的 MSVC 风格 C/C++ 编译器 + 链接器，用 Rust 写成，**零外部 crate、不依赖 clang/GCC、不调用任何外部工具**。源码先编译成标准 AMD64 COFF `.obj`，再由内置链接器合成 x64 PE `.exe`。导入表指向 Windows 自带的 `msvcrt.dll`。

> 版本：0.00.00001　支持 C 子集与一个可运行的 C++ 子集（见第 4 节）；不支持 iostream 等 C++ 标准库。

---

## 1. 构建

需要 Rust 工具链（`rustc` / `cargo`，建议用 [rustup](https://rustup.rs/) 安装）。

```bash
cd rcl
cargo build --release
```

产物：`target/release/rcl.exe`

跑测试（当前 23 项全过）：

```bash
cargo test
```

> 预置的头文件位于 `include/`（`rcl.exe` 同级目录）。若你把 `rcl.exe` 单独拷到别处，请把整个 `include/` 目录一起带上，或用 `/I` 指定头文件路径。

---

## 2. 编译 C 程序

把 `target/release/` 加入 PATH，或直接用全路径调用：

```powershell
# 单个文件，输出 app.exe
rcl.exe main.c -Feapp.exe

# 多文件编译并链接
rcl.exe main.c util.c -Feapp.exe

# 只编译，不链接，生成 util.obj
rcl.exe -c util.c

# 链接已有目标文件
rcl.exe main.obj util.obj -Feapp.exe

# 编译 C++ 子集源文件
rcl.exe demo.cpp -Fedemo.exe
```

命令行选项：

| 选项 | 作用 |
| --- | --- |
| `/Fe<文件>` | 输出 EXE 文件名 |
| `/Fo<文件>` | `-c` 时输出目标文件名（单源文件） |
| `/c` | 只编译生成 `.obj`，不链接 |
| `/nologo` | 不显示版权横幅 |
| `/?` `/help` | 显示帮助 |
| `/link <选项...>` | 解析但内置链接器忽略 |
| `/I<目录>` | 追加头文件搜索路径 |

直接运行 `rcl.exe`（不带参数）只打印版权横幅和用法；`/O1` `/O2` `/Od` `/Ox` `/Zi` `/Z7` `/D` `/W0..4` `/WX` 等选项可解析。

> **Windows / Git Bash 注意**：Git Bash（MSYS）会把 `/Feapp.exe` 这类以 `/` 开头的参数改写成路径，导致编译失败。请用 **PowerShell / cmd**，或改用短横线形式 `-Feapp.exe`、`-c`、`-nologo`。

---

## 3. 快速示例

`examples/guessnumber.c`：

```c
#include <stdio.h>

int main(void) {
    puts("Guess the number!");
    puts("Please input your guess.");
    int guess;
    scanf("%d", &guess);
    printf("You guessed: %d\n", guess);
    return 0;
}
```

编译并运行（在 PowerShell 里）：

```powershell
rcl.exe examples/guessnumber.c -Feapp.exe
"42" | .\app.exe
```

输出：

```
Guess the number!
Please input your guess.
You guessed: 42
```

---

## 4. 当前支持的 C 子集

- 多个 `int` 函数，最多 4 个 `int` 形参，遵循 **Microsoft x64 ABI**（RCX/RDX/R8/R9 传参 + shadow space）
- `int` 局部变量、赋值、`return`
- 控制流：`if / else`、`while`、`for`
- 比较运算：`<` `<=` `==` `!=` `>` `>=`，以及基础算术
- 标准注释 `/* ... */` 与 `// ...`
- 库函数由**头文件声明驱动**：`#include <stdio.h>` 提供
  - `puts(const char*)` — 输出字符串
  - `printf(const char*, ...)` — 支持 `%d` / `%s`，格式串后最多 3 个实参
  - `scanf("%d", &变量)` — 从 stdin 读整数写回局部变量
  - `strlen(const char*)` — 字面量编译期折叠，其余通过 IAT 调用

头文件来自 **mingw-w64（Public Domain）**，含依赖头与 `DISCLAIMER.PD` 许可证声明；`strlen` 的兼容声明补在 `stdio.h` 末尾。

不下载、不打包 `msvcrt.dll`：它是 Windows 系统组件，生成的 PE 通过导入表引用系统自带版本即可。

### C++ 子集（`.cpp`）

在 C 子集基础上，`.cpp` 源文件额外支持：

- `bool` / `true` / `false`（按 int 处理，1 / 0）
- **函数重载**：同名函数按参数个数区分（如 `add(int,int)` 与 `add(int,int,int)`）
- **`class` / `struct` 对象实例**：`Math m;` 在调用方栈帧上分配对象（int 字段，4 字节对齐）
- **普通成员函数**：必须用对象调用 `m.twice(4)`；编译器把对象地址作为隐式 `this` 放进 RCX，显式参数顺延到 RDX/R8/R9。直接写 `Math::twice(4)` 会报错
- **`static` 成员函数**：没有 `this`，可以且只能通过 `Class::method(...)` 调用
- **`this->field`**：实例方法内可读写对象字段
- **MSVC 风格名字改编**：全局 `?add@@YAHHH@Z`、静态成员 `?twice@Math@@SAHH@Z`、实例成员 `?twice@Math@@QEAAHH@Z`，写进 COFF 符号表；跨 `.cpp` 按改编名链接
- C 源文件（`.c`）的函数名保持原样，与既有 `.obj` 完全兼容

`examples/cppdemo.cpp` 是完整样例（对象调用 + `this` + static + 重载 + bool），退出码 94：

```cpp
class Math {
public:
    int twice(int x) { return x + x; }
    int add(int a, int b) { return a + b; }
};
class StaticMath {
public:
    static int twice(int x) { return x + x; }
};
class Counter {
public:
    int value;
    int add(int x) { this->value = this->value + x; return this->value; }
};
int main(void) {
    Math m;
    Counter counter;
    int c = m.twice(4);             // 8  (this = &m)
    int e = StaticMath::twice(4);   // 8  (static, 无 this)
    int g = counter.add(7);         // 7  (this->value)
    return c + e + g;              // 完整样例还包含重载与 bool，总计 94
}
```

```
rcl.exe examples/cppdemo.cpp -Fecppdemo.exe
.\cppdemo.exe    # 退出码 94
```

**暂不支持**：构造函数 / 析构函数、继承、虚函数、多字段数组、模板、异常、引用语义、`iostream` / STL。这些属于后续阶段（见 `ROADMAP.md` 阶段 I/J）。

---

## 5. 目录结构

```
rcl/
├── src/main.rs          # 编译器 + 链接器全部逻辑（词法/语法/后端/COFF/PE）
├── include/             # mingw-w64 公共领域头文件 + 许可证
│   ├── stdio.h
│   └── ...
├── examples/
│   └── guessnumber.c    # 猜数字示例
├── ROADMAP.md           # 阶段规划与完成状态
├── Cargo.toml
└── README.md
```

详细设计路线见 [ROADMAP.md](ROADMAP.md)。

---

## 6. 许可证

头文件来自 mingw-w64，属公共领域，见 `include/DISCLAIMER.PD` 与 `include/DISCLAIMER`。RCL 本身代码按仓库协议使用。
