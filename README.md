<p align="center">
  <img src="assets/app_icon_512.png" alt="ZenCAD Logo" width="72" height="72" />
</p>

<h1 align="center">ZenCAD</h1>

<p align="center">
  <strong>体积最小，最轻量，即开即用的 2D CAD（DWG / DXF）无限画布查看器</strong>
</p>

<p align="center">
  完全本地离线 · 图纸数据不上传 · 纯 Rust 原生 GPU 渲染 · 零运行库依赖
</p>

<p align="center">
  <a href="https://github.com/alaonx/ZenCAD/releases"><img src="https://img.shields.io/badge/version-v0.2.0-2563eb?style=flat-square" alt="Version" height="20" /></a>&nbsp;
  <a href="https://github.com/alaonx/ZenCAD/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-10b981?style=flat-square" alt="License" height="20" /></a>&nbsp;
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS-475569?style=flat-square" alt="Platform" height="20" />&nbsp;
  <img src="https://img.shields.io/badge/size-~12%20MB-0f172a?style=flat-square" alt="Size" height="20" />
</p>

## 界面预览

### 浅色主题
![ZenCAD 浅色主题界面](assets/screenshots/preview_light.png)

### 深色主题
![ZenCAD 深色主题界面](assets/screenshots/preview_dark.png)

---

## 为什么做 ZenCAD？

日常审图、核对机械/建筑 DWG/DXF 图纸时，大多数看图工具动辄数百 MB、启动缓慢、附带账号登录或后台联网组件。**ZenCAD** 立足第一性原理，使用纯 Rust + 原生 GPU 管线从零构建：

| 维度 | ZenCAD 设计特点 |
| :--- | :--- |
| **极致体积** | Windows 单文件 `zencad.exe` **约 12 MB 左右**，无 Electron / 无 WebView / 无外置 PDFium |
| **零依赖即开即用** | Windows 启用静态 CRT（`+crt-static`），**0 外部 VC++ DLL 依赖**，拷贝即运行 |
| **隐私安全** | **完全本地离线**，图纸数据绝不上传（仅手动点击「检查更新」时向 GitHub 查询新版） |
| **资源占用** | 事件驱动按需重绘，静态看图 **0% CPU / 0% GPU**；解析后立即释放原始 AST |
| **原生流畅** | Windows 原生 DX12 / macOS 原生 Metal 抗锯齿矢量渲染，支持 8×8 空间分块裁剪与 512px GPU LOD 缓存 |

---

## 核心功能

- **无限画布多图混排（Artboard Canvas）**
  - 支持直接拖入 `.dwg` / `.dxf` 矢量图纸、**系统原生 PDF**（Windows `Windows.Data.Pdf` / macOS `CoreGraphics`，零外部 DLL、支持多页按需翻页）与常见图片（`PNG / JPG / JPEG / WebP / BMP`），或拖入整个文件夹按自然顺序一键混排进同一画布；
  - 批拖与追加画板自动按**进入顺序**做自适应货架紧凑排版（16:10 黄金比例、同行顶栏齐平），框选多图点击「平铺」仅原地重排所选图纸；
  - 支持左键自由框选多张图纸，底部浮出批量操作栏（一键按画布阅读顺序换行复制全部图纸名称 / 批量关闭），画板顶栏支持一键复制单图完整名称，左侧栏支持带二次确认的一键清空全部画布；
  - 支持将多图布局、视角、PDF 页码与图层显隐保存为 `.zencad` 工作台快照，下次一键恢复；
  - 按 `Tab` / `F11` 一键切换**极简模式（Zen Mode）**，隐藏全部边栏沉浸看图。
- **高效看图与图层控制**
  - **单击左侧图层行**直接在画布以高对比暖琥珀色加粗高亮该图层全部线段，**双击孤立**仅看此层；
  - 右上角采用**零抖动悬浮检视卡片**展示选中图元、选中图层及文字搜索结果，展开收起不挤压画布；
  - 完整支持 `Model` / `Layout` 布局空间及纸张视口裁剪，空布局自动呈现居中轻提示；
  - 兼容原生 `.shx` / 中文 BigFont 矢量字体与系统 CJK 字体无损回退，支持深色 / 浅色与黑白工程打印预览。
