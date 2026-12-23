# N18 打包与隔离验收报告

- 生成时间：2026-12-24 00:39:52（构建 454.2 s，rustc `rustc 1.100.1 (20ddd0171 2026-11-25)`）
- 产物：`dist/eink-screensaver-maker-2.0.0-win64.exe`（**17,583,616 B**）
- SHA256：`284ab602d3356b2bfad1be38bd97b987ccc6753717dd04e78afa20ecb97ebcb2`
- 构建命令：`cargo build --release -p esm-gui --bin esm-gui -j 2`；`RUSTFLAGS="-C target-feature=+crt-static --remap-path-prefix=D:\#D盘workbuddy\EinkScreensaverMakerRust=repo --remap-path-prefix=C:\Users\yeslo=user"`
- 构建环境：`CARGO_BUILD_JOBS=2`、`-j 2`

## 隔离验收（空目录只放这一个 EXE）

| 检查项 | 结果 | 详情 |
|---|---|---|
| --version | PASS | rc=0 out='esm-gui 2.0.0（墨水屏阅读器屏保制作）' |
| --selftest (empty dir) | PASS | rc=0 PASS=57 report_bytes=4140 |
| empty-dir footprint | PASS | files=['esm-gui.exe', 'report.txt'] |
| static CRT (imports) | PASS | dlls=23 forbidden=[] |
| version resource | PASS | FileVersion=2.0.0 ProductVersion=2.0.0 ProductName=墨水屏阅读器屏保制作 OriginalFilename=esm-gui.exe |
| embedded icon | PASS | icons=1 |

- 导入表（23 个 DLL）：shlwapi.dll、kernel32.dll、oleaut32.dll、user32.dll、gdi32.dll、ole32.dll、dwmapi.dll、combase.dll、shell32.dll、ntdll.dll、api-ms-win-core-synch-l1-2-0.dll、uiautomationcore.dll、advapi32.dll、dwrite.dll、opengl32.dll、dxgi.dll、setupapi.dll、api-ms-win-core-winrt-error-l1-1-0.dll、bcryptprimitives.dll、KERNEL32.dll、USER32.dll、imm32.dll、uxtheme.dll
- 版本资源：CompanyName=EinkScreensaverMakerRust；FileDescription=墨水屏阅读器屏保制作（原生界面）；FileVersion=2.0.0；InternalName=esm-gui；OriginalFilename=esm-gui.exe；ProductName=墨水屏阅读器屏保制作；ProductVersion=2.0.0
- 验收结论：**通过**（6/6）
