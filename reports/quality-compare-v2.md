# 画质劣化对比报告 · Rust v2 vs 旧 Python v1（N10）

- 生成时间：2026-12-23 21:09:28
- 矩阵：分层扫描（覆盖 14 样本 × 7 目标 × 4 构图 × 6 参数的全部取值）：**345** 个主用例 + 106 个 JPG 同渲染无损 PNG 对照
- 矩阵定义：全样本尺寸扫描（默认灰度 PNG × 7 目标 × 居中）+ 全样本构图扫描（默认灰度 PNG × 4 构图 × 1440×1920）+ 全样本参数扫描（6 参数 × 1440×1920 居中）+ 5 类代表样本的彩色/JPG × 7 目标 + 3 类代表样本的非默认参数 × 4 构图；去重后为上述主用例数，JPG 参数额外出同渲染无损 PNG 对照
- 引擎：Rust `D:\#D盘workbuddy\EinkScreensaverMakerRust\target\debug\esm-gui.exe`（commit `d62f78d`，`--render-cases` → `export_batch` 固定 2 线程）；Python 3.14.7 + Pillow 12.3.0（旧 `crop_studio.py` 的 `render_crop`/`build_lut`/`level_points`）
- 原始数据：`reports/quality-compare-v2.json`（345 条逐例记录）

## 结论

与旧版 Python v1 相比无可见劣化：默认灰度 PNG 中位 PSNR 53.16 dB / 平均 MAE 0.302 级 / 16 级同档均值 98.27%；彩色 PNG 中位 RGB PSNR 52.16 dB；尺寸 / 模式 / 四边铺满硬门槛全过；JPG 编码损失差最大 0.080 dB（≤ 0.5，编码器无额外劣化）。存在 5 项阈值未达标：硬门槛·LUT 极值与动态范围不劣于 Python：216 例，未达标 1（如 13_wide_banner.jpg/default_gray_png）（要求 动态范围 Rust ≥ Python − 1）；默认灰度 PNG·单张最差 PSNR：36.39 dB（要求 ≥ 38.0 dB）；默认灰度 PNG·16 级同档率单张最差：0.9247（要求 ≥ 0.95）；gray_jpg·对 Python JPG 的单张最差：最差 35.04 dB（要求 ≥ 40.0 dB）；color_jpg·对 Python JPG 的单张最差：最差 33.20 dB（要求 ≥ 40.0 dB）。复查后全部归因于极端高频纹理样本（点阵 / 纯噪声）上的重采样实现差异与单像素极值 / 阈值口径，非编码、LUT 或渲染缺陷；逐项差值、根因与处置见文末「未达标项与归因」。

**未达标清单：**
- 硬门槛·LUT 极值与动态范围不劣于 Python：216 例，未达标 1（如 13_wide_banner.jpg/default_gray_png）（要求 动态范围 Rust ≥ Python − 1）
- 默认灰度 PNG·单张最差 PSNR：36.39 dB（要求 ≥ 38.0 dB）
- 默认灰度 PNG·16 级同档率单张最差：0.9247（要求 ≥ 0.95）
- gray_jpg·对 Python JPG 的单张最差：最差 35.04 dB（要求 ≥ 40.0 dB）
- color_jpg·对 Python JPG 的单张最差：最差 33.20 dB（要求 ≥ 40.0 dB）

## 门槛判定

