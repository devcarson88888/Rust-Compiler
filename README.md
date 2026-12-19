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

跑测试（当前 38 项全过）：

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
- **算术运算**：`+` `-` `*` `/` `%`，一元 `-` `+`
- **按位运算**：`&` `|` `^` `~` `<<` `>>`
- **比较运算**：`<` `<=` `==` `!=` `>` `>=`
- **逻辑运算**：`&&` `||` `!`（`&&` / `||` 为短路求值）；**三元**：`cond ? a : b`
- 控制流：`if / else`、`while`、`for`、**`do / while`**、**`break` / `continue`**、**`switch / case / default`**
- **自增自减**：`i++` `++i` `i--` `--i`；**复合赋值**：`+=` `-=` `*=` `/=` `%=` `&=` `|=` `^=` `<<=` `>>=`
- **数组**：`int a[N];` / `int a[R][C]...;`（最多 4 维、总元素 ≤ 20），`a[i][j]` 下标运行时求值，按行优先线性化
- **指针**：`int *p;`、`&x`、`*p` 读写，栈槽保存完整 64 位地址
- **递归**：函数可调用自身；编译期模拟有界展开，运行时用 `call rel32`
- **浮点**：`double` / `float` 局部变量与形参、SSE 算术、double 返回值、`printf %f/%g/%e`
- **`goto` / 标签**：`goto label;` 与 `label:`，运行时回填跳转
- **逗号表达式**：`(1, 2, 3)`、函数实参仍按逗号分隔
- 标准注释 `/* ... */` 与 `// ...`
- 库函数由**头文件声明驱动**：`#include <stdio.h>` 提供
  - `puts(const char*)` — 输出字符串
  - `printf(const char*, ...)` — 支持 `%d` / `%s` / `%f`，格式串后最多 3 个实参
  - `scanf("%d", &变量)` — 从 stdin 读整数写回局部变量
  - `strlen(const char*)` — 字面量编译期折叠，其余通过 IAT 调用

综合样例 `examples/allfeatures.c` 覆盖基础新语法，退出码 81；`examples/allfeatures2.c` 覆盖逗号表达式、递归、`goto`、指针、浮点、多维数组，退出码 149。局部变量区固定在 `[rsp+0x20..0x4F]`，表达式临时区从 `0x50` 起，指针/数组/浮点变量不要超过局部变量区容量。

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

### Windows 窗口 + C/C++ 混合链接（`.c` + `.cpp`）

一次编译同时传 `.c` 和 `.cpp`，会各编译一次再链接成**一个 exe**，C 调用 C++ 函数靠链接器全局函数表解析改编名，无需 `extern "C"`。

`#include <windows.h>` 提供最小 Win32 声明（rcl 自带）。凡在该头文件里声明过的下列 API 会生成 **IAT 导入**（按名字自动选 `user32.dll` / `kernel32.dll`）：

- `MessageBoxA` / `MessageBoxW` / `MessageBoxExA` / `MessageBoxExW`（字符串字面量或整数实参，最多 4 个）
- `GetModuleHandleA/W`、`GetStdHandle`、`WriteFile`、`ExitProcess`、`Sleep`、`Beep`、`GetLastError`、`LoadLibraryA/W`、`GetProcAddress`

综合样例 `examples/window.c` + `examples/window.cpp`：`window.c` 提供 `main` 并调用 C++ 侧 `show_window()`，`window.cpp` 用 `static` 成员函数弹窗，弹出真实的 Win32 对话框（标题 `RCL Window`，正文 `Hello from RCL C++ + C!`）：

```powershell
rcl.exe -nologo -I include examples/window.c examples/window.cpp -Fewindow.exe
.\examples\window.exe
```

生成的 PE 导入表含 `user32.dll` 与 `MessageBoxA`；窗口是模态对话框，点“确定”后进程退出。

> 限制：rcl 目前没有函数指针 / `struct` 布局 / 全局变量，所以窗口用 `MessageBoxA`（系统自带窗口类）实现，而不是 `CreateWindowEx` + `WndProc` 自绘窗口。

