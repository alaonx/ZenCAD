<p align="center">
  <img src="assets/app_icon_512.png" alt="ZenCAD Logo" width="72" height="72" />
</p>

<h1 align="center">ZenCAD</h1>

<p align="center">
  <strong>极致轻量、秒开即用的 CAD 无限画布看图器（DWG / DXF / PDF / 图片）</strong>
</p>

<p align="center">
  完全本地离线 · 图纸数据不上传 · 纯 Rust 原生 GPU 渲染 · 零运行库依赖
</p>

<p align="center">
  <a href="https://github.com/alaonx/ZenCAD/releases"><img src="https://img.shields.io/badge/version-v0.2.1-2563eb?style=flat-square" alt="Version" height="20" /></a>&nbsp;
  <a href="https://github.com/alaonx/ZenCAD/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-10b981?style=flat-square" alt="License" height="20" /></a>&nbsp;
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS-475569?style=flat-square" alt="Platform" height="20" />&nbsp;
  <img src="https://img.shields.io/badge/size-~12%20MB-0f172a?style=flat-square" alt="Size" height="20" />
</p>

## 界面预览

### 多格式混合画布（DXF + 系统原生多页 PDF + PNG）
![ZenCAD 多格式混合画布](assets/screenshots/preview_mixed.png)

### 浅色主题（CAD 矢量看图与图层控制）
![ZenCAD 浅色主题界面](assets/screenshots/preview_light.png)

### 深色主题
![ZenCAD 深色主题界面](assets/screenshots/preview_dark.png)

---

## 为什么做 ZenCAD？

日常审图、核对机械/建筑工程资料时，往往要同时打开几十张 DWG / DXF 图纸、规范 PDF 与现场参考图，而传统看图软件动辄数百 MB、启动缓慢、附带广告弹窗或强制登录。**ZenCAD** 立足第一性原理，采用纯 Rust + 原生 GPU 管线从零构建：

| 维度 | ZenCAD 设计特点 |
| :--- | :--- |
| **极致体积** | Windows 单文件 `zencad.exe` **仅约 12 MB**，无 Electron / 无 WebView / 无外置 PDFium |
| **零依赖即开即用** | Windows 静态 CRT（`+crt-static`），**0 外部 VC++ DLL 依赖**，拷贝即运行 |
| **多格式原生融合** | 同一无限画布直接混排 **DWG / DXF + 系统原生 PDF + 常见图片**，拖入文件夹一键归整 |
| **隐私安全** | **完全本地离线**，图纸数据绝不上传（仅手动点击「检查更新」时向 GitHub 查询新版） |
| **资源占用** | 事件驱动按需重绘，静态看图 **0% CPU / 0% GPU**；解析后立即释放原始 AST |
| **原生流畅** | Windows 原生 DX12 / macOS 原生 Metal 抗锯齿矢量渲染，支持 8×8 空间分块裁剪与 512px GPU LOD 缓存 |

---

## 核心功能

### 1. 多格式无限画布与自然顺序自动排版
- **图片 + 系统原生 PDF 混合画板**：直接拖入 `.dwg` / `.dxf`、`.pdf` 及常见图片（`PNG / JPG / JPEG / WebP / BMP`），或拖入整个文件夹自动一并加载混排进同一张无限画布；
- **系统原生多页 PDF 引擎**：Windows 原生调用 `Windows.Data.Pdf`、macOS 原生调用 `CoreGraphics`（零外置 DLL）；多页 PDF 支持按需懒渲染（最多缓存 6 页防爆显存）、左侧「PDF 页面」导航栏与 `PageUp / PageDown` 快捷翻页；
- **横向连排 + 上下分组按列对齐**：多线程并发解析严格保持进入/自然顺序；首次拖入默认横向连续一字排开，单张追加自动接在最右侧且顶栏齐平；再次拖入一批多图自动在正下方新起一行，数量相同时自动按列槽居中对齐（方便旧版/新版或工程图/展开图上下 1 对 1 对照）；点击顶栏「平铺」可一键收拢为紧凑多行网格；
- **工作台快照（`.zencad`）**：一键保存与恢复全部画板位置、缩放视角、PDF 当前页码及 CAD 图层显隐状态。

### 2. 多图审图效率工具
- **左键自由框选多选**：`选择 (V)` 模式下左键拖拽拉出蓝色选框（支持 `Ctrl / Shift` 增减选），画布底部居中浮出批量操作胶囊，支持按画布自然阅读顺序换行一键**复制全部图纸名称**（或按 `Ctrl+C`）及**批量关闭选中**；
- **单图一键复制名称**：每张画板顶栏右侧配备矢量复制图标，一键复制完整文件名（含后缀）；
- **一键清空二次确认**：左侧「画布图纸」右上角提供「清空」按钮，弹出居中模态确认框，防止误触；
- **极简模式（Zen Mode）**：按 `Tab` / `F11` 隐藏全部边栏，全画布无干扰沉浸审图。

### 3. 专业 CAD 矢量看图与图层控制
- **图层高亮与孤立**：**单击左侧图层行**在画布中以高对比暖琥珀色加粗高亮该图层全部线段，**双击孤立**仅显示该图层；
- **零抖动悬浮检视卡片**：右上角悬浮卡片展示选中图元属性、选中图层详情与跨图纸文字搜索结果，展开收起不挤压画布宽度；
- **布局空间与字体兼容**：完整支持 `Model` / `Layout` 纸张视口裁剪与空布局居中轻提示；内置原生 `.shx` / 中文 BigFont 矢量字体及系统 CJK 回退，支持浅色 / 深色双主题与黑白工程打印预览。