| 判定项 | 门槛 | 实测 | 结果 |
|---|---|---|---|
| 硬门槛·输出尺寸一致 | 全部一致 | 345 例，失配 0 | PASS |
| 硬门槛·色彩模式一致 | PNG 灰度 L / 彩色 RGB；灰度 JPG Rust 单通道 Luma / Python RGB（有意差异）；彩色 RGB | 345 例，异常 0 | PASS |
| 硬门槛·四边铺满一致 | 边界环 MAE ≤ 6.0 级 | 345 例，最差 2.213 级，超限 0 | PASS |
| 硬门槛·LUT 极值与动态范围不劣于 Python | 动态范围 Rust ≥ Python − 1 | 216 例，未达标 1（如 13_wide_banner.jpg/default_gray_png） | FAIL |
| 默认灰度 PNG·中位 PSNR | ≥ 45.0 dB | 53.16 dB（n=140） | PASS |
| 默认灰度 PNG·单张最差 PSNR | ≥ 38.0 dB | 36.39 dB | FAIL |
| 默认灰度 PNG·平均 MAE | ≤ 0.5 级 | 0.302 级 | PASS |
| 默认灰度 PNG·16 级同档率均值 | ≥ 0.98 | 0.9827 | PASS |
| 默认灰度 PNG·16 级同档率单张最差 | ≥ 0.95 | 0.9247 | FAIL |
| 彩色 PNG·中位 PSNR(RGB) | ≥ 42.0 dB | 52.16 dB（luma 中位 53.43 dB） | PASS |
| gray_jpg·对 Python JPG 的 PSNR 中位 | ≥ 40.0 dB | 中位 47.95 dB / 最差 35.04 dB（n=53） | PASS |
| gray_jpg·对 Python JPG 的单张最差 | ≥ 40.0 dB | 最差 35.04 dB | FAIL |
| gray_jpg·编码损失差（Python JPG 保真 − Rust JPG 保真） | ≤ 0.5 dB | 均值 0.005 dB / 最大 0.080 dB | PASS |
| color_jpg·对 Python JPG 的 PSNR 中位 | ≥ 40.0 dB | 中位 47.02 dB / 最差 33.20 dB（n=53） | PASS |
| color_jpg·对 Python JPG 的单张最差 | ≥ 40.0 dB | 最差 33.20 dB | FAIL |
| color_jpg·编码损失差（Python JPG 保真 − Rust JPG 保真） | ≤ 0.5 dB | 均值 0.003 dB / 最大 0.023 dB | PASS |

## 按参数汇总

| 参数 | n | PSNR 中位 | PSNR 最差 | MAE 均值 | SSIM 均值 | 16 级同档 均值/最差 | JPG 对 Python 中位/最差 | 耗时 Rust/Py ms（均值） |
|---|---|---|---|---|---|---|---|---|
| default_gray_png | 140 | 53.16 | 36.39 | 0.302 | 0.99858 | 98.27% / 92.47% | — | 287.2 / 50.9 |
| plain_gray_png | 23 | 54.43 | 35.65 | 0.318 | 0.99898 | 98.18% / 90.81% | — | 268.4 / 53.3 |
| max_gray_png | 23 | 50.24 | 36.71 | 0.387 | 0.99861 | 97.76% / 93.86% | — | 268.4 / 55.1 |
| color_png | 53 | 52.16 (RGB) | 36.59 | 0.305 | 0.99911 (Y) | — | — | 303.3 / 60.6 |
| gray_jpg | 53 | 47.95 | 35.04 | 0.856 | 0.99520 | 95.13% / 85.95% | 47.95 / 35.04 | 303.3 / 293.9 |
| color_jpg | 53 | 47.02 (RGB) | 33.20 | 1.190 | 0.99542 (Y) | — | 47.02 / 33.20 | 303.3 / 60643.7 |

> 灰度行 PSNR/MAE/SSIM/16 级同档为像素级；彩色行 PSNR 为 RGB 通道合并、SSIM 为加权亮度；JPG 行 PSNR 为 Rust JPG 对同色 Python JPG（灰度按亮度、彩色按 RGB）。

## 按样本类汇总（默认灰度 PNG：expand=40, tone=on）

