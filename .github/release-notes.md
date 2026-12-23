<!--
Release 正文模板：softprops/action-gh-release 直接读这个文件（body_path）。
发新版本前把「本版本要点」整段换成新内容，上面的下载说明不用动。
-->

下载下面的 `eink-screensaver-maker-v2.0.0-windows-x64.exe`（约 17.6 MB），双击即用，无需安装。
程序内的界面名是「墨水屏阅读器屏保制作」。同页附 `SHA256SUMS.txt`，可用
`certutil -hashfile eink-screensaver-maker-v2.0.0-windows-x64.exe SHA256` 核对。

- 运行环境：**Windows 10 / 11 x64**。V2.0 起由 Rust 原生重写，**不再需要 Python、Pillow 或 tkinterdnd2**。
- 首次运行如遇 SmartScreen 提示，选「更多信息 → 仍要运行」——单文件 EXE 未做代码签名，属正常现象。
- 旧版 Python（v1.0.0）保留在 v1.0.0 Release 与 `v1-legacy` 分支；旧 `screen-maker.json` 配置首次启动自动迁移。

---

## 2.0.0 更新：Rust 原生重写

界面、图像内核与打包全部换成 Rust（egui / eframe 原生窗口 + 内置编码器），单文件 EXE，不联网、不上传。

- **全新原生界面**：Liquid Glass 浅 / 深主题（Win10 标题栏同步变暗）、极光底、玻璃卡片与胶囊控件；
  搜索式机型弹层（品牌 / 型号 / 分辨率 / PPI / 备注、「推算」徽章）、右侧说明抽屉、Toast / 模态、
  弹层下滑 / 抽屉右滑 / 模态渐入 / 进度条平滑等动效，拖入文件有全屏提示遮罩。
- **机型库扩到 10 品牌 / 94 条合并机型 / 74 个旧名别名**（掌阅 iReader、文石 BOOX、Kobo、Kindle 等），
  支持搜索过滤、横竖屏、自定义 100–8000；找不到的旧型号按别名自动落到合并行。
- **导出流程**：单张保存（成功自动下一张、失败模态）；导出全部带真实进度弹层（进度条 + done/total + 当前文件）、
  完成模态（成功 / 失败逐张报告 + 输出目录）、批内重名自动 `_2`；导出中全部控件禁用。
- **画质对齐旧版**：8 张真实壁纸 56 例默认灰度 PNG 对旧版 PSNR 中位 **56.92 dB**、最差 **55.56 dB**，
  16 级同档率 99.15–99.75%，编码损失 ≤0.006 dB。
- **配置自动迁移**：旧版 `screen-maker.json`（含 Tk 的 `geometry` `+X+Y`、旧 `filter` 键）首启清洗为 v2 schema。
- **有意差异**：透明图改为白底合成（旧版透明处变黑）；灰度 JPG 为单通道 L8（解码像素相同、体积更小）；
  仍固定 2 线程。

验收：129 项自动化测试通过；`--selftest` 57 项 PASS；打包隔离验收 6/6；打包 EXE 可见冒烟 26/26
（导出进度弹层 → 完成模态 → 9 张 1440×1920 灰度 PNG、资源管理器真实拖入遮罩、弹层 / 抽屉 / 模态动效）。

全部历史更新见 [CHANGELOG.md](https://github.com/yesloli/eink-screensaver-maker/blob/main/CHANGELOG.md)。
旧版说明与下载见 [v1.0.0](https://github.com/yesloli/eink-screensaver-maker/releases/tag/v1.0.0)。
