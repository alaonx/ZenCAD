# Changelog

All notable changes to **ZenCAD** will be documented in this file.

## v1.0.1

### System Integration & Packaging
- **Windows 系统深度集成（HKCU 免管理员）**：新增 `--register-context-menu` 与 `--unregister-context-menu` 原生注册表命令，完整注册 `.zencad` / `.dwg` / `.dxf` / `.step` / `.stp` / `.igs` / `.iges` / `.stl` / `.obj` / `.3mf` / `.glb` / `.gltf` / `.ply` 共 13 种工业格式的右键菜单（「用 ZenCAD 打开」+ 应用图标）、`OpenWithProgids` 与「打开方式」列表。
- **Windows 10/11 原生深浅色标题栏同步**：切换深色 / 浅色高定主题时自动通过 DWM 同步系统窗口标题栏配色，视觉浑然一体。
- **单实例合并打开与窗口唤醒**：新增本地 IPC 单实例守护，从资源管理器右键或双击打开工程、2D 图纸与 3D 模型时自动合并至已运行的 ZenCAD 主窗口并即时前置聚焦。
- **Windows 安装包与 macOS 通用镜像升级**：发布流程同步提供 Windows x64 Inno Setup 安装包（支持桌面快捷方式、右键菜单、`.zencad` 默认关联与完整卸载清理）及便携 ZIP，并优化 macOS Universal `.dmg` 多分辨率图标与 `/Applications` 拖拽安装体验。

### UI & Experience
- **「关于与快捷键」弹窗全新升级**：采用居中阴影模态卡片设计，内置「关于 / 快捷键」双标签胶囊切换（完整中英双语）、高清应用图标、仓库地址一键复制、GitHub Issues 快速反馈、5 态纯手动检查更新（零后台联网）、3D 内核状态提示及 2D / 3D / 系统分组立体键帽快捷键速查。

## v1.0.0

### Highlights
- **一体式 2D + 3D 双工作台 CAD**：集成完整 2D 矢量绘图编辑工作台与 3D 参数化实体建模工作台，支持统一 `.zencad` 联合工程格式与中英双语、亮/暗双主题。
- **2D 创建与编辑引擎**：
  - 支持直线、矩形、圆、圆弧、多段线、文字、线性标注的交互绘制与数值精编；
  - 支持移动、复制、旋转、镜像、缩放、平行/同心/轮廓偏移、图层管理与 100 步 `Undo / Redo`；
  - 实时 OSNAP 捕捉（端点/中点/圆心/四象限点/网格）、正交模式、框选/窗选与底部 CAD 命令输入框；
  - 双向兼容 DWG / DXF（含块展开、MTEXT 清洗与 Proxy Graphics 代理实体容错解码）及纯 Rust 高清矢量 PDF 导出。
- **3D 参数化建模与双核引擎**：
  - 支持长方体（含倒斜角）、圆柱、空心圆管、圆锥/圆台、球体、2D 带孔轮廓拉伸（`Extrude2D`）、2D 旋转成体（`Revolve2D`）与布尔合并/切除/求交；
  - 内置 4×MSAA Studio PBR 渲染器、金属 PBR / 工程哑光 / 工程白模材质预设、XYZ 动态实心斜线剖切与交互式 3D ViewCube；
  - 双向支持纯 Rust 标准 STEP AP214 导入导出、STL / OBJ / 3MF / GLB 导入导出、PLY / glTF 导入及可选动态加载 `zencad_occt` 工业 B-Rep 内核。
- **2D ↔ 3D 协同工作流**：
  - 支持 2D 闭合外框与内孔自动提取并一键拉伸为 3D 带孔实体；
  - 支持将 3D 场景按第一角法自动投影为主视图、俯视图、左视图并直接写入 2D 图纸。