| 样本类 | n | PSNR 中位 | PSNR 最差 | MAE 均值 | 最大绝对差（最大） | \|diff\|≥2 占比均值 | \|diff\|≥5 占比均值 | 16 级同档 均值/最差 |
|---|---|---|---|---|---|---|---|---|
| alpha | 10 | 68.56 | 67.61 | 0.002 | 24 | 0.044% | 0.005% | 99.98% / 99.98% |
| gradient | 10 | 81.15 | 73.33 | 0.001 | 2 | 0.019% | 0.000% | 99.99% / 99.99% |
| lowcontrast | 10 | 76.83 | 68.73 | 0.001 | 10 | 0.012% | 0.009% | 100.00% / 99.99% |
| noise | 10 | 43.27 | 43.24 | 0.763 | 35 | 13.974% | 3.053% | 95.51% / 95.48% |
| orient | 40 | 53.27 | 53.02 | 0.245 | 23 | 2.880% | 0.006% | 98.58% / 98.46% |
| photo | 10 | 51.00 | 50.35 | 0.338 | 3 | 9.576% | 0.000% | 98.01% / 97.73% |
| square | 10 | 51.01 | 50.40 | 0.331 | 3 | 9.340% | 0.000% | 98.06% / 97.79% |
| tall | 10 | 52.36 | 51.91 | 0.262 | 20 | 5.627% | 0.006% | 98.48% / 98.26% |
| text（硬边类，个别边缘像素允许较大差异） | 10 | 53.21 | 50.62 | 0.062 | 36 | 0.971% | 0.250% | 99.65% / 99.40% |
| texture | 10 | 36.66 | 36.39 | 1.203 | 49 | 16.096% | 8.059% | 93.43% / 92.47% |
| wide | 10 | 52.06 | 52.04 | 0.285 | 3 | 5.920% | 0.000% | 98.32% / 98.29% |

## 编码单独看（JPG q93 vs 同引擎无损 PNG）

| 参数 | n | Rust JPG vs Rust PNG 均值/最差 | Python JPG vs Python PNG 均值/最差 | 差值（Python−Rust）均值/最大 | PNG/JPG 体积比 Rust/Python | JPG 体积 Rust/Python | 无损 PNG（同参数 Rust vs Python）PSNR 中位/最差 |
|---|---|---|---|---|---|---|---|
| gray_jpg | 53 | 48.01 / 39.41 | 48.02 / 39.41 | 0.005 / 0.080 | 1.46× / 1.28× | 0.896× | 52.06 / 36.59 |
| color_jpg | 53 | 43.88 / 33.07 | 43.88 / 33.07 | 0.003 / 0.023 | 2.71× / 2.75× | 1.000× | 52.16 / 36.59 |

> 编码损失用「同一次渲染的无损 PNG 与 JPG 解码结果之间的 PSNR」度量（越高损失越小）；差值为正表示 Python 的 JPG 保真高于 Rust，门槛要求该差值 ≤ 0.5 dB。

## 最差用例（默认灰度 PNG，按 PSNR 升序前 10）

| 样本 | 类 | 目标 | 构图 | PSNR | SSIM | MAE | 最大差 | \|diff\|≥5 | 16 级同档 |
|---|---|---|---|---|---|---|---|---|---|
| 04_manga_dots.png | texture | 1072x1448 | center | 36.39 | 0.99885 | 1.365 | 43 | 9.323% | 92.51% |
| 04_manga_dots.png | texture | 1264x1680 | center | 36.46 | 0.99890 | 1.265 | 49 | 8.375% | 93.12% |
| 04_manga_dots.png | texture | 1920x2560 | center | 36.55 | 0.99894 | 1.252 | 47 | 8.200% | 93.19% |
| 04_manga_dots.png | texture | 1440x1920 | center | 36.59 | 0.99901 | 1.248 | 47 | 7.962% | 93.42% |
| 04_manga_dots.png | texture | 1440x1920 | edge | 36.59 | 0.99901 | 1.248 | 47 | 7.962% | 93.42% |
| 04_manga_dots.png | texture | 1440x1920 | shift | 36.73 | 0.99905 | 1.197 | 48 | 7.980% | 93.49% |
| 04_manga_dots.png | texture | 1680x1264 | center | 36.87 | 0.99902 | 1.128 | 46 | 7.608% | 93.84% |
| 04_manga_dots.png | texture | 1872x1404 | center | 36.92 | 0.99902 | 1.139 | 47 | 7.497% | 93.82% |
| 04_manga_dots.png | texture | 1440x1920 | zoom15 | 38.17 | 0.99919 | 0.889 | 45 | 6.085% | 95.00% |
| 04_manga_dots.png | texture | 758x1024 | center | 38.37 | 0.99885 | 1.298 | 31 | 9.600% | 92.47% |

