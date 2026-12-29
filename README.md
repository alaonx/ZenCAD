<p align="center">
  <img src="assets/app_icon_512.png" alt="ZenCAD Logo" width="76" height="76" />
</p>

<h1 align="center">ZenCAD</h1>

<p align="center">
  <strong>简体中文</strong> | <a href="README_EN.md">English</a>
</p>

<p align="center">
  <strong>旗舰轻量级完整 2D + 3D 创建与编辑 CAD（DWG / DXF / STEP / IGES / STL / OBJ / 3MF / glTF / PDF）</strong>
</p>

<p align="center">
  纯原生 Rust + wgpu · 完全离线零上传 · 2D 工程绘图与 3D 实体建模一体化协同 · 单文件秒开即用
</p>

<p align="center">
  <a href="https://github.com/alaonx/ZenCAD/releases"><img src="https://img.shields.io/badge/version-v1.0.1-2563eb?style=flat-square" alt="Version" height="20" /></a>&nbsp;
  <a href="https://github.com/alaonx/ZenCAD/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-10b981?style=flat-square" alt="License" height="20" /></a>&nbsp;
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS-475569?style=flat-square" alt="Platform" height="20" />&nbsp;
  <img src="https://img.shields.io/badge/Windows%20x64-14.77%20MB-0f172a?style=flat-square" alt="Binary Size" height="20" />&nbsp;
  <a href="https://github.com/alaonx/ZenCAD/stargazers"><img src="https://img.shields.io/github/stars/alaonx/ZenCAD?style=flat-square&logo=github&label=Stars&color=f59e0b" alt="GitHub Stars" height="20" /></a>
</p>

<p align="center">
  <a href="https://github.com/alaonx/ZenCAD/releases">下载最新版</a> ·
  <a href="https://github.com/alaonx/ZenCAD/issues">反馈问题与建议</a> ·
  觉得好用？欢迎点个 <a href="https://github.com/alaonx/ZenCAD">⭐ Star</a> 支持开源
</p>

---

## 界面预览

### 2D 工程绘图与编辑工作台（深色 / 浅色高定双主题）
![ZenCAD 2D 绘图与编辑深色主题](assets/screenshots/preview_2d_dark.png)
![ZenCAD 2D 绘图与编辑浅色主题](assets/screenshots/preview_2d_light.png)

### 3D 参数化实体建模与 4×MSAA PBR 视口（深色 / 浅色高定双主题）
![ZenCAD 3D 实体建模深色主题](assets/screenshots/preview_3d_dark.png)
![ZenCAD 3D 实体建模浅色主题](assets/screenshots/preview_3d_light.png)

---

## 产品定位

**ZenCAD** 是 Zen 极简工业工具家族的旗舰一体式桌面 CAD：把 **2D 矢量工程制图与编辑**、**3D 参数化实体建模**、**2D↔3D 一键互转协同** 以及 **全格式工业文件双向兼容** 融合进单个轻量级离线原生桌面程序中，告别动辄数 GB 的庞大安装套件与云端账号束缚。

## 核心能力

### 1. 完整 2D 绘图与编辑工作台
- **完备图元创建**：直线（`L`）、矩形（`R`）、圆（`C`）、圆弧（`A`）、连续/闭合多段线（`P`）、文字注释（`T`）、线性尺寸标注（`D`）；
- **专业 CAD 编辑命令**：移动（`M`）、复制（`CO`）、旋转（`RO`）、镜像、缩放、**平行/同心/轮廓等距偏移（`O`）**、图层管理（显隐/锁定/线型/配色）与 100 步 `Undo / Redo`；
- **高精度交互体验**：实时 **OSNAP 智能捕捉**（端点、中点、圆心、四象限点、网格，快捷键 `F3`）、正交锁定（`F8`）、点选与框选/窗选、动态橡皮筋尺寸预览，以及底部 **CAD 命令输入框**（支持绝对坐标 `100,50`、相对坐标 `@80,0` 与半径/偏移数值直接录入）。

### 2. 完整 3D 参数化实体建模与审图工作台
- **参数化特征树**：支持长方体（含实时倒斜角）、圆柱、空心圆管、圆锥/圆台、球体、**2D 闭合带孔轮廓一键拉伸（Extrude2D）**、**2D 截面旋转成体（Revolve2D）** 与 **布尔运算（合并 / 切除 / 求交）**，所有特征均支持实时编辑尺寸、位移、旋转、缩放、颜色与显隐，且具备完整 `Undo / Redo`；
- **工业级 4×MSAA PBR 视口**：Studio 三点棚拍 PBR / 工程哑光 / 工程白模（Clay）三种质感，实体+棱边 / 纯实体 / 线框 / X-Ray 透视，**XYZ 三轴动态实心斜线剖切**，右上角交互式 **3D ViewCube**；
- **精密 BVH 拾取与报价算重**：点击 3D 特征面直读精确孔径 `Ø` 与表面积，支持两点距离测距，实时计算包络 `L×W×H`、体积与 9 种机械行业常用材质重量估算。

### 3. 2D ↔ 3D 双向一键协同
- **2D → 3D 一键拉伸**：自动识别 2D 图纸中的闭合外轮廓与嵌套内孔（如法兰盘与螺栓孔），一键生成精确带孔 3D 实体并无缝切换至 3D 工作台；
- **3D → 2D 三视图自动投影**：将当前 3D 模型的特征棱边按第一角法自动投影为主视图、俯视图、左视图及外包标注，直接生成可二次编辑的 2D 工程图纸。

