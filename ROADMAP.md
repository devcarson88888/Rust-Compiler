# RCL 从零构建编译器 / 链接器生态 — 架构路线图

> 目标：完全自研的 C/C++ 编译器与链接器生态，**不依赖 GCC、G++、clang、LLVM 或 MSVC 二进制**。
> 本文件是分阶段工程计划，不是“一个会话能写完”的承诺。

---

## 0. 现实基线

GCC 本身大约是 **1500 万行以上 C/C++ 代码、30 多年、数千名贡献者** 的产物；再加上 libstdc++、binutils、glibc，
整套“生态”属于十年/百人年量级。所以：

- 能做的：从当前极简 RCL 出发，逐阶段扩大 C 子集，最终得到**自研、可用、有限范围**的编译器/链接器。
- 不能做的：在一个会话里“克隆 GCC/G++ 全家桶”。

下面的路线图按“每阶段都有可运行产物”来切，避免写成空谈。

---

## 1. 当前状态（RCL v0.00.00001）

已实现：
- MSVC 风格参数解析（`RCL [选项] 文件 [/link ...]`）。
- 无参数只显示版本横幅。
- 纯自构建后端：
  - 极简 C 表达式求值（`+ - * / ( )`、十进制/十六进制、注释）。
  - 抽取 `int main(){ return <表达式>; }`。
  - 自写 x64 PE 生成器，代码为 `mov eax, imm32; ret`。
- 不启动任何外部进程，不链接 iostream / C++ 标准库。

未实现：
- 变量、控制流、函数调用、数组、结构体。
- COFF `.obj` 目标文件与多文件链接。
- C++ 前端、名字改编、异常、模板、标准库。

验证过：
```
hello.c  -> hello.exe  退出码 0
ret42.c  -> Ret42.exe  退出码 42（return 6 * 7）
```

---

## 2. 总体架构

```
source.c
   │
   ▼
[Lexer / Preprocessor]     宏、#include、注释、token 流
   │
   ▼
[Parser]                  递归下降 → AST
   │
   ▼
[Sema]                    类型、作用域、符号表、诊断
   │
   ▼
[IR]                      三地址码 → SSA（后续）
   │
   ▼
[Optimizer]               常量折叠、死代码消除、寄存器分配
   │
   ▼
[x64 Codegen]             Microsoft x64 ABI
   │
   ▼
[COFF Object Writer]      .obj（AMD64）
   │
   ▼
[PE Linker]               重定位、符号解析、生成 .exe
   │
   ▼
[Runtime]                 crt0 + 最小 libc
```

贯穿原则：**只用 Rust 标准库，不调用任何外部编译器/链接器二进制。**

---

## 3. 阶段划分与工作量估算

| 阶段 | 交付物 | 关键组件 | 粗估工作量 | 验收标准 |
|---|---|---|---|---|
| A. 语言基线 | 明确的 C 子集规格 | 语法子集、ABI 约定、测试集 | 1–2 人月 | 文档冻结第一个可用子集 |
| B. 词法与预处理 | token 流 | 标识符/数字/字符串、注释、`#define`/`#include` | 2–4 人月 | 能预处理简单头文件 |
| C. 语法分析 | AST | 递归下降、声明、语句、表达式 | 4–8 人月 | 能解析阶段 A 全部样例 |
| D. 语义分析 | 带类型 AST | 作用域、符号表、类型检查、诊断 | 6–12 人月 | 错误代码有明确位置和信息 |
| E. IR + 基础优化 | 可优化 IR | 三地址码、常量折叠、DCE、Phi | 12–24 人月 | 同一程序优化前后行为一致 |
| F. x64 后端 + COFF | `.obj` 文件 | 指令选择、栈帧、重定位记录 | 12–24 人月 | 自生成 `.obj` 能被自写链接器消费 |
| G. PE 链接器 | `.exe` | 符号解析、重定位、PE 头、导入表 | 6–12 人月 | 多 `.obj` 链接成可运行 EXE |
| H. 运行时 + 最小 libc | 可调用库函数 | crt0、`memcpy`、`memset`、`puts` | 12–24 人月 | 无 libc 依赖的程序可运行 |
| I. C++ 前端子集 | C++ 编译能力 | 名字改编、类、继承、重载 | 24–60 人月 | 能编译非模板 C++ 小程序 |
| J. C++ 标准库 | iostream/STL 等价物 | string/vector/iostream/allocator | 60–200 人月 | 基本容器与流可用 |
| K. 工具链生态 | 完整工具链 | `ar`、`as`、调试信息、构建系统 | 24–50 人月 | 能自举构建自身 |

粗略汇总：
- **可用 C 编译器子集：约 3–6 人年。**
- **可用 C++ 子集：再加 2–5 人年。**
- **接近 GCC/G++ 全功能：100+ 人年量级。**