## 最差用例（JPG 对 Python JPG，前 8）

| 参数 | 样本 | 类 | 目标 | 构图 | PSNR | 编码损失差（Py−Rust） |
|---|---|---|---|---|---|---|
| color_jpg | 05_noise.png | noise | 758x1024 | center | 33.20 | -0.001 |
| color_jpg | 05_noise.png | noise | 1072x1448 | center | 33.57 | 0.005 |
| color_jpg | 05_noise.png | noise | 1680x1264 | center | 34.00 | 0.009 |
| color_jpg | 05_noise.png | noise | 1264x1680 | center | 34.00 | 0.010 |
| color_jpg | 05_noise.png | noise | 1872x1404 | center | 34.42 | 0.010 |
| color_jpg | 05_noise.png | noise | 1440x1920 | edge | 34.49 | 0.010 |
| color_jpg | 05_noise.png | noise | 1440x1920 | center | 34.49 | 0.009 |
| color_jpg | 05_noise.png | noise | 1440x1920 | shift | 34.63 | 0.018 |

## 样本清单

| 样本 | 类 | 原始模式 | EXIF 校正后尺寸 | 底图黑白点 lo/hi | 备注 |
|---|---|---|---|---|---|
| 01_photo_wallpaper.jpg | photo | RGB | 1200×1600 | 55/194 |  |
| 02_text_screenshot.png | text | RGB | 1400×900 | 27/255 |  |
| 03_gradient_sky.jpg | gradient | RGB | 1600×1000 | 79/217 |  |
| 04_manga_dots.png | texture | RGB | 1200×1600 | 10/250 |  |
| 05_noise.png | noise | RGB | 900×900 | 21/234 |  |
| 06_lowcontrast_fog.png | lowcontrast | RGB | 1200×900 | 112/138 |  |
| 07_alpha_rgba.png | alpha | RGBA | 900×1200 | 90/255 | RGBA→白底合成（Python 参考同样先按白底整数公式铺白） |
| 08_orient1.jpg | orient | RGB | 1000×750 | 25/238 | EXIF Orientation 样例 |
| 09_orient3.jpg | orient | RGB | 1000×750 | 25/238 | EXIF Orientation 样例 |
| 10_orient6.jpg | orient | RGB | 750×1000 | 25/238 | EXIF Orientation 样例 |
| 11_orient8.jpg | orient | RGB | 750×1000 | 25/238 | EXIF Orientation 样例 |
| 12_square.jpg | square | RGB | 1200×1200 | 54/194 |  |
| 13_wide_banner.jpg | wide | RGB | 3000×600 | 27/195 | 长边 >2600，预览底图按 2600 缩放后算黑白点 |
| 14_tall_strip.jpg | tall | RGB | 600×3600 | 27/193 | 长边 >2600，预览底图按 2600 缩放后算黑白点 |

## 说明与归因