### 系统库头文件 + DLL 二进制

rcl 支持两类“库”：

**1. 头文件库（编译期声明 → 导入表）**。`include/` 下每个头文件的函数原型都会驱动 IAT 导入，按函数名字自动落到对应系统 DLL：

| 头文件 | 覆盖函数（节选） | 导入 DLL |
|---|---|---|
| `stdio.h` | `printf` / `puts` / `strlen` / `scanf` | `msvcrt.dll` |
| `stdlib.h` | `abs` / `atoi` / `rand` / `srand` / `exit` | `msvcrt.dll` |
| `string.h` | `strcmp` / `stricmp` / `strncmp` / `strchr` | `msvcrt.dll` |
| `ctype.h` | `toupper` / `tolower` / `isdigit` / `isalpha` | `msvcrt.dll` |
| `time.h` | `time` / `clock` / `difftime` | `msvcrt.dll` |
| `windows.h` | `MessageBoxA` / `GetTickCount` / `GetSystemMetrics` / `LoadLibraryA` … | `user32.dll` / `kernel32.dll` / `advapi32.dll` |

综合样例 `examples/libdemo.c` 一次引入五个头文件，运行退出码 132：

```powershell
rcl.exe -nologo -I include examples/libdemo.c -Felibdemo.exe
.\examples\libdemo.exe
echo $LASTEXITCODE   # 132
```

> 限制：只收录能用 ≤4 个整数/字符串/指针实参调用的函数；浮点形参函数（`sqrt` / `pow` 等）和 C++ `iostream`/STL 暂不支持。

**2. DLL 二进制（`/dll` + `/export`）**。`-dll` 让链接器生成真正的 PE DLL：入口是恒返回 TRUE 的 `DllMain`，追加 `.edata` 导出表，设置 `IMAGE_FILE_DLL` 特征位。`/export:<名字>` 指定导出函数，可重复；`/export:别名=内部名` 支持改名（C++ 改编名很有用）。

```powershell
# 生成导出 add/mul/square 的 DLL
rcl.exe -nologo -dll -export:add -export:mul -export:square -Femylib.dll examples/mylib.c
```

生成的 `mylib.dll` 可被 Python `ctypes` 或任何 Win32 程序加载：

```python
import ctypes
dll = ctypes.CDLL("mylib.dll")
assert dll.add(2, 3) == 5
```

**3. 用 DLL（`@dllimport`）**。调用方头文件用 `@dllimport <dll> <符号...>` 声明符号来自哪个 DLL，rcl 生成 IAT 间接调用。`examples/uselib.c` + `include/mylib.h` 是完整示例：

```c
/* mylib.h */
@dllimport mylib.dll add mul square
int add(int a, int b);
```

```powershell
rcl.exe -nologo -I include examples/uselib.c -Feuselib.exe
# uselib.exe 与 mylib.dll 放同一目录，运行退出码 128 (=5+42+81)
```

---

## 5. make all — 编译全部 C / C++ 样例

仓库根目录的 `Makefile` 用 GNU make 驱动 RCL，把 `examples/` 下所有 `.c`
与 `.cpp` 各编译成 exe 和 obj。从 `rcl/` 目录运行：

```bash
make            # 等价于 make all
make all
make clean      # 删除 build/
make rebuild    # clean + all
```

若系统 PATH 里没有 make，可用 w64devkit 自带的，例如：

```bash
"/c/Users/Administrator/新建文件夹/w64devkit/bin/make.exe" all
```

> 如果 make 默认调用 `cmd.exe` 导致 `target/release/rcl.exe` 被拆开，显式指定 w64devkit 的 sh：
>
> ```bash
> "/c/Users/Administrator/新建文件夹/w64devkit/bin/make.exe" SHELL="C:/Users/Administrator/新建文件夹/w64devkit/bin/sh.exe" all
> ```

