<div align="center">
  <h1>墨水屏阅读器屏保制作</h1>
  <p><b>按机型原生分辨率把图裁成墨水屏屏保，让阅读器不必再插手缩放</b></p>
  <p>
    <img alt="license" src="https://img.shields.io/badge/license-MIT-green">
    <img alt="rust" src="https://img.shields.io/badge/Rust-1.95%2B-orange">
    <img alt="platform" src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-lightgrey">
  </p>
</div>

给电子墨水屏阅读器批量做锁屏屏保的桌面工具：按机型原生分辨率裁切、转 8 位灰度、扩展黑白点，一键导出 PNG。

**V2.0 起由 Rust 原生重写**（egui / eframe 界面 + 内置图像内核）：单文件 EXE 约 17.6 MB，
不装 Python、不需要运行库、不联网、不上传，复制到 U 盘就能用。旧版 Python（v1.0.0）保留在
[`v1-legacy` 分支](https://github.com/yesloli/eink-screensaver-maker/tree/v1-legacy) 与 v1.0.0 Release。

**[下载最新版](https://github.com/yesloli/eink-screensaver-maker/releases/latest)** ·
双击即用，无需安装；首次运行如遇 SmartScreen 提示，选「更多信息 → 仍要运行」
（单文件 EXE 未做代码签名，属正常现象）。

![界面截图](docs/screenshot.png)

## 为什么做这个

墨水屏做屏保有几个绕不过去的坑，市面上的裁剪工具基本都不管：

- **必须点对点**。图片一旦被设备二次缩放，线条就出锯齿、抖动网纹被糊成噪点。
- **只有 16 级灰阶**。面板是 4 bit（Carta 全系，包括 Carta 1300 的官方规格页至今仍写 *16 Gray Level*），
  所谓"256 级灰阶"是设备端用算法抖动模拟出来的。所以图能提供的有效层次其实很有限。
- **图大多没跑满 0–255**。相机直出、扫描件、网图常见暗部停在 20、高光只到 235，
  等于把 16 级用成了 13 级。

这个工具就是围绕这三点做的。

## 功能

- **机型库**：10 个品牌 / 94 条合并机型 / 74 个旧名别名（掌阅 iReader、文石 BOOX、Kobo、Kindle 等），
  下拉即可搜索品牌 / 型号 / 分辨率；按分辨率推算的条目带「推算」标记。找不到机型就自定义填像素（100–8000）。
  每台机器提供竖屏 / 横屏两种输出（面板物理竖屏，厂商标称常写横向）。
- **预览框严格等于输出比例**：换机型、缩放窗口，框的比例始终跟输出一致，不会被拉伸。
- **逐图独立构图**：每张图的缩放（100%–500%）与位置各自记住；「构图套用全部」把当前构图复制给其余所有图。
- **扩展黑白点 0–100**：把每张图自己的黑/白点（直方图两端各裁 0.5%）线性铺到 0–255，
  让面板那 16 级灰阶全部用上。见下节。
- **导出**：8 位灰度 PNG（或 JPG，q93 / 4:4:4），可选轻微提对比；批量导出带真实进度弹层、
  完成 / 失败逐张报告、批内重名自动加 `_2`；全程固定 2 线程。
- **拖拽 / 滚轮缩放 / 方向键微调 / A、D 切图 / Delete 移除 / Ctrl+O 添加**；拖入文件或文件夹有全屏提示遮罩。
- **界面**：浅 / 深色 Liquid Glass 主题（Win10 标题栏同步变暗），玻璃卡片、胶囊按钮、软阴影、悬浮与展开过渡；
  支持命令行直接带图片或文件夹启动（`esm-gui.exe a.jpg folder`，也可以把图拖到 EXE 上）。

## 扩展黑白点怎么调

滑块独立存在，不跟机型绑定。**0 = 完全不动，100 = 拉满**，中间是插值。
黑点白点按每张图各自计算，不是全局统一参数——批量导出时每张图会各自适配。

各代面板的建议值（面板对比度越低，白态越灰、16 级之间本就越挤，所以越浪费不起）：

| 面板 | 对比度 | 建议 |
|---|---|---|
| Carta 1.0 及以前（Pearl / 早期） | 10–15:1 | **80** |
| Carta 1.2 | 15:1 | **60–70** |
| Carta 1000 | 15:1 级（1200 的基准） | **50–60** |
| Carta 1200 | ≈17:1 | **30–40** |
| Carta 1300 | ≈20:1 | **10–20** |
| 彩色 Kaleido 3 | 彩膜拉低反射率 | **40–60** |

两个提醒：

- 拉得越狠，16 级之间每级跳变越大。设备的 256 级抖动如果是关着的，会出现更明显的色带，别盲拉。
- 它不会凭空增加对比度，只是把图里已有的范围铺开。已经调过对比的图，拉满也几乎看不出变化。

## 机型库数据来源

机型库对齐「墨水屏阅读器点对点适配」的 `readers_db`：10 品牌 / 94 条合并机型 / 74 个旧名别名，
按 Windows `zh-CN` 排序规则排序。来源按可信度：

1. **厂商官方新闻稿 / 官方参数**：直接采信（如掌阅 Ocean 3 Plus、Ocean 6 系列等）。
2. **readwithpro.com 的 iReader 品牌档案**：逐台标注面板、分辨率、PPI，区分「官方标注」与「按分辨率推算」。
3. **太平洋电脑网 / 中关村在线**：仅作交叉验证。

凡与 PPI 数学不自洽的标称一律不采用；校验方法：`分辨率 ÷ PPI` 两轴勾股后应等于标称对角尺寸，
例如 1264÷300=4.21″、1680÷300=5.60″，√(4.21²+5.60²)=7.00″ ✓。
按分辨率推算的条目在设备列表与摘要里标「推算」并附备注。

## 界面

| 浅色 | 深色 |
|---|---|
| ![浅色](docs/screenshots/app-light.png) | ![深色](docs/screenshots/app-dark.png) |

| 机型搜索弹层 | 扩展黑白点说明抽屉 |
|---|---|
| ![机型搜索](docs/screenshots/app-device-search.png) | ![说明抽屉](docs/screenshots/app-drawer.png) |

## 从源码运行 / 打包

需要 Rust 1.95+（本仓库用 1.100.1 stable-msvc 构建）、Windows 10/11 x64、VS Build Tools 与 Windows SDK。

```bash
cargo run --release -p esm-gui --bin esm-gui
```

打包单文件 EXE（静态 CRT、内嵌图标与 2.0.0 版本资源、路径重映射）：

```bash
python tools/package_release.py
```

产物在 `dist/`：`eink-screensaver-maker-2.0.0-win64.exe`（约 17.6 MB）、`SHA256SUMS.txt`、
`package-manifest.json`；脚本会自动在空目录做隔离验收并写 `reports/package-node18.{md,json}`。
本地使用时把这份 EXE 拷到任意目录双击即用（仓库 `.gitignore` 挡住 `dist/`，不进仓库）。

开发辅助脚本（`tools/gen_catalog.py`、`gen_golden.py`、`quality_*.py`）另需 Python 3.12+ 与 Pillow；
仅开发期使用，运行程序不依赖 Python。

### 命令行与自检

```bash
esm-gui.exe [图片或文件夹…]             # 带路径启动（也可不带参数）
esm-gui.exe --selftest report.txt     # 无窗口自检，退出码 0 通过 / 1 失败（默认写 selftest.txt）
esm-gui.exe --version                 # esm-gui 2.0.0（墨水屏阅读器屏保制作）
esm-gui.exe --help
```

自检会真的渲染多组合成渐变图的 cover 构图 → SIMD Lanczos3 → 8 位灰度 → 查找表 → PNG 落盘回读，
并校验内嵌图标、机型库（10/94/74、别名、PPI 自洽、默认机型）与一次 JPG 编码回读（57 项 PASS）。
CI 每次推送都跑，打包后的 EXE 还会在空目录里被隔离验收一遍（6/6）。

### 测试

```bash
cargo test --workspace -j 2 -- --test-threads=2    # 129 passed
cargo clippy --workspace --all-targets -j 2 -- -D warnings
cargo fmt --all -- --check
```

## 配置与迁移

- 设置存在 EXE 同目录 `screen-maker.json`（目录可写时）；目录不可写（如放在 Program Files）则用
  `%APPDATA%\EinkScreenMaker\settings.json`。写盘为临时文件 + rename 的原子写。
- 字段：`brand`、`model`、`orient`、`custom`、`gray`、`tone`、`expand`、`fmt`、`out_dir`、`geometry`。
- **旧 Python 版配置自动迁移**：首次启动读到旧格式（无 `brand`）时自动清洗并写回新格式——
  `model` 按规范名 / 别名跨品牌解析（例如旧 `Ocean 3 Plus` → 合并行「Ocean 3 Plus / Ocean 4 Plus 典藏版」），
  `geometry` 去掉 Tk 的 `+X+Y` 只留尺寸，旧 `filter` 键忽略。
- 窗口尺寸按上次退出时的 geometry 恢复（钳在 1040×720 以上）；输出目录默认沿用上次选择。
- 浅 / 深主题为内存态，不写进配置。

## 与旧版（v1.0.0 Python）的差异

- **原生重写**：界面 eframe/egui 0.38，图像全部进程内（`image` + `fast_image_resize` + `jpeg-encoder`），
  无 Python、无 ffmpeg、无运行库依赖；单文件静态 CRT。
- **画质**：默认灰度 PNG 对旧版（8 张真实壁纸 × 7 目标 = 56 例）PSNR 中位 **56.92 dB**、最差 **55.56 dB**，
  16 级同档率 99.15–99.75%；逐像素差异来自 Lanczos3 实现相位差，编码损失 ≤0.006 dB。
  点阵 / 噪声等极端样本的深色点差异在 `reports/quality-compare-v2.md`、`reports/quality-real-wallpapers.md`
  有逐项归因。
- **透明图**：旧版 `convert("RGB")` 丢 alpha（透明处变黑）；新版按**白底合成**（更适合墨水屏，深色壁纸下不突兀）。
- **灰度 JPG**：新版编码为单通道 L8（旧版为 RGB 三通道复制）；解码后的灰度像素完全相同，文件更小。
- **机型库**：由旧版 54 条掌阅 iReader 扩为 10 品牌 / 94 条合并机型 / 74 别名。
- **并发**：固定 2 线程（与旧版线程池一致），不提供档位设置。

## 目录结构

```
crates/esm-core/     机型库、配置与迁移、解码（含 EXIF 8 方向/白底合成）、渲染与 LUT、编码、批量导出
crates/esm-gui/      界面与布局、主题/字体/控件、自检入口（--selftest/--gallery/--render-cases）
                     assets/（app.rc、esm.ico）、build.rs（嵌图标与 VERSIONINFO）
assets/app.ico       图标（与 EXE 内嵌一致）
tools/               gen_catalog.py、gen_golden.py、gen_fixtures.py、gen_quality_samples.py、
                     quality_compare.py、quality_real_wallpapers.py、package_release.py、verify_package.py
fixtures/            小样本图、Golden 基线、画质样本、旧配置样例
reports/             画质对比与打包验收报告
docs/                截图
.github/             CI（fmt / clippy / test / 打包 / 自检 / Release）与 release-notes.md
```

## 其他

- 机型数据来自公开资料，型号名称归各品牌所有；本工具与掌阅 iReader 及其他品牌无隶属关系。
- 导出默认是无损 PNG。不要用 JPEG 存档：高对比边缘的振铃会污染设备端的抖动图案（JPG 仅作体积受限时的备选）。
- 许可证 [MIT](LICENSE)。
