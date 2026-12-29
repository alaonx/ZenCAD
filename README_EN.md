<p align="center">
  <img src="assets/app_icon_512.png" alt="ZenCAD Logo" width="76" height="76" />
</p>

<h1 align="center">ZenCAD</h1>

<p align="center">
  <a href="README.md">简体中文</a> | <strong>English</strong>
</p>

<p align="center">
  <strong>Flagship Lightweight 2D + 3D Offline CAD for Creation &amp; Editing (DWG / DXF / STEP / IGES / STL / OBJ / 3MF / glTF / PDF)</strong>
</p>

<p align="center">
  Pure Native Rust + wgpu · 100% Offline &amp; Zero Telemetry · Seamless 2D Drafting &amp; 3D Solid Modeling · Single Binary Instant Startup
</p>

<p align="center">
  <a href="https://github.com/alaonx/ZenCAD/releases"><img src="https://img.shields.io/badge/version-v1.0.1-2563eb?style=flat-square" alt="Version" height="20" /></a>&nbsp;
  <a href="https://github.com/alaonx/ZenCAD/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-10b981?style=flat-square" alt="License" height="20" /></a>&nbsp;
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS-475569?style=flat-square" alt="Platform" height="20" />&nbsp;
  <img src="https://img.shields.io/badge/Windows%20x64-14.77%20MB-0f172a?style=flat-square" alt="Binary Size" height="20" />&nbsp;
  <a href="https://github.com/alaonx/ZenCAD/stargazers"><img src="https://img.shields.io/github/stars/alaonx/ZenCAD?style=flat-square&logo=github&label=Stars&color=f59e0b" alt="GitHub Stars" height="20" /></a>
</p>

<p align="center">
  <a href="https://github.com/alaonx/ZenCAD/releases">Latest Releases</a> ·
  <a href="https://github.com/alaonx/ZenCAD/issues">Issues &amp; Feature Requests</a> ·
  Enjoying ZenCAD? Give it a <a href="https://github.com/alaonx/ZenCAD">⭐ Star</a>
</p>

---

## Screenshots

### 2D Engineering Drafting & Editing Workbench (Dark / Light Themes)
![ZenCAD 2D Drafting Dark Theme](assets/screenshots/preview_2d_dark.png)
![ZenCAD 2D Drafting Light Theme](assets/screenshots/preview_2d_light.png)

### 3D Parametric Solid Modeling & 4×MSAA PBR Viewport (Dark / Light Themes)
![ZenCAD 3D Modeling Dark Theme](assets/screenshots/preview_3d_dark.png)
![ZenCAD 3D Modeling Light Theme](assets/screenshots/preview_3d_light.png)

---

## Overview

**ZenCAD** is the flagship all-in-one desktop CAD application of the Zen Minimalist Industrial Toolset. It combines **2D vector drafting & editing**, **3D parametric solid modeling**, **one-click 2D ↔ 3D workflows**, and **bidirectional industrial format compatibility** into a single lightweight, fully offline native executable—no multi-gigabyte install suites, no mandatory cloud accounts.

## Key Capabilities

### 1. Complete 2D Drafting & Editing Workbench
- **Full Entity Creation**: Line (`L`), Rectangle (`R`), Circle (`C`), Arc (`A`), Open/Closed Polyline (`P`), Text Annotation (`T`), and Linear Dimension (`D`).
- **Professional CAD Modify Commands**: Move (`M`), Copy (`CO`), Rotate (`RO`), Mirror, Scale, **Parallel / Concentric / Contour Offset (`O`)**, Layer Manager (visibility, lock, linetype, color), and 100-step `Undo / Redo`.
- **Precision Interaction**: Real-time **OSNAP** (endpoint, midpoint, center, quadrant, grid; toggle with `F3`), Ortho lock (`F8`), pick / window / crossing selection, dynamic rubber-band dimension preview, and a bottom **CAD command line** supporting absolute (`100,50`), relative (`@80,0`), radius, and offset inputs.

### 2. Parametric 3D Solid Modeling & Inspection Workbench
- **Parametric Feature Tree**: Box (with live chamfer), Cylinder, Hollow Tube, Cone/Frustum, Sphere, **2D Closed Profile with Holes Extrusion (`Extrude2D`)**, **2D Section Revolution (`Revolve2D`)**, and **Boolean Operations (Union / Cut / Intersect)**. Every feature supports live editing of dimensions, transforms, color, visibility, and full `Undo / Redo`.
- **Industrial 4×MSAA PBR Viewport**: Three appearance presets (Studio 3-point PBR / Engineering Matte / Clay), Shaded + Edges / Shaded / Wireframe / X-Ray display modes, **real-time XYZ solid-hatched section clipping**, and an interactive top-right **3D ViewCube**.
- **Precision BVH Picking & Quoting Metrics**: Click cylindrical faces to read exact bore diameter `Ø` and surface area, measure point-to-point distances, and inspect live bounding box `L×W×H`, volume, and weight estimates across 9 common industrial materials.