---

## 4. RCL 近期可执行增量（建议接下来 6 步）

保持“不引入 clang/GCC”，每步都产出能运行的二进制：

1. **局部变量与赋值**（✅ 已完成 2026-12-18）
   - 支持 `int a; a = 5; return a;` 和 `int a = 5;` 初始化写法。
   - 引入栈帧（`sub rsp, 0x28` / `add rsp, 0x28`）与栈偏移分配。
   - 表达式支持变量引用：`return a + 2;`。

2. **比较与条件跳转**（✅ 已完成 2026-12-18）
   - `if / else`、`< <= == != > >=`
   - 后端加入 `cmp eax, imm32`、反转条件的 `jcc rel32`、`jmp rel32` 与重定位 patch 表。

| 步骤 | 新能力 | 验收示例 |
|---|---|---|
| 3 | `while` / `for`（✅ 已完成 2026-12-18） | 循环累加后返回正确值；后端用 `jmp rel32` 回跳 |
| 4 | 函数定义与调用（✅ 已完成 2026-12-18） | `int add(int a,int b)`，遵循 Microsoft x64 ABI；`call rel32` 符号回填 |
| 5 | COFF 目标文件 + 多文件链接（✅ 已完成 2026-12-18） | `a.c` + `b.c` → 一个 EXE；`/c` 生成标准 AMD64 COFF `.obj`；`.c`/`.obj` 可混合输入 |
| 6 | 最小 libc + crt0（✅ 已完成 2026-12-18） | `puts("hi")` 输出 `hi`；内置 IAT/导入表 + crt0 启动桩；PE 双段 `.text`/`.idata` |
| 6b | libc 扩展：`printf` / `strlen`（✅ 已完成 2026-12-18） | `printf("n=%d\n", strlen("abc"))` 输出并正确退出；`%d`/`%s`、字符串参数进任意参数寄存器、变参 AL=0 |
| 6c | 头文件驱动的 libc + `scanf("%d", &变量)`（✅ 已完成 2026-12-18） | `rcl/include/` 收录 mingw-w64 公共领域 `stdio.h` 及其依赖头；解析器不再硬编码 scanf 命令；`guessnumber.c` 打印提示、从 stdin 读整数并输出 `You guessed: N` |
| 6d | C++ 子集前端（阶段 I 起步，✅ 已完成 2026-12-18） | `.cpp` 源文件；`bool`/`true`/`false`；函数重载（按参数个数）；`class`/`struct` 对象实例（`Math m;`，栈上字段布局）、普通成员函数经对象调用并隐式传 `this`（RCX）、`this->field` 读写；只有 `static` 方法可用 `Class::method()`；MSVC 风格名字改编（全局 `YA`/静态成员 `SA`/实例成员 `QEAA`）写进 COFF 符号表，跨 `.cpp` 按改编名链接。`cppdemo.cpp` 退出码 94、跨文件 `cpp_link.exe` 退出码 37；暂不含构造/析构/继承/模板 |
| 6e | C 语法与运算符补全（✅ 已完成 2026-12-18） | 编译期 `ExprParser` 与运行时 `RtExpr` 同步扩展到完整优先级链：`%` `/`、按位 `& \| ^ ~ << >>`、比较 `< <= == != > >=`、逻辑 `&& \|\| !`（`&&`/`\|\|` 短路，用 rel32 patch）、三元 `?:`。语句层：自增自减 `++ --`、复合赋值 `+= -= *= /= %= &= \|= ^= <<= >>=`（展开为 `a = a op b`）；`do/while` 后测试循环；`break`/`continue`（`LOOP_STACK` + 编译期信号）；`switch/case/default`（case 比较跳转 + 隐式 break）；一维数组 `int a[N]` + `a[i]` 读写（`[rsp+rax*4+base]` SIB 寻址）。新增 `examples/allfeatures.c` 综合样例退出码 81；`cargo test` 32 项全过 |
| 6f | 补全此前声明暂不支持的六项（✅ 已完成 2026-12-18） | **逗号表达式**：`ExprParser::comma()` / `RtExpr::comma()`，函数实参仍按单表达式分隔；**递归**：编译期有界展开、运行时 `call rel32`；**`goto`/标签**：`Label`/`Goto` AST + 函数末尾回填；**指针**：`int *p` / `&x` / `*p`，8 字节地址槽与 64 位读写；**浮点**：`double` 局部变量/形参、SSE 算术、XMM 返回、`printf %f` 的 GP 镜像；**多维数组**：`int a[R][C]...` 行优先线性化，下标运行时求值。新增 `examples/allfeatures2.c`，退出码 149；`cargo test` 38 项全过 |

