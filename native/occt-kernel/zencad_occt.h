#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#if defined(_WIN32)
  #if defined(ZENCAD_OCCT_EXPORTS)
    #define ZENCAD_API __declspec(dllexport)
  #else
    #define ZENCAD_API __declspec(dllimport)
  #endif
#else
  #define ZENCAD_API __attribute__((visibility("default")))
#endif

#define ZENCAD_OCCT_ABI_VERSION 1u

typedef struct OcctFaceInfo {
    uint32_t tri_start;
    uint32_t tri_count;
    float color[4];
    /* 0=Freeform, 1=Plane, 2=Cylinder, 3=Cone, 4=Sphere, 5=Torus */
    uint32_t surface_kind;
    double params[8];
    double area_mm2;
} OcctFaceInfo;

typedef struct OcctEdgeInfo {
    uint32_t point_start;
    uint32_t point_count;
    /* 0=Line, 1=Circle, 2=Curve */
    uint32_t kind;
    double params[7];
    double length_mm;
} OcctEdgeInfo;

typedef struct OcctPartView {
    const char* name;
    const float (*positions)[3];
    uint32_t vertex_count;
    const float (*normals)[3];
    const uint32_t* indices;
    uint32_t index_count;
    const OcctFaceInfo* faces;
    uint32_t face_count;
    const float (*edge_points)[3];
    uint32_t edge_point_count;
    const OcctEdgeInfo* edges;
    uint32_t edge_count;
    float default_color[4];
    float bounds_min[3];
    float bounds_max[3];
    double volume_mm3;
    double surface_area_mm2;
    double center_of_mass[3];
    uint8_t is_solid_volume;
} OcctPartView;

typedef struct OcctNodeView {
    const char* name;
    int32_t parent_index;
    int32_t part_index;
    float local_matrix[16];
} OcctNodeView;

typedef struct OcctSceneView {
    uint32_t abi_version;
    const OcctPartView* parts;
    uint32_t part_count;
    const OcctNodeView* nodes;
    uint32_t node_count;
} OcctSceneView;

/* ── 基础信息与 STEP / IGES / BREP 加载 ── */
ZENCAD_API const char* zencad_occt_version(void);
ZENCAD_API const char* zencad_occt_last_error(void);

ZENCAD_API int32_t zencad_occt_load_file(
    const char* path_utf8,
    double linear_deflection,
    double angular_deflection,
    void** out_scene_handle
);
ZENCAD_API int32_t zencad_occt_get_scene(const void* scene_handle, OcctSceneView* out_view);
ZENCAD_API void zencad_occt_free_scene(void* scene_handle);

/* ── B-Rep 实体建模、布尔、倒角与 STEPCAFControl_Writer 导出 ── */
ZENCAD_API void* zencad_occt_make_box(double width, double depth, double height);
ZENCAD_API void* zencad_occt_make_cylinder(double radius, double height);
ZENCAD_API void* zencad_occt_make_cone(double bottom_radius, double top_radius, double height);
ZENCAD_API void* zencad_occt_make_sphere(double radius);

/* 2D 闭合外环与可选多内孔沿 +Z 拉伸为真实带孔 B-Rep 实体 */
ZENCAD_API void* zencad_occt_make_extrude_2d(
    const double* outer_xy,
    uint32_t outer_count,
    const double* holes_xy,
    const uint32_t* hole_counts,
    uint32_t hole_num,
    double depth
);

/* 布尔运算: op = 0(Fuse/并), 1(Cut/差), 2(Common/交) */
ZENCAD_API void* zencad_occt_boolean(const void* target_shape, const void* tool_shape, int32_t op);

/* 全边倒斜角 / 倒圆角 */
ZENCAD_API void* zencad_occt_chamfer_all(const void* shape_handle, double distance);
ZENCAD_API void* zencad_occt_fillet_all(const void* shape_handle, double radius);

/* 对 B-Rep 形状施加平移(mm)与欧拉角旋转(deg, XYZ) */
ZENCAD_API void* zencad_occt_transform_shape(
    const void* shape_handle,
    double tx, double ty, double tz,
    double rx_deg, double ry_deg, double rz_deg
);

/* 将单个 B-Rep 实体三角化为 OcctSceneView 句柄（用 zencad_occt_free_scene 释放） */
ZENCAD_API int32_t zencad_occt_tessellate_shape(
    const void* shape_handle,
    const char* name_utf8,
    const float rgba[4],
    double linear_deflection,
    double angular_deflection,
    void** out_scene_handle
);

/* 使用 OCCT STEPCAFControl_Writer 导出多实体工业级 STEP AP214/AP203 文件 */
ZENCAD_API int32_t zencad_occt_export_step(
    const void* const* shapes,
    const char* const* names_utf8,
    const float (*colors)[4],
    uint32_t count,
    const char* path_utf8
);

ZENCAD_API void zencad_occt_free_shape(void* shape_handle);

#ifdef __cplusplus
}
#endif
