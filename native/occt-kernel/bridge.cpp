#define ZENCAD_OCCT_EXPORTS
#include "zencad_occt.h"

#include <algorithm>
#include <array>
#include <cctype>
#include <cmath>
#include <cstring>
#include <limits>
#include <memory>
#include <string>
#include <vector>

#include <BRepAdaptor_Curve.hxx>
#include <BRepAdaptor_Surface.hxx>
#include <BRepAlgoAPI_Common.hxx>
#include <BRepAlgoAPI_Cut.hxx>
#include <BRepAlgoAPI_Fuse.hxx>
#include <BRepBndLib.hxx>
#include <BRepBuilderAPI_MakeEdge.hxx>
#include <BRepBuilderAPI_MakeFace.hxx>
#include <BRepBuilderAPI_MakeWire.hxx>
#include <BRepBuilderAPI_Transform.hxx>
#include <BRepFilletAPI_MakeChamfer.hxx>
#include <BRepFilletAPI_MakeFillet.hxx>
#include <BRepGProp.hxx>
#include <BRepMesh_IncrementalMesh.hxx>
#include <BRepPrimAPI_MakeBox.hxx>
#include <BRepPrimAPI_MakeCone.hxx>
#include <BRepPrimAPI_MakeCylinder.hxx>
#include <BRepPrimAPI_MakePrism.hxx>
#include <BRepPrimAPI_MakeSphere.hxx>
#include <BRepTools.hxx>
#include <BRep_Builder.hxx>
#include <BRep_Tool.hxx>
#include <Bnd_Box.hxx>
#include <GProp_GProps.hxx>
#include <GeomAbs_CurveType.hxx>
#include <GeomAbs_SurfaceType.hxx>
#include <IGESCAFControl_Reader.hxx>
#include <Message.hxx>
#include <Poly_Polygon3D.hxx>
#include <Poly_PolygonOnTriangulation.hxx>
#include <Poly_Triangulation.hxx>
#include <Quantity_Color.hxx>
#include <Quantity_ColorRGBA.hxx>
#include <STEPCAFControl_Reader.hxx>
#include <STEPCAFControl_Writer.hxx>
#include <Standard_Version.hxx>
#include <TDataStd_Name.hxx>
#include <TDocStd_Document.hxx>
#include <TopExp.hxx>
#include <TopExp_Explorer.hxx>
#include <TopLoc_Location.hxx>
#include <TopTools_IndexedDataMapOfShapeListOfShape.hxx>
#include <TopoDS.hxx>
#include <TopoDS_Edge.hxx>
#include <TopoDS_Face.hxx>
#include <TopoDS_Shape.hxx>
#include <TopoDS_Wire.hxx>
#include <XCAFDoc_ColorTool.hxx>
#include <XCAFDoc_DocumentTool.hxx>
#include <XCAFDoc_ShapeTool.hxx>
#include <gp_Ax1.hxx>
#include <gp_Circ.hxx>
#include <gp_Cone.hxx>
#include <gp_Cylinder.hxx>
#include <gp_Pln.hxx>
#include <gp_Pnt.hxx>
#include <gp_Sphere.hxx>
#include <gp_Torus.hxx>
#include <gp_Trsf.hxx>
#include <gp_Vec.hxx>