### 4. 精准测量、叠图比对与高清交付
- **两图一键叠图比对（Diff）**：支持 WCS 真实坐标 / 包围盒中心 / 左下角对齐，自动生成「灰不变 / 绿新增 / 红删除」三图层差异画板；
- **OSNAP 对象捕捉 + 正交测量**：自动吸附端点、中点、圆心、象限点；测距（`D`）与测面积（`A`）支持按住 `Shift` 临时正交或 `F8` 常驻正交，带实时垂足辅助线；
- **全格式高清框选截图**：`S` 或 `Ctrl+Shift+C` 拖选任意 CAD、PDF 或图片区域直出系统剪贴板；`Ctrl+C` 智能复制多选名称、图元文字或当前视野高清图；
- **矢量交付与桌面集成**：支持 CAD 单图或当前视野导出**真矢量 PDF** 与 **4K 高清 PNG**；Windows 支持右键单个文件/文件夹直开、打开方式集成与跨进程**单实例合并**。

---

## 常用快捷键

| 快捷键 / 操作 | 功能说明 |
| :--- | :--- |
| `V` / `D` / `A` / `S` | 切换 **选择** / **测距** / **测面积** / **框选截图** |
| `按住 Shift` / `F8` | 测量时临时或常驻**正交锁定**（保持绝对水平 / 垂直） |
| `F3` | 开启 / 关闭对象捕捉（OSNAP） |
| `右键` / `Enter`（测面积时） | 闭合多边形并锁定面积与周长；`Alt + 左键` 点击闭合图元直读面积 |
| `F` / `L` | 适应全部画板 / 显示或隐藏左侧面板 |
| `Tab` / `F11` | 进入或退出无干扰极简模式（Zen Mode） |
| `Ctrl+F`（macOS: `Cmd+F`） | 跨全部 CAD 图纸文字搜索与定位 |
| `Ctrl+C` / `Ctrl+Shift+C` | 智能复制多选名称、图元文字或当前视野 / 框选高清截图到剪贴板 |
| `中键` / `右键` / `Space + 左键` | 平移无限画布（鼠标滚轮以光标为中心缩放） |
| `左键拖拽画布` | 自由框选多张画板（一键复制全部名称、原地平铺或批量关闭） |
| `PageUp` / `PageDown` | 多页 PDF 画板快速切换上下页 |
| `单击` / `双击` 图层行 | 在画布高亮选中图层 / 孤立仅显示该图层 |
| `Esc` | 取消测量、清除选中或关闭弹窗（再次按退出极简模式） |

---

## 安装与构建

### 下载预编译版本（推荐，直接安装即可使用）
前往 [GitHub Releases](https://github.com/alaonx/ZenCAD/releases) 下载对应平台产物：
- **Windows x64**：安装向导 `*-windows-x64-setup.exe`（支持右键菜单与文件关联）或绿色单文件便携包 `*-windows-x64-portable.zip`
- **macOS（Apple Silicon + Intel 通用）**：`*-macos-universal.dmg`

> 绿色便携版如需在 Windows 资源管理器注册右键菜单，可运行 `zencad.exe --register-context-menu`（免管理员，随时可通过 `--unregister-context-menu` 干净卸载）。

### 从源码构建（适合进阶）

需要 Rust 1.92+：

```bash
# 运行全部单元测试
cargo test --workspace

# 构建并启动 Release 版本（可直接传入图纸、PDF、图片或目录路径）
cargo run --release -p cad-app -- path/to/folder_or_file
```

---

## 项目结构

```text
ZenCAD/
├── assets/                 # 品牌多分辨率应用图标 (.ico / .png) 与 README 预览图
├── crates/
│   ├── cad-core/           # DWG/DXF 解析、原生 SHX/BigFont、8×8 空间分块、Diff 引擎与 OSNAP/测量
│   ├── cad-render/         # wgpu 单后端 2D 抗锯齿管线、视锥分块裁剪、LOD 缓存与高清 PNG 渲染
│   ├── cad-export/         # pdf-writer 真矢量 PDF 导出（含视口裁剪与矢量字形轮廓）
│   └── cad-app/            # eframe/egui 桌面主程序、混合画板与系统原生 PDF/图片解码、自动排版与桌面集成
├── packaging/              # Windows Inno Setup 安装脚本与 macOS Info.plist
├── .github/workflows/      # Windows & macOS 自动测试与发版工作流
└── CHANGELOG.md            # 各版本正式更新日志（发版时自动同步至 GitHub Releases）
```

---

## 更新日志与开源协议

- 完整版本变更记录见 [CHANGELOG.md](CHANGELOG.md) 与 [GitHub Releases](https://github.com/alaonx/ZenCAD/releases)。
- 本项目采用 [Apache License 2.0](LICENSE) 开源许可协议；第三方核心依赖（如 `acadrust` 采用 MPL-2.0 等）遵循各自原有协议。
- 欢迎在 [GitHub Issues](https://github.com/alaonx/ZenCAD/issues) 提交打不开的图纸样本或功能建议。