`Makefile` 会在缺少 `target/release/rcl.exe` 时自动执行 `cargo build --release`
先构建编译器。`rcl.exe` 是 Windows 程序，只接受相对 / Windows 路径，
Makefile 全部使用相对路径，规避 Git Bash 的 `/c/...` 路径问题。

产物：

```
build/
├── exe/    guessnumber.exe  cppdemo.exe   # 可执行程序
└── obj/    guessnumber.obj  cppdemo.obj   # COFF 目标文件
```

支持增量构建：源码未改动时再次 `make` 会跳过。

---

## 6. VS Code 集成

仓库自带 `.vscode/` 配置，直接用 VS Code 打开 `rcl/` 文件夹即可：

- **Ctrl+Shift+B**：把当前 `.c` / `.cpp` 用 RCL 编译成同名 exe（默认构建任务 `RCL: 编译当前文件`）。
- **F5**：编译并运行当前文件（需安装 VS Code 的 **C/C++ 扩展**提供 `cppvsdbg`；RCL 生成的 PE 无调试符号，因此只能运行、不能源码级断点调试）。
- 命令面板 → `Tasks: Run Task` 还可选择：
  - `RCL: 编译并运行当前文件` — 不依赖调试扩展，直接编译后运行。
  - `RCL: 重建编译器 (cargo build --release)` — 从 `src/main.rs` 重建 `rcl.exe`。
  - `RCL: 编译全部样例 (make all)` — 需系统 PATH 有 GNU make。

配置用 `"type": "process"` 直接启动 `rcl.exe`，避开 Git Bash / cmd 对 `/Fe...` 参数的路径改写。`c_cpp_properties.json` 已把 `include/` 加进 IntelliSense 搜索路径，编辑时不再对 `stdio.h` 报错。

> 若把 `rcl.exe` 单独拷到别处使用，记得一并带上 `include/`，或在任务的 `-I` 参数里指向实际头文件目录。

---

## 7. MSVC 风格安装器

发布包里有两个安装器，都是**单文件、零依赖**（纯 Rust 编写，`rcl.exe` + 头文件 + 样例 + 文档全部嵌入自身）：

| 文件 | 界面 | 说明 |
|---|---|---|
| `rcl-installer.exe` | **图形界面**（推荐） | 仿 Visual Studio Installer：**已安装 / 可用** 两个标签页、产品卡片、**修改 / 启动 / 更多** 按钮、开发人员新闻侧栏、深色主题。 |
| `setup.exe` | 命令行 | MSVC 风格静默安装，适合脚本 / CI。 |

### 图形界面安装器

双击 `rcl-installer.exe`：

- **已安装** 标签页：检测注册表里的 RCL 安装，显示版本与安装目录；`修改` 重新安装修复，`启动` 打开 `RCL Developer Command Prompt`，`更多` 菜单含卸载 / 打开安装目录 / 查看发行说明。
- **可用** 标签页：显示可安装的稳定版，`安装` 一键装到默认目录。
- 点击「发行说明」或新闻条目会在浏览器打开 GitHub releases。

### 命令行安装器

```powershell
# 默认安装到 %LOCALAPPDATA%\Programs\RCL
.\setup.exe

# 指定目录并静默安装
.\setup.exe -install "C:\Program Files\RCL" -quiet

# 只解压，不改 PATH / 注册表 / 快捷方式
.\setup.exe -install "D:\rcl-portable" -portable

# 卸载（不带目录时从注册表查找）
.\setup.exe -uninstall
```

安装器会做四件事：

1. 释放编译器、`include/`（含 `sdks/`）、`examples/`（源码）、`.vscode/` 与文档；
2. 把安装目录加入**用户 PATH**，并设置 `RCL_HOME`；
3. 写入 `HKCU\...\Uninstall\RCL`，可在「设置 → 应用 → 安装的应用」里卸载；
4. 创建开始菜单快捷方式 **RCL Developer Command Prompt**。