namespace {

thread_local std::string g_last_error;

struct OwnedShape {
    TopoDS_Shape shape;
};

struct OwnedPart {
    std::string name;
    std::vector<std::array<float, 3>> positions;
    std::vector<std::array<float, 3>> normals;
    std::vector<uint32_t> indices;
    std::vector<OcctFaceInfo> faces;
    std::vector<std::array<float, 3>> edge_points;
    std::vector<OcctEdgeInfo> edges;
    float default_color[4] = {0.76f, 0.79f, 0.84f, 1.0f};
    float bounds_min[3] = {0, 0, 0};
    float bounds_max[3] = {0, 0, 0};
    double volume_mm3 = 0.0;
    double surface_area_mm2 = 0.0;
    double center_of_mass[3] = {0, 0, 0};
    uint8_t is_solid_volume = 0;
};

struct OwnedNode {
    std::string name;
    int32_t parent_index = -1;
    int32_t part_index = -1;
    float local_matrix[16] = {
        1, 0, 0, 0,
        0, 1, 0, 0,
        0, 0, 1, 0,
        0, 0, 0, 1
    };
};

struct OwnedScene {
    std::vector<OwnedPart> parts;
    std::vector<OwnedNode> nodes;
    std::vector<OcctPartView> part_views;
    std::vector<OcctNodeView> node_views;
};

static std::string label_to_utf8(const TDF_Label& lbl) {
    Handle(TDataStd_Name) attr;
    if (lbl.FindAttribute(TDataStd_Name::GetID(), attr)) {
        TCollection_ExtendedString ext = attr->Get();
        std::string utf8(ext.LengthOfCString(), '\0');
        char* ptr = utf8.data();
        ext.ToUTF8CString(ptr);
        return utf8;
    }
    return {};
}

static bool get_shape_rgba(
    const Handle(XCAFDoc_ColorTool)& color_tool,
    const TopoDS_Shape& shape,
    float out_rgba[4]
) {
    if (color_tool.IsNull()) return false;
    Quantity_ColorRGBA c;
    if (color_tool->GetColor(shape, XCAFDoc_ColorSurf, c) ||
        color_tool->GetColor(shape, XCAFDoc_ColorGen, c) ||
        color_tool->GetColor(shape, XCAFDoc_ColorCurv, c)) {
        const Quantity_Color rgb = c.GetRGB();
        out_rgba[0] = static_cast<float>(rgb.Red());
        out_rgba[1] = static_cast<float>(rgb.Green());
        out_rgba[2] = static_cast<float>(rgb.Blue());
        out_rgba[3] = static_cast<float>(c.Alpha());
        return true;
    }
    return false;
}

static OwnedPart tessellate_shape_impl(
    const TopoDS_Shape& shape,
    const std::string& name,
    const Handle(XCAFDoc_ColorTool)& color_tool,
    const float fallback_color[4],
    double unit_to_mm,
    double linear_deflection,
    double angular_deflection
) {
    OwnedPart part;
    part.name = name.empty() ? "Part" : name;
    std::memcpy(part.default_color, fallback_color, sizeof(float) * 4);
    get_shape_rgba(color_tool, shape, part.default_color);

    Bnd_Box bbox;
    BRepBndLib::Add(shape, bbox, Standard_False);
    double lin_defl = linear_deflection;
    if (!bbox.IsVoid()) {
        double xmin, ymin, zmin, xmax, ymax, zmax;
        bbox.Get(xmin, ymin, zmin, xmax, ymax, zmax);
        double dx = xmax - xmin, dy = ymax - ymin, dz = zmax - zmin;
        double diag = std::sqrt(dx * dx + dy * dy + dz * dz);
        if (diag > 1e-6) {
            lin_defl = std::max(diag * 0.0012, linear_deflection / std::max(unit_to_mm, 1e-6));
        }
        part.bounds_min[0] = static_cast<float>(xmin * unit_to_mm);
        part.bounds_min[1] = static_cast<float>(ymin * unit_to_mm);
        part.bounds_min[2] = static_cast<float>(zmin * unit_to_mm);
        part.bounds_max[0] = static_cast<float>(xmax * unit_to_mm);
        part.bounds_max[1] = static_cast<float>(ymax * unit_to_mm);
        part.bounds_max[2] = static_cast<float>(zmax * unit_to_mm);
    }

    BRepMesh_IncrementalMesh mesher(shape, lin_defl, Standard_False, angular_deflection, Standard_True);
    mesher.Perform();

    GProp_GProps sprops;
    BRepGProp::SurfaceProperties(shape, sprops);
    part.surface_area_mm2 = std::max(0.0, sprops.Mass() * unit_to_mm * unit_to_mm);

    GProp_GProps vprops;
    BRepGProp::VolumeProperties(shape, vprops);
    double raw_vol = vprops.Mass() * unit_to_mm * unit_to_mm * unit_to_mm;
    if (std::isfinite(raw_vol) && std::abs(raw_vol) > 1e-6) {
        part.volume_mm3 = std::abs(raw_vol);
        part.is_solid_volume = 1;
        gp_Pnt com = vprops.CentreOfMass();
        part.center_of_mass[0] = com.X() * unit_to_mm;
        part.center_of_mass[1] = com.Y() * unit_to_mm;
        part.center_of_mass[2] = com.Z() * unit_to_mm;
    }

    for (TopExp_Explorer exp(shape, TopAbs_FACE); exp.More(); exp.Next()) {
        const TopoDS_Face& face = TopoDS::Face(exp.Current());
        TopLoc_Location loc;
        Handle(Poly_Triangulation) tri = BRep_Tool::Triangulation(face, loc);
        if (tri.IsNull() || tri->NbTriangles() == 0) continue;

        const gp_Trsf trsf = loc.Transformation();
        const bool reversed = (face.Orientation() == TopAbs_REVERSED);
        const uint32_t base_v = static_cast<uint32_t>(part.positions.size());
        const uint32_t tri_start = static_cast<uint32_t>(part.indices.size() / 3);

        for (int i = 1; i <= tri->NbNodes(); ++i) {
            gp_Pnt p = tri->Node(i).Transformed(trsf);
            part.positions.push_back({
                static_cast<float>(p.X() * unit_to_mm),
                static_cast<float>(p.Y() * unit_to_mm),
                static_cast<float>(p.Z() * unit_to_mm)
            });
            part.normals.push_back({0.0f, 0.0f, 1.0f});
        }

        for (int i = 1; i <= tri->NbTriangles(); ++i) {
            int n1, n2, n3;
            tri->Triangle(i).Get(n1, n2, n3);
            if (reversed) std::swap(n2, n3);
            uint32_t i0 = base_v + static_cast<uint32_t>(n1 - 1);
            uint32_t i1 = base_v + static_cast<uint32_t>(n2 - 1);
            uint32_t i2 = base_v + static_cast<uint32_t>(n3 - 1);
            part.indices.push_back(i0);
            part.indices.push_back(i1);
            part.indices.push_back(i2);

            const auto& p0 = part.positions[i0];
            const auto& p1 = part.positions[i1];
            const auto& p2 = part.positions[i2];
            float ax = p1[0] - p0[0], ay = p1[1] - p0[1], az = p1[2] - p0[2];
            float bx = p2[0] - p0[0], by = p2[1] - p0[1], bz = p2[2] - p0[2];
            float nx = ay * bz - az * by;
            float ny = az * bx - ax * bz;
            float nz = ax * by - ay * bx;
            float l = std::sqrt(nx * nx + ny * ny + nz * nz);
            if (l > 1e-8f) {
                nx /= l; ny /= l; nz /= l;
                part.normals[i0] = {nx, ny, nz};
                part.normals[i1] = {nx, ny, nz};
                part.normals[i2] = {nx, ny, nz};
            }
        }

        OcctFaceInfo fi{};
        fi.tri_start = tri_start;
        fi.tri_count = static_cast<uint32_t>(part.indices.size() / 3) - tri_start;
        std::memcpy(fi.color, part.default_color, sizeof(float) * 4);
        get_shape_rgba(color_tool, face, fi.color);

        GProp_GProps fp;
        BRepGProp::SurfaceProperties(face, fp);
        fi.area_mm2 = std::max(0.0, fp.Mass() * unit_to_mm * unit_to_mm);

        BRepAdaptor_Surface surf(face, Standard_True);
        switch (surf.GetType()) {
            case GeomAbs_Plane: {
                gp_Pln pl = surf.Plane();
                gp_Pnt o = pl.Location();
                gp_Dir d = pl.Axis().Direction();
                if (reversed) d.Reverse();
                fi.surface_kind = 1;
                fi.params[0] = o.X() * unit_to_mm; fi.params[1] = o.Y() * unit_to_mm; fi.params[2] = o.Z() * unit_to_mm;
                fi.params[3] = d.X(); fi.params[4] = d.Y(); fi.params[5] = d.Z();
                break;
            }
            case GeomAbs_Cylinder: {
                gp_Cylinder cyl = surf.Cylinder();
                gp_Pnt o = cyl.Location();
                gp_Dir d = cyl.Axis().Direction();
                fi.surface_kind = 2;
                fi.params[0] = o.X() * unit_to_mm; fi.params[1] = o.Y() * unit_to_mm; fi.params[2] = o.Z() * unit_to_mm;
                fi.params[3] = d.X(); fi.params[4] = d.Y(); fi.params[5] = d.Z();
                fi.params[6] = cyl.Radius() * unit_to_mm;
                break;
            }
            case GeomAbs_Cone: {
                gp_Cone cone = surf.Cone();
                gp_Pnt o = cone.Apex();
                gp_Dir d = cone.Axis().Direction();
                fi.surface_kind = 3;
                fi.params[0] = o.X() * unit_to_mm; fi.params[1] = o.Y() * unit_to_mm; fi.params[2] = o.Z() * unit_to_mm;
                fi.params[3] = d.X(); fi.params[4] = d.Y(); fi.params[5] = d.Z();
                fi.params[6] = cone.SemiAngle();
                break;
            }
            case GeomAbs_Sphere: {
                gp_Sphere sph = surf.Sphere();
                gp_Pnt o = sph.Location();
                fi.surface_kind = 4;
                fi.params[0] = o.X() * unit_to_mm; fi.params[1] = o.Y() * unit_to_mm; fi.params[2] = o.Z() * unit_to_mm;
                fi.params[6] = sph.Radius() * unit_to_mm;
                break;
            }
            default:
                fi.surface_kind = 0;
                break;
        }
        part.faces.push_back(fi);
    }

    // 拓扑棱边提取
    for (TopExp_Explorer eexp(shape, TopAbs_EDGE); eexp.More(); eexp.Next()) {
        const TopoDS_Edge& edge = TopoDS::Edge(eexp.Current());
        if (BRep_Tool::Degenerated(edge)) continue;
        BRepAdaptor_Curve curve(edge);
        const double u0 = curve.FirstParameter();
        const double u1 = curve.LastParameter();
        if (!std::isfinite(u0) || !std::isfinite(u1) || std::abs(u1 - u0) < 1e-9) continue;

        OcctEdgeInfo ei{};
        ei.point_start = static_cast<uint32_t>(part.edge_points.size());
        int segs = 2;
        if (curve.GetType() == GeomAbs_Line) {
            ei.kind = 0;
            segs = 1;
        } else if (curve.GetType() == GeomAbs_Circle) {
            ei.kind = 1;
            gp_Circ c = curve.Circle();
            gp_Pnt ctr = c.Location();
            gp_Dir nrm = c.Axis().Direction();
            ei.params[0] = ctr.X() * unit_to_mm; ei.params[1] = ctr.Y() * unit_to_mm; ei.params[2] = ctr.Z() * unit_to_mm;
            ei.params[3] = nrm.X(); ei.params[4] = nrm.Y(); ei.params[5] = nrm.Z();
            ei.params[6] = c.Radius() * unit_to_mm;
            segs = 32;
        } else {
            ei.kind = 2;
            segs = 16;
        }

        double len = 0.0;
        gp_Pnt prev;
        for (int s = 0; s <= segs; ++s) {
            double u = u0 + (u1 - u0) * (static_cast<double>(s) / segs);
            gp_Pnt p = curve.Value(u);
            if (s > 0) len += p.Distance(prev) * unit_to_mm;
            prev = p;
            part.edge_points.push_back({
                static_cast<float>(p.X() * unit_to_mm),
                static_cast<float>(p.Y() * unit_to_mm),
                static_cast<float>(p.Z() * unit_to_mm)
            });
        }
        ei.point_count = static_cast<uint32_t>(part.edge_points.size()) - ei.point_start;
        ei.length_mm = len;
        if (ei.point_count >= 2) {
            part.edges.push_back(ei);
        }
    }

    return part;
}

static void rebuild_scene_views(OwnedScene& sc) {
    sc.part_views.clear();
    sc.part_views.reserve(sc.parts.size());
    for (const auto& p : sc.parts) {
        OcctPartView pv{};
        pv.name = p.name.c_str();
        pv.positions = p.positions.empty() ? nullptr : reinterpret_cast<const float(*)[3]>(p.positions.data());
        pv.vertex_count = static_cast<uint32_t>(p.positions.size());
        pv.normals = p.normals.empty() ? nullptr : reinterpret_cast<const float(*)[3]>(p.normals.data());
        pv.indices = p.indices.empty() ? nullptr : p.indices.data();
        pv.index_count = static_cast<uint32_t>(p.indices.size());
        pv.faces = p.faces.empty() ? nullptr : p.faces.data();
        pv.face_count = static_cast<uint32_t>(p.faces.size());
        pv.edge_points = p.edge_points.empty() ? nullptr : reinterpret_cast<const float(*)[3]>(p.edge_points.data());
        pv.edge_point_count = static_cast<uint32_t>(p.edge_points.size());
        pv.edges = p.edges.empty() ? nullptr : p.edges.data();
        pv.edge_count = static_cast<uint32_t>(p.edges.size());
        std::memcpy(pv.default_color, p.default_color, sizeof(float) * 4);
        std::memcpy(pv.bounds_min, p.bounds_min, sizeof(float) * 3);
        std::memcpy(pv.bounds_max, p.bounds_max, sizeof(float) * 3);
        pv.volume_mm3 = p.volume_mm3;
        pv.surface_area_mm2 = p.surface_area_mm2;
        std::memcpy(pv.center_of_mass, p.center_of_mass, sizeof(double) * 3);
        pv.is_solid_volume = p.is_solid_volume;
        sc.part_views.push_back(pv);
    }

    sc.node_views.clear();
    sc.node_views.reserve(sc.nodes.size());
    for (const auto& n : sc.nodes) {
        OcctNodeView nv{};
        nv.name = n.name.c_str();
        nv.parent_index = n.parent_index;
        nv.part_index = n.part_index;
        std::memcpy(nv.local_matrix, n.local_matrix, sizeof(float) * 16);
        sc.node_views.push_back(nv);
    }
}

static TopoDS_Wire build_polygon_wire_xy(const double* xy, uint32_t count) {
    BRepBuilderAPI_MakeWire mw;
    for (uint32_t i = 0; i < count; ++i) {
        uint32_t j = (i + 1) % count;
        gp_Pnt a(xy[i * 2], xy[i * 2 + 1], 0.0);
        gp_Pnt b(xy[j * 2], xy[j * 2 + 1], 0.0);
        if (a.Distance(b) > 1e-6) {
            mw.Add(BRepBuilderAPI_MakeEdge(a, b));
        }
    }
    return mw.Wire();
}

} // namespace