---

## 2D / 3D 通用格式双向兼容矩阵

| 类别 | 格式 | 导入支持 | 导出支持 | 说明 |
| :--- | :--- | :---: | :---: | :--- |
| **工程文件** | `.zencad` | ✅ | ✅ | ZenCAD 联合工程文件（无 BOM UTF-8 JSON，完整保存 2D + 3D 与图层/参数） |
| **2D CAD** | `.dwg` / `.dxf` | ✅ | ✅ | 块展开、MTEXT 控制码清洗、Proxy Graphics 代理图元容错解码（含 GBK 代码页）与标准 CAD 双向导出 |
| **2D 出图** | `.pdf` | — | ✅ | 纯 Rust 矢量 PDF 工程图导出（支持系统 CJK 中文字形贝塞尔轮廓） |
| **3D B-Rep** | `.step` / `.stp` | ✅ | ✅ | Lite 模式内置纯 Rust STEP AP214 导入（含 `\X2\` 中文解码）与真实 STEP AP214 导出；Full 模式支持动态加载 OCCT 工业内核 |
| **3D B-Rep** | `.iges` / `.igs` | ✅ (OCCT) | — | 放置独立 `zencad_occt` 动态内核后即刻启用工业级 IGES 导入 |
| **3D 网格** | `.stl` / `.obj` / `.3mf` / `.glb` | ✅ | ✅ | 支持 Binary/ASCII STL、OBJ+MTL、3MF 工业制造包与 glTF 2.0 / GLB 双向读写 |
| **3D 点云/扫描** | `.ply` / `.gltf` | ✅ | — | 支持 ASCII / Binary PLY 与 glTF 2.0 场景导入并转换为可编辑 3D 实体 |

---

## 从源码构建

```bash
# 1. 编译检查与全量单元测试（纯 Rust 零 C++ 依赖）
cargo check --workspace --all-targets
cargo test --workspace

# 2. 构建发布版可执行文件（Windows 静态 CRT 零外部 DLL 依赖）
cargo build --release -p zencad-app

# 3. （可选）构建独立 LGPL-2.1 OCCT 工业动态内核（Windows）
./native/occt-kernel/build_windows.ps1
```

### 启动参数

```bash
zencad --mode 2d --light          # 以 2D 绘图模式 + 浅色主题启动
zencad --mode 3d --dark           # 以 3D 建模模式 + 深色主题启动
zencad project.zencad             # 直接打开 .zencad / .dwg / .dxf / .step / .stl 等文件
zencad --register-context-menu    # （Windows）注册资源管理器右键菜单与打开方式（HKCU 免管理员）
zencad --unregister-context-menu  # （Windows）卸载资源管理器右键菜单与打开方式
```

## 支持与反馈

> [!TIP]
> 如果 **ZenCAD** 帮到了你的日常 2D 绘图、3D 建模或看图工作，欢迎点击页面右上角的 **⭐ Star** 支持一下！
> 你的每一颗 Star 都是我们持续维护这一套纯原生、完全离线、无广告开源工业工具的最大动力。
>
> 遇到打不开的图纸或有新功能建议，欢迎随时提交 [GitHub Issues](https://github.com/alaonx/ZenCAD/issues)，也欢迎把项目分享给身边的机械 / 结构工程师同行。

## Zen 极简工业工具家族

全部纯 Rust 原生构建、完全本地离线、Apache-2.0 开源——如果喜欢这一套极简工业工具，欢迎逐个点亮 ⭐ Star：

| 项目 | 核心定位 | 格式 / 能力亮点 |
| :--- | :--- | :--- |
| **[ZenCAD](https://github.com/alaonx/ZenCAD)**（当前仓库） | 旗舰轻量级完整 2D + 3D 离线 CAD | DWG / DXF / STEP / IGES / STL / 3MF / glTF / PDF 创建与编辑 |
| **[Zen2D](https://github.com/alaonx/Zen2D)** | 2D CAD 无限画布极速看图器 | DWG / DXF + 原生多页 PDF + 图片混排、叠图比对与精准测量 |
| **[Zen3D](https://github.com/alaonx/Zen3D)** | 离线轻量 3D CAD 看图与审图器 | STEP / IGES / STL / OBJ / 3MF / glTF 实心剖切、爆炸图与算重 |
| **[ZenSpec](https://github.com/alaonx/ZenSpec)** | 机械工程师 Spotlight 级离线速查面板 | 公差配合、螺纹底孔、标准件、型材算重与切削参数秒查 |
| **[ZenTol](https://github.com/alaonx/ZenTol)** | 可视化 1D 尺寸链与公差分析器 | 极值法 / RSS / 百万次蒙特卡洛仿真与 A4 矢量 PDF 计算书 |
| **[ZenNest](https://github.com/alaonx/ZenNest)** | 激光钣金审图核价与下料排料工具 | DXF / DWG 工艺质检高亮、自动算量报价与 1D 型材排料 |

## 开源协议

- **主程序与全部 Rust Crates**：[Apache License 2.0](LICENSE)
- **独立 OCCT 工业内核动态库源码（`native/occt-kernel`）**：[LGPL-2.1 + Open CASCADE Exception](native/occt-kernel/LICENSE.LGPL-2.1)，运行时通过操作系统原生接口动态加载隔离。