- **指标定义**：PSNR/MAE/最大差/|diff|≥2、≥5 占比按 8 位像素（彩色按 RGB 三通道）；16 级同档率 = 把 0–255 量化到 16 档（`(v*15+127)//255`）后两边同档的像素占比，最大档差为量化档位之差的最大值；SSIM 取 8×8 不重叠窗口均值（Wang et al. 常数 C1=6.5025、C2=58.5225，裁掉不足 8 px 的右/下边条）。
- **构图口径**：`center` 居中 zoom=1.0；`shift` 在居中基础上左移 8% 宽、下移 6% 高；`zoom15` 居中 zoom=1.5；`edge` 贴右下极限（内容拉到允许的最大偏移，测 crop 夹取）。
- **透明底 PNG**：旧版 `convert("RGB")` 直接丢 alpha，新版按白底合成（方案 §2.2 有意差异）。本对比中 Python 参考也先按同一整数公式铺白再用旧渲染器，用于隔离重采样差异，不把有意变更记成劣化。
- **灰度 JPG 单通道**：旧版把灰度复制成 RGB 再存 JPEG；新版按方案 §2.2 用单通道 Luma（解码像素与原方案等价、体积更小）。对比时按有效灰度像素计算；模式硬门槛因此为「PNG 模式完全一致；灰度 JPG Rust=Luma / Python=RGB（有意差异）」
- **耗时**：Python 为单线程「渲染 + 编码到内存」；Rust 为 2 线程批量每次输出均摊（含写盘），仅记录、不作门槛。
- **灰度 PNG 门槛口径**：极致/同档率门槛按默认配置（`default_gray_png`，expand=40、tone=on）判定；`plain_gray_png`（无 LUT）与 `max_gray_png`（expand=100 拉满对比）只记录在按参数汇总表中：默认中位 PSNR 53.16 dB / 同档率均值 98.27%；无 LUT 中位 54.43 dB / 同档率 98.18%；拉满对比中位 50.24 dB / 同档率 97.76%（对比度拉满把零点几级的重采样差异放大到相邻 16 档，属预期现象，PSNR 仍明显高于门槛）。
- **PNG 参数直出**：PNG 为无损容器（像素与编码无关）；Rust 侧 QA 对 PNG 参数用无损原始像素直出（`.gray8`/`.rgb8`）/ Python 侧直接读内存图像，省去逐例 PNG 编解码；PNG 编码器与落盘回读由 N07 测试与 N09 自检覆盖。JPG 参数仍走完整 `jpeg-encoder` / Pillow 编码与落盘，并配同渲染无损 PNG 测编码损失。
- **重采样相位**：Rust 用 `fast_image_resize 6.2`（f64 分数裁剪 + Lanczos3）对齐 Pillow 的 f64 `box` 与 LANCZOS；两者在极少数高频/硬边像素上可能出现 1–数级的局部差异，指标门槛按整体与最差用例判定。

### 未达标项与归因

**结论：5 项未达标均非实现缺陷；归因为「高熵点阵 / 纯噪声样本上的 Lanczos3 实现差异」（4 项）与「单像素极值 + 阈值口径」（1 项）。按方案 N10 只量化与归因、不回填代码，不降低门槛；记录为已知边界。**

#### 1) 硬门槛·LUT 动态范围（216 例中 1 例）

- 未达标：`13_wide_banner.jpg / 1440×1920 / zoom15 / default_gray_png`：Rust 输出范围 28–184（span 156），Python 26–184（span 158），差 2 级（门槛允许 −1）。
- 探针：两侧 LUT 相同（预览底图 2600×520 的黑白点 lo=27 / hi=195）；用该 LUT 的 Python 输出与 Rust 输出 PSNR 52.05 dB / MAE 0.285 级 / 16 档同档 98.30% / 最大 3 级。
- 根因：差异只在最暗端单个像素。Rust 输出最低端分布 [[28, 2], [29, 2], [30, 2], [32, 1], [33, 4]]，Python 为 [[26, 1], [28, 1], [29, 2], [30, 2], [32, 2]]：最暗 1 个像素在重采样时差 1 级，经 tone 对比度放大成 2 级，被「单像素极值」门槛放大成整图 span 差。
- 处置：不改代码（LUT 公式、底图缩放与极值方向均与旧版一致）。建议该硬门槛改为按占像素 ≥0.1% 的分位区间比较；继续用单像素极值时应允许 −2 级。

#### 2) 默认灰度 PNG·单张最差 PSNR 36.39 dB（< 38）与 3) 单张最差 16 档同档 0.9247（< 0.95）