extern "C" {

ZENCAD_API const char* zencad_occt_version(void) {
    static const std::string v = std::string("OCCT ") + OCC_VERSION_COMPLETE;
    return v.c_str();
}

ZENCAD_API const char* zencad_occt_last_error(void) {
    return g_last_error.c_str();
}

ZENCAD_API int32_t zencad_occt_load_file(
    const char* path_utf8,
    double linear_deflection,
    double angular_deflection,
    void** out_scene_handle
) {
    if (!path_utf8 || !out_scene_handle) {
        g_last_error = "Invalid arguments";
        return -1;
    }
    try {
        std::string path(path_utf8);
        std::string lower = path;
        std::transform(lower.begin(), lower.end(), lower.begin(), [](unsigned char c) { return static_cast<char>(std::tolower(c)); });

        auto sc = std::make_unique<OwnedScene>();
        const float def_col[4] = {0.76f, 0.79f, 0.84f, 1.0f};

        if (lower.size() >= 5 && lower.substr(lower.size() - 5) == ".brep") {
            TopoDS_Shape shape;
            BRep_Builder builder;
            if (!BRepTools::Read(shape, path_utf8, builder)) {
                g_last_error = "BRepTools::Read failed";
                return -2;
            }
            sc->parts.push_back(tessellate_shape_impl(shape, "BREP", nullptr, def_col, 1.0, linear_deflection, angular_deflection));
        } else {
            Handle(TDocStd_Document) doc = new TDocStd_Document("MDTV-XCAF");
            bool ok = false;
            if (lower.find(".igs") != std::string::npos || lower.find(".iges") != std::string::npos) {
                IGESCAFControl_Reader reader;
                reader.SetColorMode(true);
                reader.SetNameMode(true);
                if (reader.ReadFile(path_utf8) == IFSelect_RetDone && reader.Transfer(doc)) {
                    ok = true;
                }
            } else {
                STEPCAFControl_Reader reader;
                reader.SetColorMode(true);
                reader.SetNameMode(true);
                if (reader.ReadFile(path_utf8) == IFSelect_RetDone && reader.Transfer(doc)) {
                    ok = true;
                }
            }
            if (!ok) {
                g_last_error = "OCCT STEP/IGES read failed";
                return -3;
            }
            Handle(XCAFDoc_ShapeTool) st = XCAFDoc_DocumentTool::ShapeTool(doc->Main());
            Handle(XCAFDoc_ColorTool) ct = XCAFDoc_DocumentTool::ColorTool(doc->Main());
            TDF_LabelSequence roots;
            st->GetFreeShapes(roots);
            for (int i = 1; i <= roots.Length(); ++i) {
                const TDF_Label lbl = roots.Value(i);
                TopoDS_Shape shp = st->GetShape(lbl);
                if (shp.IsNull()) continue;
                std::string name = label_to_utf8(lbl);
                if (name.empty()) name = "Part #" + std::to_string(i);
                sc->parts.push_back(tessellate_shape_impl(shp, name, ct, def_col, 1.0, linear_deflection, angular_deflection));
            }
        }

        rebuild_scene_views(*sc);
        *out_scene_handle = sc.release();
        return 0;
    } catch (const std::exception& e) {
        g_last_error = e.what();
        return -99;
    } catch (...) {
        g_last_error = "Unknown OCCT exception";
        return -100;
    }
}

ZENCAD_API int32_t zencad_occt_get_scene(const void* scene_handle, OcctSceneView* out_view) {
    if (!scene_handle || !out_view) return -1;
    const auto* sc = static_cast<const OwnedScene*>(scene_handle);
    out_view->abi_version = ZENCAD_OCCT_ABI_VERSION;
    out_view->parts = sc->part_views.empty() ? nullptr : sc->part_views.data();
    out_view->part_count = static_cast<uint32_t>(sc->part_views.size());
    out_view->nodes = sc->node_views.empty() ? nullptr : sc->node_views.data();
    out_view->node_count = static_cast<uint32_t>(sc->node_views.size());
    return 0;
}

ZENCAD_API void zencad_occt_free_scene(void* scene_handle) {
    delete static_cast<OwnedScene*>(scene_handle);
}

ZENCAD_API void* zencad_occt_make_box(double width, double depth, double height) {
    try {
        gp_Pnt p(-width * 0.5, -depth * 0.5, 0.0);
        TopoDS_Shape s = BRepPrimAPI_MakeBox(p, width, depth, height).Shape();
        return new OwnedShape{s};
    } catch (...) {
        g_last_error = "make_box failed";
        return nullptr;
    }
}

ZENCAD_API void* zencad_occt_make_cylinder(double radius, double height) {
    try {
        TopoDS_Shape s = BRepPrimAPI_MakeCylinder(radius, height).Shape();
        return new OwnedShape{s};
    } catch (...) {
        g_last_error = "make_cylinder failed";
        return nullptr;
    }
}

ZENCAD_API void* zencad_occt_make_cone(double bottom_radius, double top_radius, double height) {
    try {
        TopoDS_Shape s = BRepPrimAPI_MakeCone(bottom_radius, top_radius, height).Shape();
        return new OwnedShape{s};
    } catch (...) {
        g_last_error = "make_cone failed";
        return nullptr;
    }
}

ZENCAD_API void* zencad_occt_make_sphere(double radius) {
    try {
        TopoDS_Shape s = BRepPrimAPI_MakeSphere(gp_Pnt(0, 0, radius), radius).Shape();
        return new OwnedShape{s};
    } catch (...) {
        g_last_error = "make_sphere failed";
        return nullptr;
    }
}

ZENCAD_API void* zencad_occt_make_extrude_2d(
    const double* outer_xy,
    uint32_t outer_count,
    const double* holes_xy,
    const uint32_t* hole_counts,
    uint32_t hole_num,
    double depth
) {
    if (!outer_xy || outer_count < 3 || depth <= 1e-6) return nullptr;
    try {
        TopoDS_Wire outer_w = build_polygon_wire_xy(outer_xy, outer_count);
        BRepBuilderAPI_MakeFace mf(outer_w, Standard_True);
        if (holes_xy && hole_counts && hole_num > 0) {
            uint32_t offset = 0;
            for (uint32_t h = 0; h < hole_num; ++h) {
                uint32_t hc = hole_counts[h];
                if (hc >= 3) {
                    TopoDS_Wire hw = build_polygon_wire_xy(holes_xy + offset * 2, hc);
                    hw.Reverse();
                    mf.Add(hw);
                }
                offset += hc;
            }
        }
        TopoDS_Shape solid = BRepPrimAPI_MakePrism(mf.Face(), gp_Vec(0.0, 0.0, depth)).Shape();
        return new OwnedShape{solid};
    } catch (...) {
        g_last_error = "make_extrude_2d failed";
        return nullptr;
    }
}

ZENCAD_API void* zencad_occt_boolean(const void* target_shape, const void* tool_shape, int32_t op) {
    if (!target_shape || !tool_shape) return nullptr;
    try {
        const auto& a = static_cast<const OwnedShape*>(target_shape)->shape;
        const auto& b = static_cast<const OwnedShape*>(tool_shape)->shape;
        TopoDS_Shape res;
        if (op == 0) {
            res = BRepAlgoAPI_Fuse(a, b).Shape();
        } else if (op == 1) {
            res = BRepAlgoAPI_Cut(a, b).Shape();
        } else {
            res = BRepAlgoAPI_Common(a, b).Shape();
        }
        return new OwnedShape{res};
    } catch (...) {
        g_last_error = "boolean op failed";
        return nullptr;
    }
}

ZENCAD_API void* zencad_occt_chamfer_all(const void* shape_handle, double distance) {
    if (!shape_handle || distance <= 1e-6) return nullptr;
    try {
        const auto& shp = static_cast<const OwnedShape*>(shape_handle)->shape;
        BRepFilletAPI_MakeChamfer ch(shp);
        for (TopExp_Explorer ex(shp, TopAbs_EDGE); ex.More(); ex.Next()) {
            ch.Add(distance, TopoDS::Edge(ex.Current()));
        }
        ch.Build();
        if (!ch.IsDone()) return nullptr;
        return new OwnedShape{ch.Shape()};
    } catch (...) {
        g_last_error = "chamfer failed";
        return nullptr;
    }
}

ZENCAD_API void* zencad_occt_fillet_all(const void* shape_handle, double radius) {
    if (!shape_handle || radius <= 1e-6) return nullptr;
    try {
        const auto& shp = static_cast<const OwnedShape*>(shape_handle)->shape;
        BRepFilletAPI_MakeFillet fl(shp);
        for (TopExp_Explorer ex(shp, TopAbs_EDGE); ex.More(); ex.Next()) {
            fl.Add(radius, TopoDS::Edge(ex.Current()));
        }
        fl.Build();
        if (!fl.IsDone()) return nullptr;
        return new OwnedShape{fl.Shape()};
    } catch (...) {
        g_last_error = "fillet failed";
        return nullptr;
    }
}

ZENCAD_API void* zencad_occt_transform_shape(
    const void* shape_handle,
    double tx, double ty, double tz,
    double rx_deg, double ry_deg, double rz_deg
) {
    if (!shape_handle) return nullptr;
    try {
        const double d2r = 3.14159265358979323846 / 180.0;
        gp_Trsf rx, ry, rz, tr;
        rx.SetRotation(gp_Ax1(gp_Pnt(0, 0, 0), gp_Dir(1, 0, 0)), rx_deg * d2r);
        ry.SetRotation(gp_Ax1(gp_Pnt(0, 0, 0), gp_Dir(0, 1, 0)), ry_deg * d2r);
        rz.SetRotation(gp_Ax1(gp_Pnt(0, 0, 0), gp_Dir(0, 0, 1)), rz_deg * d2r);
        tr.SetTranslation(gp_Vec(tx, ty, tz));
        gp_Trsf total = tr * rz * ry * rx;
        const auto& shp = static_cast<const OwnedShape*>(shape_handle)->shape;
        TopoDS_Shape out = BRepBuilderAPI_Transform(shp, total, Standard_True).Shape();
        return new OwnedShape{out};
    } catch (...) {
        g_last_error = "transform failed";
        return nullptr;
    }
}

ZENCAD_API int32_t zencad_occt_tessellate_shape(
    const void* shape_handle,
    const char* name_utf8,
    const float rgba[4],
    double linear_deflection,
    double angular_deflection,
    void** out_scene_handle
) {
    if (!shape_handle || !out_scene_handle) return -1;
    try {
        const auto& shp = static_cast<const OwnedShape*>(shape_handle)->shape;
        float col[4] = {0.76f, 0.79f, 0.84f, 1.0f};
        if (rgba) std::memcpy(col, rgba, sizeof(float) * 4);
        auto sc = std::make_unique<OwnedScene>();
        sc->parts.push_back(tessellate_shape_impl(
            shp, name_utf8 ? name_utf8 : "Solid", nullptr, col, 1.0, linear_deflection, angular_deflection
        ));
        rebuild_scene_views(*sc);
        *out_scene_handle = sc.release();
        return 0;
    } catch (...) {
        g_last_error = "tessellate_shape failed";
        return -2;
    }
}

ZENCAD_API int32_t zencad_occt_export_step(
    const void* const* shapes,
    const char* const* names_utf8,
    const float (*colors)[4],
    uint32_t count,
    const char* path_utf8
) {
    if (!shapes || count == 0 || !path_utf8) return -1;
    try {
        Handle(TDocStd_Document) doc = new TDocStd_Document("MDTV-XCAF");
        Handle(XCAFDoc_ShapeTool) st = XCAFDoc_DocumentTool::ShapeTool(doc->Main());
        Handle(XCAFDoc_ColorTool) ct = XCAFDoc_DocumentTool::ColorTool(doc->Main());

        for (uint32_t i = 0; i < count; ++i) {
            if (!shapes[i]) continue;
            const auto& shp = static_cast<const OwnedShape*>(shapes[i])->shape;
            TDF_Label lbl = st->AddShape(shp, Standard_False);
            if (names_utf8 && names_utf8[i]) {
                TDataStd_Name::Set(lbl, TCollection_ExtendedString(names_utf8[i], Standard_True));
            }
            if (colors) {
                Quantity_Color qc(colors[i][0], colors[i][1], colors[i][2], Quantity_TOC_RGB);
                ct->SetColor(lbl, qc, XCAFDoc_ColorSurf);
            }
        }

        STEPCAFControl_Writer writer;
        writer.SetColorMode(true);
        writer.SetNameMode(true);
        if (!writer.Transfer(doc, STEPControl_AsIs)) {
            g_last_error = "STEPCAFControl_Writer::Transfer failed";
            return -2;
        }
        if (writer.Write(path_utf8) != IFSelect_RetDone) {
            g_last_error = "STEPCAFControl_Writer::Write failed";
            return -3;
        }
        return 0;
    } catch (...) {
        g_last_error = "export_step exception";
        return -99;
    }
}

ZENCAD_API void zencad_occt_free_shape(void* shape_handle) {
    delete static_cast<OwnedShape*>(shape_handle);
}

} // extern "C"