完成这 6 步后，RCL 才从“表达式玩具”变成**真正的最小 C 工具链**；6d 在此之上开出第一个可运行的 C++ 子集，6e 补全 C 语法与运算符，6f 补齐逗号/递归/`goto`/指针/浮点/多维数组。

---

## 5. 关键技术决策

- **ABI**：Windows x64 使用 Microsoft ABI（RCX/RDX/R8/R9 传参，shadow space 32 字节）。
- **目标文件格式**：COFF AMD64，与 PE 链接器天然匹配。
- **IR 策略**：先三地址码，稳定后再引入 SSA；不要一上来写完整 LLVM 级 IR。
- **优化顺序**：常量折叠 → 死代码消除 → 简单窥孔优化 → 最后再做寄存器分配。
- **测试方式**：用已知退出码的自写 `.c` 程序做回归，不依赖 GCC/clang 作为 oracle。
- **C++ 策略**：放到 C 后端稳定之后；先做名字改编和类布局，模板/异常最后做。

---

## 6. 近期 6 步的具体验收样例

1. 变量：`int x; x = 3; return x + 2;` → 退出码 5。
2. 分支：`if (1) return 10; else return 20;` → 退出码 10。
- 循环：`int i=0; while(i<3) i=i+1; return i;` → 退出码 3。
4. 函数：`int add(int a,int b){return a+b;} int main(){return add(2,3);}` → 退出码 5（✅ 已验证；另测 `add(6,7)*2`=26、嵌套 `twice(twice(3))`=12、跨函数 `sum/max`=13）。
5. 多文件：`main.c` 调用 `add.c` 里的函数 → 链接成功并正确退出（✅ 已验证：`mf_main.c`+`mf_math.c`→5；嵌套/长函数名→53；`/c` 生成 `.obj` 再链接→5；`.c`+`.obj` 混合→5）。
6. libc：`puts("ok"); return 0;` → 控制台输出 `ok`，退出码 0（✅ 已验证：`puts("hi")`→输出 hi/退出 0；多次输出+`\n` 转义→逐行输出/退出 7；跨文件+puts+obj 链接→start/from lib/退出 42）。
7. libc 扩展：`printf("hello %d\n", 42)` → 输出 `hello 42`；`return strlen("hello")` → 退出码 5（✅ 已验证：`printf` `%d`/`%s`、字符串实参进 R8、`strlen` 编译期折叠与运行时 IAT 调用、`printf`+`strlen` 混合、跨文件/obj 链接均正确）。
8. libc 输入：`guessnumber.c` 用 `#include <stdio.h>`（mingw-w64 公共领域真头文件）+ `scanf("%d", &guess)` 读取标准输入 → 输出 `Guess the number!` / `Please input your guess.` / `You guessed: 42`（✅ 已验证：管道输入 42，退出码 0；依赖头齐全，编译无警告）。DLL 仍用 Windows 自带的 msvcrt.dll，不打包系统 DLL。
9. C++ 子集：`examples/cppdemo.cpp` 用 `.cpp` + `bool`/重载/对象实例 `m.twice(4)`/`this->value`/`static` 方法 `StaticMath::twice(4)` → 退出码 94 = 5+6+8+30+8+30+7（✅ 已验证）；非静态方法用 `Class::method()` 报错退出码 1；跨文件 `cpp_main.cpp`+`cpp_math.cpp` 按静态成员改编名链接 → 退出码 37 = 25+12。另修复表达式临时槽：同层顺序运算复用同一槽，长连加不再耗尽槽位。
10. 语法补全：`examples/allfeatures.c` 综合数组/取模/`&&`/三元/`switch`/复合赋值 → 退出码 81（✅ 已验证）。逐项验证：`17%5`=2、`1<<4`=16、`6&3`=2、`~0+1`=0、`!0`=1、比较与逻辑 13 项、短路副作用（`0 && five()` 右侧不执行）、自增自减/复合赋值 14 项、`do/while` 与 `break/continue` 7 项、`switch/case/default` 6 项、三元含嵌套 6 项、数组读写 5 项，全部正确。`cargo test` 32 项全过。
11. 六项此前不支持的语法（✅ 已验证）：逗号表达式 `1,2,5`=5、`a,b`=2；递归 `fact(5)`=120、`fib(10)`=55；`goto` 后向循环=5、前向跳过=1；指针 `*p=9`、重指向、解引用读写；浮点 `1.5+2.25`=3.75、`double` 函数 `first/second/sum` 形参顺序正确、`printf("%f")` 三个浮点实参正确；多维数组 `int a[2][3]` 与 `int a[2][2][2]` 行优先读写正确。`examples/allfeatures2.c` 综合六项 → 退出码 149。`cargo test` 38 项全过。
12. Win32 窗口 + 混合语言链接（✅ 已验证）：`include/windows.h` 声明的 Win32 API 生成 IAT 导入，`MessageBoxA` → `user32.dll`，`GetModuleHandle*` → `kernel32.dll`。`examples/window.c`（C 侧 `main`）+ `examples/window.cpp`（C++ 侧 `static` 成员弹窗）一次编译链接成一个 exe（链接 2 个目标文件）：C 调用 C++ 改编名靠链接器全局函数表解析，无需 `extern "C"`。运行后弹出真实 Win32 对话框（标题 `RCL Window`，正文 `Hello from RCL C++ + C!`，信息图标 + 确定按钮），PE 导入表含 `user32.dll`/`MessageBoxA`。`cargo test` 40 项全过。
13. 系统库头文件 + DLL 二进制（✅ 已验证）：新增 `/dll`（生成带 `.edata` 导出表、`IMAGE_FILE_DLL` 特征位、`DllMain` 桩的 PE DLL）与 `/export:<名字>`（可重复，支持 `别名=内部名`）。`examples/mylib.c` 导出 `add/mul/square` → `mylib.dll` 经 Python `ctypes.CDLL` 加载并调用，得 5/42/81，证明导出表被真实加载器识别。新增 `@dllimport <dll> <符号...>` 声明（头文件驱动自定义 DLL 导入），`include/mylib.h` + `examples/uselib.c` 通过 IAT 调用 mylib.dll，退出码 128=5+42+81。扩充头文件库：`stdlib.h`/`string.h`/`ctype.h`/`time.h` 与扩展的 `windows.h`（覆盖 user32/kernel32/advapi32/msvcrt），`examples/libdemo.c` 一次引入五个头文件，导入表含三个系统 DLL，退出码 132。`cargo test` 44 项全过。
14. MSVC 风格安装器（✅ 已验证）：`installer/` 纯 Rust 零依赖 `setup.exe`，`build.rs` 递归 harvest 39 个文件（含 `include/sdks/_mingw_ddk.h`）嵌入单个 3.1 MB 可执行文件。安装写入用户 PATH + `RCL_HOME`、注册 `HKCU\...\Uninstall\RCL`、创建开始菜单 `RCL Developer Command Prompt`；`rclvars.bat` 为 `vcvarsall.bat` 对应物。实测：安装 41 个文件 → 从 PATH 调用 `rcl` 编译 `hello.c`（输出 `Hello, world!` rc=0）与 `libdemo.c`（rc=132）→ 生成 DLL 经 ctypes 得 5/42/81 → 卸载后目录/PATH/RCL_HOME/注册表/快捷方式全部清除。Git Bash 斜杠参数改写（`/quiet` → `.../PortableGit/quiet`）已加检测并拒绝。
15. 图形界面安装器（✅ 已验证）：按用户提供的 Visual Studio Installer 截图，新增 `rcl-installer.exe`——原生 Win32 GDI 自绘，零依赖。深色主题：标题、**已安装 / 可用** 标签页（蓝色下划线指示）、产品卡片（名称/版本/安装目录/发行说明）、**修改 / 启动 / 更多** 按钮、`更多` 弹出菜单（卸载/打开安装目录/发行说明）、开发人员新闻侧栏、帮助与版本信息。桌面截图确认外观与交互：标签切换、弹出菜单、点击「修改」成功重装并弹窗提示。修复关键 bug：GUI 进程内 PowerShell/reg 子进程被拒（code 5）导致 PATH 被写坏——改为原生 advapi32 注册表 API（`RegOpenKeyExW`/`RegQueryValueExW`/`RegSetValueExW`/`RegDeleteTreeW`），并加空 PATH 读取保护（读不到就中止，绝不覆盖）。开始菜单项改为 `.bat` 启动器避开 COM 依赖；卸载只在 RCL_HOME 匹配时清除，避免误删其他安装。

---

## 7. 风险与缓解

| 风险 | 影响 | 缓解 |
|---|---|---|
| C++ 模板 / 异常 / RTTI | 复杂度爆炸 | 明确放到最后阶段，先只支持 C |
| ABI 细节错误 | 生成代码无法运行 | 每阶段用最小可运行样例验证 |
| 优化器引入错误 | 行为不一致 | 优化前后都跑回归集 |
| 标准库体量巨大 | 长期拖累 | 只实现高频子集，按需扩展 |
| 单开发者精力有限 | 进度不可控 | 每阶段可独立交付，不追求一次性完成 |

---

## 8. 结论

“从零做出 GCC/G++ 级别生态”是**多团队、多年**的工程；但从当前 RCL 出发，
按 A→H 阶段推进，先得到一个**自研、不依赖 clang/GCC 的最小 C 工具链**，是完全可执行的。

建议顺序：**先完成第 4 节的 6 个增量**，再评估是否进入 C++ 前端。