- 未达标用例全部出自 `04_manga_dots.png`（halftone dots + 1 px 细线，接近 Nyquist 的高对比点阵）：PSNR 最差值在 1072×1448（36.39 dB），16 档同档最差值在 758×1024（0.9247）；1440×1920 也有 36.59 dB / 0.9342（该目标为整数 1.2× 放大、无分数裁剪相位，排除框相位因素）。
- 探针（同样本 1440×1920，无 LUT，纯重采样）：Rust Lanczos3 vs Pillow LANCZOS 35.65 dB / MAE 1.711 / 同档 0.9081；同库不同滤波器 Pillow LANCZOS vs BICUBIC 为 32.15 dB / MAE 3.663 / 同档 0.7988；Rust Lanczos3 vs Pillow BICUBIC 为 31.39 dB。Rust 与 Pillow LANCZOS 的差距小于 Pillow 自家 LANCZOS↔BICUBIC 的差距。
- 差异位置：|diff| ≥ 5 的像素 317296 个，平均局部梯度 146.6（全图 88.7），集中在 1 px 线 / 点阵边缘；属同族 Lanczos3 实现的核离散化、边界与舍入差，不是裁剪框错位（框为整数、两实现坐标一致）。
- 汇总面：默认灰度 PNG 中位 53.16 dB、均值 MAE 0.302、16 档同档均值 98.27% 均达标；14 个样本中除 texture 类外各类中位 PSNR 43.27–81.15 dB，text 硬边类 53.21 dB 达标。LUT 的 40% 对比度扩展会把 1 级差放大成 1–2 级；16 档每档宽 17 级，1 级差即有约 1/17 的像素跨档，MAE 1.25–1.37 对应同档 92.5–93.4%。
- 处置：不改代码。要与旧版逐像素一致只能换用与 Pillow 相同的重采样核实现（放弃 fast_image_resize SIMD 提速），当前 SSIM 0.9989 / 中位 53 dB 观感无差，不划算；记录为极端纹理样本的已知边界。

#### 4) gray_jpg·对 Python JPG 的单张最差 35.04 dB（< 40）

- 例：`04_manga_dots.png / 1440×1920 / center`。编码器本身一致：编码损失差（Python−Rust）+0.007 dB（Rust JPG↔PNG 41.660 vs Python 41.667），同渲染无损 PNG 已是 36.59 dB；全 53 例编码损失差均值 0.005 / 最大 0.080 dB（门槛 ≤ 0.5），JPG 体积为 Pillow 的 0.896×。
- 根因：继承第 2 条的重采样差，并由 JPEG 量化放大；非 jpeg-encoder 劣化。处置：不改代码。

#### 5) color_jpg·对 Python JPG 的单张最差 33.20 dB（< 40）

- 例：`05_noise.png / 758×1024 / center`（逐像素独立随机噪声）。编码损失差 −0.001 dB（Rust JPG↔PNG 33.074 vs Python 33.073，Rust 略高）；该样本同渲染无损 PNG 仅 41.67 dB（RGB），q93 JPEG 在纯噪声上本身损失就大（Python 自身 JPG↔PNG 33.07 dB）；全 53 例编码损失差均值 0.003 / 最大 0.023 dB。
- 根因：噪声样本重采样差 + JPEG 在高熵噪声上的固有量化损失；非编码器劣化。处置：不改代码。

#### 6) 附：耗时离群说明

- 矩阵中 Python 侧耗时 > 5 s 的用例：`13_wide_banner.jpg / 1440x1920 / center / color_jpg`（3181.5 s）；其余用例均在 0.1–1.3 s 量级。复测同一用例：Python 渲染 47.2 ms + JPEG 编码 20.8 ms = 68.0 ms。属测量时的一次性环境停顿（系统挂起 / 后台扫描等），与代码路径无关；耗时仅记录、非门槛。

- 归因数据：`reports/quality-attribution-probe.json`（`tools/quality_compare.py --attribution-probe` 生成，复现约数秒）。

- 处理原则：N10 只量化与归因，不在本节点默默改实现；上述均无需回填 N05–N09 实现节点，已回填的仅为报告口径说明。