`rclvars.bat` 是 `vcvarsall.bat` 的对应物，用于初始化当前终端：

```bat
"C:\Users\<你>\AppData\Local\Programs\RCL\rclvars.bat" x64
```

它会设置 `RCL_HOME` / `INCLUDE` / `PATH`；开始菜单快捷方式就是 `cmd /k rclvars.bat x64`。新开的终端会自动从用户 PATH 找到 `rcl`，无需手动初始化。

两个安装器共用 `lib.rs` 里的安装逻辑，注册表读写走**原生 Win32 API**（`advapi32`），不依赖 PowerShell 子进程——所以图形界面在受限环境里也能正常安装。开始菜单项是一个 `.bat` 启动器，同样避免 COM 依赖。

> **重要**：请在 **PowerShell / cmd** 中运行 `setup.exe`。Git Bash 会把 `/help`、`/quiet` 这类斜杠参数改写成路径（如 `.../PortableGit/help`）。统一用短横线形式 `-help` / `-quiet` / `-install` 也可以避开；安装器对改写的路径有检测并会拒绝执行。

构建安装器（需先构建编译器）：

```bash
cargo build --release
cd installer && cargo build --release
# 产物：installer/target/release/rcl-setup.exe（命令行）
#       installer/target/release/rcl-installer.exe（图形界面）
```

---

## 8. 目录结构

```
rcl/
├── src/main.rs          # 编译器 + 链接器全部逻辑（词法/语法/后端/COFF/PE）
├── include/             # mingw-w64 公共领域头文件 + RCL 自制声明头
│   ├── stdio.h
│   ├── stdlib.h         # abs/atoi/rand → msvcrt.dll
│   ├── string.h         # strcmp/strchr → msvcrt.dll
│   ├── ctype.h          # toupper/isdigit → msvcrt.dll
│   ├── time.h           # time/clock → msvcrt.dll
│   ├── windows.h        # Win32 声明 → user32/kernel32/advapi32.dll
│   ├── mylib.h          # @dllimport 自定义 DLL 示例
│   └── ...
├── examples/
│   ├── hello.c          # 最小 Hello World (C)，VS Code 构建演示，退出码 0
│   ├── guessnumber.c    # 猜数字示例 (C)
│   ├── allfeatures.c    # C 语法综合示例，退出码 81
│   ├── allfeatures2.c   # 逗号/递归/goto/指针/浮点/多维数组，退出码 149
│   ├── cppdemo.cpp      # 对象/this/static 示例 (C++)
│   ├── window.c         # 混合语言窗口示例：C 侧 main（C 用 1 次）
│   ├── window.cpp       # 混合语言窗口示例：C++ 侧弹窗（C++ 用 1 次）
│   ├── libdemo.c        # 系统库头文件综合示例，退出码 132
│   ├── mylib.c          # DLL 示例：导出 add/mul/square
│   └── uselib.c         # 用 @dllimport 调用 mylib.dll，退出码 128
├── .vscode/             # VS Code 集成：tasks.json / launch.json / c_cpp_properties.json
├── installer/           # 单文件安装器（build.rs 嵌入全部发布文件）
│   ├── build.rs         # 从 include/ examples/ .vscode/ 文档 + rcl.exe harvest payload
│   └── src/
│       ├── lib.rs       # 共用安装逻辑：原生注册表 PATH/RCL_HOME/卸载项/开始菜单
│       ├── main.rs      # setup.exe 命令行前端
│       └── bin/gui.rs   # rcl-installer.exe 图形界面（Win32 GDI 自绘）
├── Makefile             # make all：编译全部 C/C++ 样例（GNU make）
├── ROADMAP.md           # 阶段规划与完成状态
├── Cargo.toml
└── README.md
```

详细设计路线见 [ROADMAP.md](ROADMAP.md)。

---

## 9. 许可证

头文件来自 mingw-w64，属公共领域，见 `include/DISCLAIMER.PD` 与 `include/DISCLAIMER`。RCL 本身代码按仓库协议使用。
