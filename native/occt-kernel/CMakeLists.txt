cmake_minimum_required(VERSION 3.16)
project(zencad_occt LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

# Windows 使用静态 CRT (/MT)，确保 zencad_occt.dll 零外部 vcruntime140.dll 依赖
if(MSVC)
    set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")
    foreach(flag_var CMAKE_CXX_FLAGS CMAKE_CXX_FLAGS_RELEASE CMAKE_CXX_FLAGS_MINSIZEREL
                     CMAKE_C_FLAGS CMAKE_C_FLAGS_RELEASE CMAKE_C_FLAGS_MINSIZEREL)
        if(${flag_var} MATCHES "/MD")
            string(REGEX REPLACE "/MD" "/MT" ${flag_var} "${${flag_var}}")
        endif()
    endforeach()
endif()

set(OCCT_INCLUDE_DIR "" CACHE PATH "已配置编译好的 OCCT 头文件目录 (include/opencascade)")
set(OCCT_LIB_DIR "" CACHE PATH "已编译好的最小静态 OCCT 库目录 (.lib / .a)")
set(OCCT_SRC_DIR "${CMAKE_CURRENT_SOURCE_DIR}/third_party/OCCT/src" CACHE PATH "OCCT src 目录")

if(NOT OCCT_INCLUDE_DIR OR NOT OCCT_LIB_DIR)
    message(FATAL_ERROR "请指定 -DOCCT_INCLUDE_DIR=... 和 -DOCCT_LIB_DIR=...")
endif()

set(OCCT_MIN_GRAPHIC3D_SRCS
    "${OCCT_SRC_DIR}/Graphic3d/Graphic3d_BSDF.cxx"
    "${OCCT_SRC_DIR}/Graphic3d/Graphic3d_PBRMaterial.cxx"
    "${OCCT_SRC_DIR}/Graphic3d/Graphic3d_MaterialAspect.cxx"
    "${OCCT_SRC_DIR}/Graphic3d/Graphic3d_TextureRoot.cxx"
    "${OCCT_SRC_DIR}/Graphic3d/Graphic3d_Texture2D.cxx"
    "${OCCT_SRC_DIR}/Graphic3d/Graphic3d_TextureSet.cxx"
    "${OCCT_SRC_DIR}/Graphic3d/Graphic3d_TextureParams.cxx"
    "${OCCT_SRC_DIR}/Graphic3d/Graphic3d_TextureMap.cxx"
    "${OCCT_SRC_DIR}/Image/Image_PixMap.cxx"
    "${OCCT_SRC_DIR}/Image/Image_AlienPixMap.cxx"
    "${OCCT_SRC_DIR}/Image/Image_DDSParser.cxx"
)

add_library(zencad_occt SHARED bridge.cpp zencad_occt.h ${OCCT_MIN_GRAPHIC3D_SRCS})
set_target_properties(zencad_occt PROPERTIES
    OUTPUT_NAME "zencad_occt"
    CXX_VISIBILITY_PRESET hidden
    VISIBILITY_INLINES_HIDDEN ON
)

target_include_directories(zencad_occt PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}"
    "${OCCT_INCLUDE_DIR}"
)

# STEP/IGES 双向读写 + B-Rep 参数体素/拉伸/倒角/布尔所需最小静态库集
set(OCCT_MIN_LIB_NAMES
    TKDESTEP
    TKDEIGES
    TKDE
    TKXSBase
    TKXCAF
    TKCAF
    TKLCAF
    TKCDF
    TKFillet
    TKMesh
    TKShHealing
    TKBO
    TKBool
    TKPrim
    TKTopAlgo
    TKGeomAlgo
    TKBRep
    TKGeomBase
    TKG3d
    TKG2d
    TKMath
    TKernel
)

set(OCCT_FOUND_LIBS "")
foreach(lib_name ${OCCT_MIN_LIB_NAMES})
    find_library(OCCT_LIB_${lib_name} NAMES ${lib_name} PATHS "${OCCT_LIB_DIR}" NO_DEFAULT_PATH)
    if(OCCT_LIB_${lib_name})
        list(APPEND OCCT_FOUND_LIBS "${OCCT_LIB_${lib_name}}")
    else()
        message(WARNING "未在 ${OCCT_LIB_DIR} 找到静态库: ${lib_name}")
    endif()
endforeach()

target_link_libraries(zencad_occt PRIVATE ${OCCT_FOUND_LIBS})

if(MSVC)
    target_compile_options(zencad_occt PRIVATE /utf-8 /O1 /Gy /Gw /EHsc)
    target_link_options(zencad_occt PRIVATE /OPT:REF /OPT:ICF /INCREMENTAL:NO)
    target_link_libraries(zencad_occt PRIVATE advapi32 user32 gdi32 ws2_32)
elseif(APPLE)
    target_compile_options(zencad_occt PRIVATE -Os -ffunction-sections -fdata-sections)
    target_link_options(zencad_occt PRIVATE -Wl,-dead_strip)
else()
    target_compile_options(zencad_occt PRIVATE -Os -ffunction-sections -fdata-sections)
    target_link_options(zencad_occt PRIVATE -Wl,--gc-sections -s)
endif()