### 3. Bidirectional 2D ↔ 3D Collaboration
- **One-Click 2D → 3D Extrude**: Automatically detects closed outer contours and nested inner holes (e.g., flanges with bolt holes) in a 2D drawing to extrude an accurate perforated 3D solid and switch straight to the 3D workbench.
- **Automatic 3D → 2D Orthographic Projection**: Projects 3D feature edges into first-angle front, top, and left engineering views with overall bounding dimensions as directly editable 2D geometry.

---

## 2D / 3D Format Compatibility Matrix

| Category | Formats | Import | Export | Notes |
| :--- | :--- | :---: | :---: | :--- |
| **Project** | `.zencad` | ✅ | ✅ | Unified ZenCAD project file (UTF-8 JSON storing 2D + 3D scenes, layers, and parameters) |
| **2D CAD** | `.dwg` / `.dxf` | ✅ | ✅ | Block expansion, MTEXT cleanup, Proxy Graphics fallback decoding (incl. GBK codepages), and standard CAD export |
| **2D Plotting** | `.pdf` | — | ✅ | Pure Rust true-vector PDF drawing export (with system CJK Bezier glyph outlines) |
| **3D B-Rep** | `.step` / `.stp` | ✅ | ✅ | Lite mode includes pure Rust STEP AP214 import (with `\X2\` Unicode decoding) & real STEP AP214 export; Full mode dynamically loads the OCCT kernel |
| **3D B-Rep** | `.iges` / `.igs` | ✅ (OCCT) | — | Place the standalone `zencad_occt` dynamic kernel alongside the binary to enable industrial IGES import |
| **3D Mesh** | `.stl` / `.obj` / `.3mf` / `.glb` | ✅ | ✅ | Bidirectional Binary/ASCII STL, OBJ+MTL, 3MF manufacturing packages, and glTF 2.0 / GLB |
| **3D Scan / Scene** | `.ply` / `.gltf` | ✅ | — | Imports ASCII/Binary PLY and glTF 2.0 scenes as editable 3D bodies |

---

## Building from Source

```bash
# 1. Type-check and run full test suite (pure Rust, zero C++ dependencies)
cargo check --workspace --all-targets
cargo test --workspace

# 2. Build release binary (Windows static CRT, zero external VC++ DLL dependencies)
cargo build --release -p zencad-app

# 3. (Optional) Build standalone LGPL-2.1 OCCT dynamic kernel (Windows)
./native/occt-kernel/build_windows.ps1
```

### CLI Arguments

```bash
zencad --mode 2d --light          # Launch in 2D drafting mode with Light theme
zencad --mode 3d --dark           # Launch in 3D modeling mode with Dark theme
zencad project.zencad             # Directly open .zencad / .dwg / .dxf / .step / .stl, etc.
zencad --register-context-menu    # (Windows) Register Explorer context menu & Open With (HKCU, no admin required)
zencad --unregister-context-menu  # (Windows) Cleanly remove Explorer context menu & file associations
```

## Support & Feedback

> [!TIP]
> If **ZenCAD** helps with your daily 2D drafting, 3D modeling, or drawing inspection, please consider giving it a **⭐ Star** in the top-right corner!
> Every star motivates us to keep polishing this pure-native, 100% offline, ad-free open-source engineering suite.
>
> Found a drawing that won't open or have a feature idea? Feel free to open a [GitHub Issue](https://github.com/alaonx/ZenCAD/issues) or share ZenCAD with fellow mechanical and structural engineers.

## Zen Minimalist Industrial Toolset

All tools are built in pure Rust, 100% local & offline, and open-sourced under Apache-2.0. If you enjoy this minimalist engineering suite, consider starring the rest of the family:

| Project | Role | Key Formats & Highlights |
| :--- | :--- | :--- |
| **[ZenCAD](https://github.com/alaonx/ZenCAD)** *(this repo)* | Flagship lightweight 2D + 3D offline CAD | DWG / DXF / STEP / IGES / STL / 3MF / glTF / PDF creation & editing |
| **[Zen2D](https://github.com/alaonx/Zen2D)** | Ultra-fast infinite-canvas 2D CAD viewer | Mixed DWG / DXF + native multi-page PDF + images, diff overlay & measurement |
| **[Zen3D](https://github.com/alaonx/Zen3D)** | Lightweight offline 3D CAD viewer & inspector | STEP / IGES / STL / OBJ / 3MF / glTF solid sectioning, explode & mass quoting |
| **[ZenSpec](https://github.com/alaonx/ZenSpec)** | Spotlight-style offline mechanical handbook | ISO/GB fits & tolerances, thread tap drills, fasteners, stock weights & cutting params |
| **[ZenTol](https://github.com/alaonx/ZenTol)** | Visual 1D tolerance stackup & Monte Carlo analyzer | Worst-case / RSS / 1M Monte Carlo simulation & vector A4 PDF reports |
| **[ZenNest](https://github.com/alaonx/ZenNest)** | Laser sheet-metal DFM quoting & 1D nesting tool | DXF / DWG geometry defect check, auto quoting & 1D bar/tube cutting optimization |

## License

- **Main Application & All Rust Crates**: [Apache License 2.0](LICENSE)
- **Standalone OCCT Dynamic Kernel Sources (`native/occt-kernel`)**: [LGPL-2.1 + Open CASCADE Exception](native/occt-kernel/LICENSE.LGPL-2.1), dynamically loaded at runtime via OS-native APIs for strict license isolation.