- **精准测量与工程审图**
  - **两图一键叠图比对（Diff）**：支持 WCS 真实坐标 / 包围盒中心 / 左下角对齐，生成「灰不变 / 绿新增 / 红删除」三图层差异画板；
  - **OSNAP 对象捕捉 + 正交测量**：自动吸附端点、中点、圆心、象限点；测距（`D`）与测面积（`A`）支持按住 `Shift` 临时正交或 `F8` 常驻正交，带垂足辅助线；
  - **框选高清截图直出剪贴板**：`S` 或 `Ctrl+Shift+C` 拖选任意区域零磁盘写入剪贴板；`Ctrl+C` 智能复制选中文字/属性或当前视野高清图；
  - **高质量交付导出**：单张图纸或当前视野一键导出**真矢量 PDF** 与 **4K 高清 PNG**。
- **桌面原生集成**
  - Windows 支持右键单个图纸/文件夹直开与「打开方式」图标集成，内置跨进程**单实例合并**（多选打开自动汇入同一画布）。

---

## 常用快捷键

| 快捷键 / 操作 | 功能说明 |
| :--- | :--- |
| `V` / `D` / `A` / `S` | 切换 **选择** / **测距** / **测面积** / **框选截图** |
| `按住 Shift` / `F8` | 测量时临时或常驻**正交锁定**（保持绝对水平 / 垂直） |
| `F3` | 开启 / 关闭对象捕捉（OSNAP） |
| `右键` / `Enter`（测面积时） | 闭合多边形并锁定面积与周长；`Alt + 左键` 点击闭合图元直读面积 |
| `F` / `L` | 适应全部画板 / 显示或隐藏左侧图层面板 |
| `Tab` / `F11` | 进入或退出无干扰极简模式（Zen Mode） |
| `Ctrl+F`（macOS: `Cmd+F`） | 跨全部画布图纸文字搜索与定位 |
| `Ctrl+C` / `Ctrl+Shift+C` | 智能复制图元文字或当前视野 / 框选高清截图到剪贴板 |
| `中键` / `右键` / `Space + 左键` | 平移无限画布（鼠标滚轮以光标为中心缩放） |
| `左键拖拽画布` | 自由框选多张图纸（一键复制全部图纸名称或批量关闭） |
| `PageUp` / `PageDown` | 多页 PDF 画板快速切换上下页 |
| `单击` / `双击` 图层行 | 在画布高亮选中图层 / 孤立仅显示该图层 |
| `Esc` | 取消测量、清除高亮选中或关闭弹窗（再次按退出极简模式） |

---

## 安装与构建

### 下载预编译版本（推荐，直接安装即可使用）
前往 [GitHub Releases](https://github.com/alaonx/ZenCAD/releases) 下载对应平台产物：
- **Windows x64**：绿色单文件便携包 `zencad-*-windows-x64-portable.zip` 或安装向导 `*-setup.exe`
- **macOS（Apple Silicon + Intel 通用）**：`zencad-*-macos-universal.dmg`

> 绿色便携版如需在 Windows 资源管理器注册右键菜单，可运行 `zencad.exe --register-context-menu`（免管理员，随时可通过 `--unregister-context-menu` 干净卸载）。

### 从源码构建（适合进阶）

需要 Rust 1.92+：

```bash
# 运行全部单元测试
cargo test --workspace

# 构建并启动 Release 版本（可直接传入图纸或目录路径）
cargo run --release -p cad-app -- path/to/drawing.dwg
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
│   └── cad-app/            # eframe/egui 桌面主程序、双主题 UI、单实例合并与系统集成
├── packaging/              # Windows Inno Setup 安装脚本与 macOS Info.plist
└── .github/workflows/      # Windows & macOS 自动测试与发版工作流
```

---

## 开源协议与反馈

- 本项目采用 [Apache License 2.0](LICENSE) 开源许可协议；第三方核心依赖（如 `acadrust` 采用 MPL-2.0 等）遵循各自原有协议。
- 欢迎在 [GitHub Issues](https://github.com/alaonx/ZenCAD/issues) 提交打不开的图纸样本或功能建议。
