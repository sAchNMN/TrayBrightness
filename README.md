# TrayBrightness

**鼠标移到托盘太阳图标，滚一下就能调外接屏亮度。** TrayBrightness 是 Windows 11 x64 的 Rust + Win32 原生工具，通过 DDC/CI 直接控制显示器亮度。

[下载 v0.1.2 绿色版（392.5 KiB）](https://github.com/sAchNMN/TrayBrightness/releases/download/v0.1.2/TrayBrightness-0.1.2-win-x64-Portable.exe) · [下载 v0.1.2 安装版（2.11 MiB）](https://github.com/sAchNMN/TrayBrightness/releases/download/v0.1.2/TrayBrightness-0.1.2-win-x64-Setup.exe) · [v0.1.2 发布页与校验值](https://github.com/sAchNMN/TrayBrightness/releases/tag/v0.1.2)

| 滚轮浮层 | 托盘面板 |
| --- | --- |
| ![可点按和拖动的亮度 OSD](docs/osd.png) | ![支持键盘的托盘亮度滑块](docs/slider.png) |

- **免点击滚轮**。在太阳图标上滚动，每格调整 2 个百分点。浮层保留前台应用焦点，轨道外可穿透鼠标命中。
- **浮层也能拖**。点按轨道可直接跳到对应百分比，拖出边界仍跟踪，并限制在 0–100%。指针停在轨道或按住拖动时浮层保持显示，离开且松开后约 1.2 秒自动隐藏。左键单击托盘图标可打开支持方向键的滑块。
- **调光不拖慢界面**。托盘、面板和浮层滚轮统一为上滚加亮、下滚减亮，细粒度滚轮输入会累计。相对调节遇到过期读数时，先显示预览，再按异步读取的显示器亮度计算写入目标。数值旁的小圆点表示仍在等待显示器确认。
- **低后台占用**。光标离开图标后卸载临时鼠标钩子，空闲时没有亮度轮询、常驻服务、联网或遥测。

## 性能实测

| 指标 | v0.1.1 打包构建 |
| --- | ---: |
| 私有提交中位数 / 峰值 | 1.89 / 1.99 MiB |
| 工作集中位数 / 峰值 | 12.45 / 12.75 MiB |
| 空闲 CPU（单核口径） | 300 秒内未测到进程 CPU 时间增量 |
| 有效滚轮输入到绘制完成 | 模拟设备热态 P95 0.725 ms，110 个样本 |

空闲数据来自绿色版直接启动后静置 60 秒、再采样 300 秒，共 61 个样本。绘制延迟从程序收到有效滚轮后计时，显示器实际调光时间另计。[空闲原始数据](docs/idle.csv) · [模拟桌面验证](docs/desktop.json)

## 使用与兼容性

1. 在显示器的实体菜单中开启 **DDC/CI**。当前控制主屏对应的唯一物理显示器，适用于支持该协议的外接屏。笔记本内屏和多屏独立调节暂未支持。
2. 运行绿色版 EXE，或使用安装版并从开始菜单启动。在托盘折叠区找不到太阳图标时，可展开隐藏图标，或在 **设置 → 个性化 → 任务栏 → 其他系统托盘图标** 中将它设为常显。
3. 右键菜单可切换当前用户的“开机启动”或退出。移动绿色版或切换版本后，菜单会提示旧路径状态，在希望自启动的版本中重新勾选即可。安装版可从 Windows 的“已安装的应用”卸载。

鼠标刚移入图标就立即滚动时，第一格可能早于 Explorer 的悬停通知而漏收。在打包验证的折叠区测试中，无等待组成功 1/20，留约 16 ms 的组成功 20/20。

## 构建

使用 Rust stable（`x86_64-pc-windows-msvc`）、MSVC x64 和 Windows SDK。从工程根目录运行以下 PowerShell 命令。

```powershell
. ./tools/Enter-BuildEnvironment.ps1
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

Release EXE 与本地调试符号分别位于 `target/release/TrayBrightness.exe` 和 `target/release/TrayBrightness.pdb`。`assets/sun.ico` 源自 `tools/New-SunIcon.ps1`，构建时已嵌入。

Release EXE 可直接发布为绿色版。生成安装版时，将简体中文语言文件放入 Inno Setup 6.7.4 的 `Languages` 目录，再从项目根目录运行以下命令。安装包从 EXE 读取版本号并输出到 `dist/<版本>/packages`。[简体中文语言文件](https://github.com/jrsoftware/issrc/blob/is-6_7_4/Files/Languages/Unofficial/ChineseSimplified.isl)

```powershell
ISCC.exe tools/TrayBrightness.iss
```

桌面模拟构建使用隔离的 `target` 目录。它会添加真实托盘图标并使用模拟亮度硬件。桌面测试脚本需要交互式 Windows 会话，运行时会移鼠标、发送按键并截取测试窗口。

```powershell
cargo build --release --locked --features desktop-test --target-dir target/desktop-test
pwsh -NoProfile -File tools/Test-Desktop.ps1 -Executable target/desktop-test/release/TrayBrightness.exe -Evidence evidence
```
