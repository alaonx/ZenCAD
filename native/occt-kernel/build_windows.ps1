# ZenCAD 极度裁剪版 OpenCASCADE 独立工业内核一键构建脚本（Windows x64 / 静态 CRT 零外部依赖）
$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $false

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$ThirdPartyDir = Join-Path $ScriptDir "third_party"
$OcctDir = Join-Path $ThirdPartyDir "OCCT"
$OcctBuildDir = Join-Path $ScriptDir "build_occt"
$BridgeBuildDir = Join-Path $ScriptDir "build"

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vsRoot = & $vswhere -products * -latest -property installationPath
if (-not $vsRoot) { throw "未找到 Visual Studio BuildTools" }

$vcvars = Join-Path $vsRoot "VC\Auxiliary\Build\vcvars64.bat"
$cmakeExe = Join-Path $vsRoot "Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe"
$ninjaExe = Join-Path $vsRoot "Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja\ninja.exe"
if (-not (Test-Path $cmakeExe)) { $cmakeExe = "cmake" }
if (-not (Test-Path $ninjaExe)) { $ninjaExe = "ninja" }

if (-not (Test-Path (Join-Path $OcctDir "CMakeLists.txt"))) {
    New-Item -ItemType Directory -Force -Path $ThirdPartyDir | Out-Null
    Write-Host "[ZenCAD] 正在浅克隆 OpenCASCADE V7_8_1 源码..."
    & git clone --quiet --depth 1 --branch V7_8_1 https://github.com/Open-Cascade-SAS/OCCT.git $OcctDir
    if ($LASTEXITCODE -ne 0) { throw "克隆 OCCT V7_8_1 失败" }
}

New-Item -ItemType Directory -Force -Path $OcctBuildDir | Out-Null
New-Item -ItemType Directory -Force -Path $BridgeBuildDir | Out-Null

$targets = @(
    "TKernel","TKMath","TKG2d","TKG3d","TKGeomBase","TKBRep",
    "TKGeomAlgo","TKTopAlgo","TKShHealing","TKMesh","TKPrim","TKBO","TKBool","TKFillet",
    "TKCDF","TKLCAF","TKCAF","TKXCAF","TKXSBase","TKDE","TKDESTEP","TKDEIGES"
) -join " "

$cmdScript = @"
call "$vcvars" >nul
echo [ZenCAD] Step 1/3: 配置极度裁剪静态 OCCT (静态 CRT /MT + MinSizeRel)...
"$cmakeExe" -G Ninja -S "$OcctDir" -B "$OcctBuildDir" ^
  -DCMAKE_POLICY_VERSION_MINIMUM=3.5 ^
  -DCMAKE_MAKE_PROGRAM="$ninjaExe" ^
  -DCMAKE_BUILD_TYPE=MinSizeRel ^
  -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded ^
  -DCMAKE_CXX_FLAGS_MINSIZEREL="/MT /O1 /Ob1 /Gy /Gw /DNDEBUG /EHsc /bigobj" ^
  -DCMAKE_C_FLAGS_MINSIZEREL="/MT /O1 /Ob1 /Gy /Gw /DNDEBUG" ^
  -DBUILD_LIBRARY_TYPE=Static ^
  -DBUILD_MODULE_FoundationClasses=ON ^
  -DBUILD_MODULE_ModelingData=ON ^
  -DBUILD_MODULE_ModelingAlgorithms=ON ^
  -DBUILD_MODULE_ApplicationFramework=ON ^
  -DBUILD_MODULE_DataExchange=ON ^
  -DBUILD_MODULE_Visualization=OFF ^
  -DBUILD_MODULE_Draw=OFF ^
  -DBUILD_MODULE_DETools=OFF ^
  -DBUILD_DOC_Overview=OFF ^
  -DUSE_FREETYPE=OFF ^
  -DUSE_FREEIMAGE=OFF ^
  -DUSE_FFMPEG=OFF ^
  -DUSE_VTK=OFF ^
  -DUSE_RAPIDJSON=OFF ^
  -DUSE_TBB=OFF ^
  -DUSE_OPENVR=OFF ^
  -DUSE_DRACO=OFF ^
  -DUSE_TK=OFF ^
  -DUSE_TCL=OFF ^
  -DUSE_XLIB=OFF ^
  -DUSE_OPENGL=OFF ^
  -DUSE_GLES2=OFF ^
  -DUSE_EIGEN=OFF ^
  -DINSTALL_DIR="$OcctBuildDir\install"
if errorlevel 1 exit /b %errorlevel%

echo [ZenCAD] Step 2/3: 编译必需的 22 个 OCCT 静态核心库...
"$cmakeExe" --build "$OcctBuildDir" --target $targets -j 6
if errorlevel 1 exit /b %errorlevel%

echo [ZenCAD] Step 3/3: 链接产出单一零依赖 zencad_occt.dll...
"$cmakeExe" -G Ninja -S "$ScriptDir" -B "$BridgeBuildDir" ^
  -DCMAKE_POLICY_VERSION_MINIMUM=3.5 ^
  -DCMAKE_MAKE_PROGRAM="$ninjaExe" ^
  -DCMAKE_BUILD_TYPE=MinSizeRel ^
  -DOCCT_INCLUDE_DIR="$OcctBuildDir\inc" ^
  -DOCCT_LIB_DIR="$OcctBuildDir\win64\vc14\lib"
if errorlevel 1 exit /b %errorlevel%

"$cmakeExe" --build "$BridgeBuildDir" --target zencad_occt -j 4
"@

$tmpBat = Join-Path $BridgeBuildDir "run_build.bat"
[System.IO.File]::WriteAllText($tmpBat, $cmdScript, [System.Text.Encoding]::ASCII)

& cmd.exe /c "`"$tmpBat`""
if ($LASTEXITCODE -ne 0) { throw "编译 zencad_occt.dll 失败" }

$dllPath = Join-Path $BridgeBuildDir "zencad_occt.dll"
if (-not (Test-Path $dllPath)) { throw "未找到输出产物: $dllPath" }

$sizeMb = [Math]::Round((Get-Item $dllPath).Length / 1MB, 2)
Write-Host "[ZenCAD] 编译成功！产物: $dllPath ($sizeMb MB)"
