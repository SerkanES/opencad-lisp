//! Entity ⇄ DXF group-code conversion for `entget`, `entmake` and `entmod`.
//!
//! Common entity types are converted directly (fast, standard entity-list
//! layout, angles in radians). Every other entity type round-trips through the
//! codec's own DXF writer/reader, so no entity is reported as `UNKNOWN` and
//! `entmake` accepts any entity type the codec can read.

use std::io::Cursor;

use lisp_cad::bridge::DxfValue;
use ocs_plugin_api::host::codec::entities::{
    Arc as CadArc, Circle, Ellipse, Face3D, Insert, Line, LwPolyline, LwVertex, MText, Point, Ray, Solid,
    Spline, Text as CadText, XLine,
};
use ocs_plugin_api::host::codec::types::{Color, Vector2, Vector3};
use ocs_plugin_api::host::codec::{CadDocument, DxfReader, DxfWriter};
use ocs_plugin_api::host::EntityType;

type Rec = Vec<(i16, DxfValue)>;

fn p3(v: &Vector3) -> DxfValue {
    DxfValue::Point([v.x, v.y, v.z])
}
fn v3(p: [f64; 3]) -> Vector3 {
    Vector3::new(p[0], p[1], p[2])
}
fn is_unit_z(n: &Vector3) -> bool {
    n.x.abs() < 1e-12 && n.y.abs() < 1e-12 && (n.z - 1.0).abs() < 1e-12
}

/// DXF entity type name (group 0).
pub fn dxf_type_name(ent: &EntityType) -> String {
    match ent {
        EntityType::Point(_) => "POINT".into(),
        EntityType::Line(_) => "LINE".into(),
        EntityType::Circle(_) => "CIRCLE".into(),
        EntityType::Arc(_) => "ARC".into(),
        EntityType::Ellipse(_) => "ELLIPSE".into(),
        EntityType::Polyline(_) | EntityType::Polyline2D(_) | EntityType::Polyline3D(_) => "POLYLINE".into(),
        EntityType::LwPolyline(_) => "LWPOLYLINE".into(),
        EntityType::Text(_) => "TEXT".into(),
        EntityType::MText(_) => "MTEXT".into(),
        EntityType::Spline(_) => "SPLINE".into(),
        EntityType::Helix(_) => "HELIX".into(),
        EntityType::Hatch(_) => "HATCH".into(),
        EntityType::Solid(s) => if s.is_trace { "TRACE".into() } else { "SOLID".into() },
        EntityType::Face3D(_) => "3DFACE".into(),
        EntityType::Insert(_) => "INSERT".into(),
        EntityType::Ray(_) => "RAY".into(),
        EntityType::XLine(_) => "XLINE".into(),
        EntityType::Viewport(_) => "VIEWPORT".into(),
        EntityType::AttributeDefinition(_) => "ATTDEF".into(),
        EntityType::AttributeEntity(_) => "ATTRIB".into(),
        EntityType::Leader(_) => "LEADER".into(),
        EntityType::MultiLeader(_) => "MULTILEADER".into(),
        EntityType::MLine(_) => "MLINE".into(),
        EntityType::Mesh(_) => "MESH".into(),
        EntityType::RasterImage(_) => "IMAGE".into(),
        EntityType::Solid3D(_) => "3DSOLID".into(),
        EntityType::Region(_) => "REGION".into(),
        EntityType::Body(_) => "BODY".into(),
        EntityType::Table(_) => "ACAD_TABLE".into(),
        EntityType::Tolerance(_) => "TOLERANCE".into(),
        EntityType::Wipeout(_) => "WIPEOUT".into(),
        EntityType::Shape(_) => "SHAPE".into(),
        EntityType::Light(_) => "LIGHT".into(),
        EntityType::Dimension(_) => "DIMENSION".into(),
        _ => String::new(),
    }
}

fn common_head(ent: &EntityType, name: &str) -> Rec {
    let c = ent.common();
    let mut r: Rec = vec![
        (0, DxfValue::Str(name.to_string())),
        (5, DxfValue::Handle(c.handle.value())),
        (100, DxfValue::Str("AcDbEntity".into())),
        (8, DxfValue::Str(c.layer.clone())),
    ];
    if !c.linetype.is_empty() && !c.linetype.eq_ignore_ascii_case("ByLayer") {
        r.push((6, DxfValue::Str(c.linetype.clone())));
    }
    match c.color {
        Color::Index(i) => r.push((62, DxfValue::Int(i as i64))),
        Color::ByBlock => r.push((62, DxfValue::Int(0))),
        _ => {}
    }
    if (c.linetype_scale - 1.0).abs() > 1e-12 && c.linetype_scale > 0.0 {
        r.push((48, DxfValue::Real(c.linetype_scale)));
    }
    if c.invisible {
        r.push((60, DxfValue::Int(1)));
    }
    r
}

fn push_normal(r: &mut Rec, n: &Vector3) {
    if !is_unit_z(n) {
        r.push((210, p3(n)));
    }
}

/// Standard entity list for `entget`.
pub fn entity_to_dxf(ent: &EntityType) -> Rec {
    let name = dxf_type_name(ent);
    let mut r = if name.is_empty() { Rec::new() } else { common_head(ent, &name) };
    match ent {
        EntityType::Line(l) => {
            r.push((100, DxfValue::Str("AcDbLine".into())));
            r.push((10, p3(&l.start)));
            r.push((11, p3(&l.end)));
            if l.thickness != 0.0 {
                r.push((39, DxfValue::Real(l.thickness)));
            }
            push_normal(&mut r, &l.normal);
        }
        EntityType::Point(p) => {
            r.push((100, DxfValue::Str("AcDbPoint".into())));
            r.push((10, p3(&p.location)));
            if p.thickness != 0.0 {
                r.push((39, DxfValue::Real(p.thickness)));
            }
            push_normal(&mut r, &p.normal);
            if p.x_axis_angle != 0.0 {
                r.push((50, DxfValue::Real(p.x_axis_angle)));
            }
        }
        EntityType::Circle(c) => {
            r.push((100, DxfValue::Str("AcDbCircle".into())));
            r.push((10, p3(&c.center)));
            r.push((40, DxfValue::Real(c.radius)));
            if c.thickness != 0.0 {
                r.push((39, DxfValue::Real(c.thickness)));
            }
            push_normal(&mut r, &c.normal);
        }
        EntityType::Arc(a) => {
            r.push((100, DxfValue::Str("AcDbCircle".into())));
            r.push((10, p3(&a.center)));
            r.push((40, DxfValue::Real(a.radius)));
            if a.thickness != 0.0 {
                r.push((39, DxfValue::Real(a.thickness)));
            }
            push_normal(&mut r, &a.normal);
            r.push((100, DxfValue::Str("AcDbArc".into())));
            r.push((50, DxfValue::Real(a.start_angle)));
            r.push((51, DxfValue::Real(a.end_angle)));
        }
        EntityType::Ellipse(e) => {
            r.push((100, DxfValue::Str("AcDbEllipse".into())));
            r.push((10, p3(&e.center)));
            r.push((11, p3(&e.major_axis)));
            r.push((210, p3(&e.normal)));
            r.push((40, DxfValue::Real(e.minor_axis_ratio)));
            r.push((41, DxfValue::Real(e.start_parameter)));
            r.push((42, DxfValue::Real(e.end_parameter)));
        }
        EntityType::LwPolyline(p) => {
            r.push((100, DxfValue::Str("AcDbPolyline".into())));
            r.push((90, DxfValue::Int(p.vertices.len() as i64)));
            r.push((70, DxfValue::Int((p.is_closed as i64) | if p.plinegen { 128 } else { 0 })));
            r.push((43, DxfValue::Real(p.constant_width)));
            if p.elevation != 0.0 {
                r.push((38, DxfValue::Real(p.elevation)));
            }
            if p.thickness != 0.0 {
                r.push((39, DxfValue::Real(p.thickness)));
            }
            for v in &p.vertices {
                r.push((10, DxfValue::Point([v.location.x, v.location.y, 0.0])));
                if v.start_width != 0.0 || v.end_width != 0.0 {
                    r.push((40, DxfValue::Real(v.start_width)));
                    r.push((41, DxfValue::Real(v.end_width)));
                }
                r.push((42, DxfValue::Real(v.bulge)));
            }
            push_normal(&mut r, &p.normal);
        }
        EntityType::Polyline2D(p) => {
            r.push((100, DxfValue::Str("AcDb2dPolyline".into())));
            r.push((66, DxfValue::Int(1)));
            r.push((10, DxfValue::Point([0.0, 0.0, p.elevation])));
            r.push((70, DxfValue::Int(p.flags.bits() as i64)));
            if p.start_width != 0.0 || p.end_width != 0.0 {
                r.push((40, DxfValue::Real(p.start_width)));
                r.push((41, DxfValue::Real(p.end_width)));
            }
            push_normal(&mut r, &p.normal);
        }
        EntityType::Polyline(p) => {
            r.push((100, DxfValue::Str("AcDb3dPolyline".into())));
            r.push((66, DxfValue::Int(1)));
            r.push((10, DxfValue::Point([0.0, 0.0, 0.0])));
            r.push((70, DxfValue::Int((p.flags.bits() | 8) as i64)));
        }
        EntityType::Polyline3D(p) => {
            r.push((100, DxfValue::Str("AcDb3dPolyline".into())));
            r.push((66, DxfValue::Int(1)));
            r.push((10, DxfValue::Point([0.0, 0.0, 0.0])));
            r.push((70, DxfValue::Int(8 | p.flags.closed as i64)));
        }
        EntityType::Spline(s) => {
            r.push((100, DxfValue::Str("AcDbSpline".into())));
            if !is_unit_z(&s.normal) && (s.normal.x != 0.0 || s.normal.y != 0.0 || s.normal.z != 0.0) {
                r.push((210, p3(&s.normal)));
            }
            let f = &s.flags;
            let flags = (f.closed as i64) | (f.periodic as i64) << 1 | (f.rational as i64) << 2 | (f.planar as i64) << 3 | (f.linear as i64) << 4;
            r.push((70, DxfValue::Int(flags)));
            r.push((71, DxfValue::Int(s.degree as i64)));
            r.push((72, DxfValue::Int(s.knots.len() as i64)));
            r.push((73, DxfValue::Int(s.control_points.len() as i64)));
            r.push((74, DxfValue::Int(s.fit_points.len() as i64)));
            r.push((42, DxfValue::Real(s.knot_tolerance)));
            r.push((43, DxfValue::Real(s.control_tolerance)));
            if !s.fit_points.is_empty() {
                r.push((44, DxfValue::Real(s.fit_tolerance)));
            }
            for k in &s.knots {
                r.push((40, DxfValue::Real(*k)));
            }
            let rational = !s.weights.is_empty() && s.weights.iter().any(|w| (w - 1.0).abs() > 1e-15);
            if rational {
                for w in &s.weights {
                    r.push((41, DxfValue::Real(*w)));
                }
            }
            for p in &s.control_points {
                r.push((10, p3(p)));
            }
            for p in &s.fit_points {
                r.push((11, p3(p)));
            }
        }
        EntityType::Text(t) => {
            r.push((100, DxfValue::Str("AcDbText".into())));
            if t.thickness != 0.0 {
                r.push((39, DxfValue::Real(t.thickness)));
            }
            r.push((10, p3(&t.insertion_point)));
            r.push((40, DxfValue::Real(t.height)));
            r.push((1, DxfValue::Str(t.value.clone())));
            r.push((50, DxfValue::Real(t.rotation)));
            r.push((41, DxfValue::Real(t.width_factor)));
            r.push((51, DxfValue::Real(t.oblique_angle)));
            r.push((7, DxfValue::Str(t.style.clone())));
            r.push((71, DxfValue::Int(t.generation_flags as i64)));
            r.push((72, DxfValue::Int(t.horizontal_alignment as i64)));
            if let Some(a) = &t.alignment_point {
                r.push((11, p3(a)));
            }
            push_normal(&mut r, &t.normal);
            r.push((100, DxfValue::Str("AcDbText".into())));
            r.push((73, DxfValue::Int(t.vertical_alignment as i64)));
        }
        EntityType::MText(m) => {
            r.push((100, DxfValue::Str("AcDbMText".into())));
            r.push((10, p3(&m.insertion_point)));
            r.push((40, DxfValue::Real(m.height)));
            r.push((41, DxfValue::Real(m.rectangle_width)));
            r.push((71, DxfValue::Int(m.attachment_point as i64)));
            r.push((1, DxfValue::Str(m.value.clone())));
            r.push((7, DxfValue::Str(m.style.clone())));
            push_normal(&mut r, &m.normal);
            r.push((50, DxfValue::Real(m.rotation)));
            r.push((44, DxfValue::Real(m.line_spacing_factor)));
        }
        EntityType::Insert(i) => {
            if !i.attributes.is_empty() {
                r.push((66, DxfValue::Int(1)));
            }
            r.push((100, DxfValue::Str("AcDbBlockReference".into())));
            r.push((2, DxfValue::Str(i.block_name.clone())));
            r.push((10, p3(&i.insert_point)));
            r.push((41, DxfValue::Real(i.x_scale())));
            r.push((42, DxfValue::Real(i.y_scale())));
            r.push((43, DxfValue::Real(i.z_scale())));
            r.push((50, DxfValue::Real(i.rotation)));
            if i.column_count > 1 || i.row_count > 1 {
                r.push((70, DxfValue::Int(i.column_count as i64)));
                r.push((71, DxfValue::Int(i.row_count as i64)));
                r.push((44, DxfValue::Real(i.column_spacing)));
                r.push((45, DxfValue::Real(i.row_spacing)));
            }
            push_normal(&mut r, &i.normal);
        }
        EntityType::Solid(s) => {
            r.push((100, DxfValue::Str(if s.is_trace { "AcDbTrace".into() } else { "AcDbTrace".into() })));
            r.push((10, p3(&s.first_corner)));
            r.push((11, p3(&s.second_corner)));
            r.push((12, p3(&s.third_corner)));
            r.push((13, p3(&s.fourth_corner)));
            if s.thickness != 0.0 {
                r.push((39, DxfValue::Real(s.thickness)));
            }
            push_normal(&mut r, &s.normal);
        }
        EntityType::Face3D(f) => {
            r.push((100, DxfValue::Str("AcDbFace".into())));
            r.push((10, p3(&f.first_corner)));
            r.push((11, p3(&f.second_corner)));
            r.push((12, p3(&f.third_corner)));
            r.push((13, p3(&f.fourth_corner)));
            r.push((70, DxfValue::Int(f.invisible_edges.bits() as i64)));
        }
        EntityType::Ray(ray) => {
            r.push((100, DxfValue::Str("AcDbRay".into())));
            r.push((10, p3(&ray.base_point)));
            r.push((11, p3(&ray.direction)));
        }
        EntityType::XLine(x) => {
            r.push((100, DxfValue::Str("AcDbXline".into())));
            r.push((10, p3(&x.base_point)));
            r.push((11, p3(&x.direction)));
        }
        EntityType::Dimension(_) => return crate::rust_lisp::legacy_entity_to_dxf(ent),
        _ => {
            if let Some(rec) = via_dxf_writer(ent) {
                return rec;
            }
            if r.is_empty() {
                r = vec![
                    (0, DxfValue::Str("UNKNOWN".into())),
                    (5, DxfValue::Handle(ent.common().handle.value())),
                    (8, DxfValue::Str(ent.common().layer.clone())),
                ];
            }
        }
    }
    r
}

/// Records for curve geometry: like `entget`, but heavy POLYLINE entities carry
/// their vertices inline (10 = location, 42 = bulge) so they can be measured.
pub fn curve_records(ent: &EntityType) -> Rec {
    let mut r = entity_to_dxf(ent);
    match ent {
        EntityType::Polyline2D(p) => {
            r.retain(|(c, _)| *c != 10);
            for v in &p.vertices {
                r.push((10, DxfValue::Point([v.location.x, v.location.y, p.elevation])));
                r.push((42, DxfValue::Real(v.bulge)));
            }
        }
        EntityType::Polyline(p) => {
            r.retain(|(c, _)| *c != 10);
            for v in &p.vertices {
                r.push((10, p3(&v.location)));
            }
        }
        EntityType::Polyline3D(p) => {
            r.retain(|(c, _)| *c != 10);
            for v in &p.vertices {
                r.push((10, p3(&v.position)));
            }
        }
        _ => {}
    }
    r
}

// ───────────────────────── DXF text fallbacks ─────────────────────────

fn is_point_code(code: i16) -> bool {
    matches!(code, 10..=18 | 110..=112 | 210 | 1010..=1013)
}

fn y_code(code: i16) -> i16 {
    if code == 210 {
        220
    } else {
        code + 10
    }
}

fn typed_value(code: i16, raw: &str) -> Option<DxfValue> {
    let s = raw.trim();
    let real = || s.parse::<f64>().ok().map(DxfValue::Real);
    let int = || s.parse::<i64>().ok().map(DxfValue::Int);
    match code {
        0..=9 | 100..=104 | 300..=309 | 410..=419 | 430..=439 | 470..=479 | 999..=1009 => Some(DxfValue::Str(raw.to_string())),
        105 | 310..=319 | 390..=399 | 480..=481 => Some(DxfValue::Str(raw.to_string())),
        320..=369 => u64::from_str_radix(s, 16).ok().map(DxfValue::Handle),
        38..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => {
            let v = real()?;
            if (50..=58).contains(&code) {
                if let DxfValue::Real(d) = v {
                    return Some(DxfValue::Real(d.to_radians()));
                }
            }
            Some(v)
        }
        60..=99 | 160..=179 | 270..=289 | 370..=389 | 400..=409 | 420..=429 | 440..=459 | 1060..=1071 => int(),
        290..=299 => int(),
        _ => real().or_else(|| Some(DxfValue::Str(raw.to_string()))),
    }
}

/// Parses `0/TYPE ... ` group pairs of the first entity in the ENTITIES section.
fn parse_first_entity(text: &str) -> Option<Rec> {
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    let mut in_entities = false;
    while i + 1 < lines.len() {
        let code = lines[i].trim();
        let val = lines[i + 1].trim();
        if code == "2" && val == "ENTITIES" {
            in_entities = true;
            i += 2;
            break;
        }
        i += 2;
    }
    if !in_entities {
        return None;
    }
    let mut pairs: Vec<(i16, &str)> = Vec::new();
    let mut started = false;
    while i + 1 < lines.len() {
        let code: i16 = lines[i].trim().parse().ok()?;
        let val = lines[i + 1].trim_end_matches('\r');
        if code == 0 {
            if started || val.trim() == "ENDSEC" {
                break;
            }
            started = true;
        }
        pairs.push((code, val));
        i += 2;
    }
    let mut out = Rec::new();
    let mut k = 0;
    let mut skip_brace = false;
    while k < pairs.len() {
        let (code, val) = pairs[k];
        if code == 102 {
            skip_brace = val.trim().starts_with('{');
            k += 1;
            continue;
        }
        if skip_brace || code == 5 || code == 330 || code == 360 || code >= 1000 {
            k += 1;
            continue;
        }
        if is_point_code(code) {
            let x: f64 = val.trim().parse().unwrap_or(0.0);
            let mut y = 0.0;
            let mut z = 0.0;
            if k + 1 < pairs.len() && pairs[k + 1].0 == y_code(code) {
                y = pairs[k + 1].1.trim().parse().unwrap_or(0.0);
                k += 1;
                if k + 1 < pairs.len() && pairs[k + 1].0 == y_code(code) + 10 {
                    z = pairs[k + 1].1.trim().parse().unwrap_or(0.0);
                    k += 1;
                }
            }
            out.push((code, DxfValue::Point([x, y, z])));
        } else if let Some(v) = typed_value(code, val) {
            out.push((code, v));
        }
        k += 1;
    }
    Some(out)
}

fn via_dxf_writer(ent: &EntityType) -> Option<Rec> {
    let mut doc = CadDocument::new();
    doc.add_entity(ent.clone()).ok()?;
    let bytes = DxfWriter::new(&doc).write_to_vec().ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut rec = parse_first_entity(&text)?;
    // the real handle, right after the type
    rec.insert(1, (5, DxfValue::Handle(ent.common().handle.value())));
    Some(rec)
}

fn fmt_real(r: f64) -> String {
    let s = format!("{r:.17}");
    let s = s.trim_end_matches('0');
    if s.ends_with('.') {
        format!("{s}0")
    } else {
        s.to_string()
    }
}

fn via_dxf_reader(elist: &[(i16, DxfValue)]) -> Result<EntityType, String> {
    let mut t = String::from("  0\nSECTION\n  2\nENTITIES\n");
    for (code, val) in elist {
        let code = *code;
        if matches!(code, -3..=-1 | 5 | 330 | 360) {
            continue;
        }
        match val {
            DxfValue::Point(p) => {
                t.push_str(&format!("{code}\n{}\n{}\n{}\n", fmt_real(p[0]), y_code(code), fmt_real(p[1])));
                t.push_str(&format!("{}\n{}\n", y_code(code) + 10, fmt_real(p[2])));
            }
            DxfValue::Real(r) => {
                let v = if (50..=58).contains(&code) { r.to_degrees() } else { *r };
                t.push_str(&format!("{code}\n{}\n", fmt_real(v)));
            }
            DxfValue::Int(n) => t.push_str(&format!("{code}\n{n}\n")),
            DxfValue::Str(s) => t.push_str(&format!("{code}\n{s}\n")),
            DxfValue::Handle(h) => t.push_str(&format!("{code}\n{h:X}\n")),
            DxfValue::XData(_) => {}
        }
    }
    t.push_str("  0\nENDSEC\n  0\nEOF\n");
    let doc = DxfReader::from_reader(Cursor::new(t.into_bytes()))
        .and_then(|r| r.read())
        .map_err(|e| format!("entmake: {e}"))?;
    let ent = doc.entities().next().cloned();
    ent.ok_or_else(|| "entmake: the entity list was not understood".to_string())
}

// ───────────────────────────── entmake ─────────────────────────────

struct Fields<'a> {
    list: &'a [(i16, DxfValue)],
}

impl<'a> Fields<'a> {
    fn f(&self, code: i16) -> Option<f64> {
        self.list.iter().find(|(c, _)| *c == code).and_then(|(_, v)| match v {
            DxfValue::Real(r) => Some(*r),
            DxfValue::Int(n) => Some(*n as f64),
            _ => None,
        })
    }
    fn i(&self, code: i16) -> Option<i64> {
        self.list.iter().find(|(c, _)| *c == code).and_then(|(_, v)| match v {
            DxfValue::Int(n) => Some(*n),
            DxfValue::Real(r) => Some(*r as i64),
            _ => None,
        })
    }
    fn s(&self, code: i16) -> Option<String> {
        self.list.iter().find(|(c, _)| *c == code).and_then(|(_, v)| match v {
            DxfValue::Str(s) => Some(s.clone()),
            _ => None,
        })
    }
    fn p(&self, code: i16) -> Option<Vector3> {
        self.list.iter().find(|(c, _)| *c == code).and_then(|(_, v)| match v {
            DxfValue::Point(p) => Some(v3(*p)),
            _ => None,
        })
    }
    fn all_f(&self, code: i16) -> Vec<f64> {
        self.list.iter().filter(|(c, _)| *c == code).filter_map(|(_, v)| match v {
            DxfValue::Real(r) => Some(*r),
            DxfValue::Int(n) => Some(*n as f64),
            _ => None,
        }).collect()
    }
    fn all_p(&self, code: i16) -> Vec<Vector3> {
        self.list.iter().filter(|(c, _)| *c == code).filter_map(|(_, v)| match v {
            DxfValue::Point(p) => Some(v3(*p)),
            _ => None,
        }).collect()
    }
    fn normal(&self) -> Vector3 {
        self.p(210).unwrap_or(Vector3::new(0.0, 0.0, 1.0))
    }
}

fn color_from_aci(c: i64) -> Color {
    if c == 256 {
        Color::ByLayer
    } else if c == 0 {
        Color::ByBlock
    } else {
        Color::from_index(c.unsigned_abs().min(255) as i16)
    }
}

/// Builds an entity from an `entmake` list. Angles are radians.
pub fn dxf_to_entity(
    elist: &[(i16, DxfValue)],
    default_layer: &str,
    default_color: Option<Color>,
) -> Result<EntityType, String> {
    let f = Fields { list: elist };
    let etype = f.s(0).unwrap_or_default().to_ascii_uppercase();
    let zero = Vector3::new(0.0, 0.0, 0.0);
    let mut ent = match etype.as_str() {
        "LINE" => {
            let mut l = Line::from_coords(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
            l.start = f.p(10).unwrap_or(zero);
            l.end = f.p(11).unwrap_or(zero);
            l.thickness = f.f(39).unwrap_or(0.0);
            l.normal = f.normal();
            EntityType::Line(l)
        }
        "POINT" => {
            let p = f.p(10).unwrap_or(zero);
            let mut pt = Point::from_coords(p.x, p.y, p.z);
            pt.thickness = f.f(39).unwrap_or(0.0);
            pt.normal = f.normal();
            pt.x_axis_angle = f.f(50).unwrap_or(0.0);
            EntityType::Point(pt)
        }
        "CIRCLE" => {
            let c = f.p(10).unwrap_or(zero);
            let mut ci = Circle::from_coords(c.x, c.y, c.z, f.f(40).unwrap_or(1.0));
            ci.thickness = f.f(39).unwrap_or(0.0);
            ci.normal = f.normal();
            EntityType::Circle(ci)
        }
        "ARC" => {
            let mut a = CadArc::from_center_radius_angles(
                f.p(10).unwrap_or(zero),
                f.f(40).unwrap_or(1.0),
                f.f(50).unwrap_or(0.0),
                f.f(51).unwrap_or(std::f64::consts::PI),
            );
            a.thickness = f.f(39).unwrap_or(0.0);
            a.normal = f.normal();
            EntityType::Arc(a)
        }
        "ELLIPSE" => {
            let mut e = Ellipse::new();
            e.center = f.p(10).unwrap_or(zero);
            e.major_axis = f.p(11).unwrap_or(Vector3::new(1.0, 0.0, 0.0));
            e.minor_axis_ratio = f.f(40).unwrap_or(1.0);
            e.start_parameter = f.f(41).unwrap_or(0.0);
            e.end_parameter = f.f(42).unwrap_or(std::f64::consts::TAU);
            e.normal = f.normal();
            EntityType::Ellipse(e)
        }
        "LWPOLYLINE" => {
            let mut p = LwPolyline::new();
            let flags = f.i(70).unwrap_or(0);
            p.is_closed = flags & 1 != 0;
            p.plinegen = flags & 128 != 0;
            p.elevation = f.f(38).unwrap_or(0.0);
            p.thickness = f.f(39).unwrap_or(0.0);
            p.constant_width = f.f(43).unwrap_or(0.0);
            p.normal = f.normal();
            // per-vertex groups follow their 10 group: 40/41 widths, 42 bulge
            for (code, val) in elist {
                match (*code, val) {
                    (10, DxfValue::Point(pt)) => p.vertices.push(LwVertex::new(Vector2::new(pt[0], pt[1]))),
                    (40 | 41 | 42, v) => {
                        let x = match v {
                            DxfValue::Real(r) => *r,
                            DxfValue::Int(n) => *n as f64,
                            _ => continue,
                        };
                        if let Some(last) = p.vertices.last_mut() {
                            match code {
                                40 => last.start_width = x,
                                41 => last.end_width = x,
                                _ => last.bulge = x,
                            }
                        }
                    }
                    _ => {}
                }
            }
            EntityType::LwPolyline(p)
        }
        "SPLINE" => {
            let mut s = Spline::new();
            let flags = f.i(70).unwrap_or(8);
            s.flags.closed = flags & 1 != 0;
            s.flags.periodic = flags & 2 != 0;
            s.flags.rational = flags & 4 != 0;
            s.flags.planar = flags & 8 != 0;
            s.flags.linear = flags & 16 != 0;
            s.degree = f.i(71).unwrap_or(3) as i32;
            s.knots = f.all_f(40);
            s.weights = f.all_f(41);
            s.control_points = f.all_p(10);
            s.fit_points = f.all_p(11);
            if let Some(t) = f.p(12) {
                s.begin_tangent = t;
            }
            if let Some(t) = f.p(13) {
                s.end_tangent = t;
            }
            s.knot_tolerance = f.f(42).unwrap_or(1e-10);
            s.control_tolerance = f.f(43).unwrap_or(1e-10);
            s.fit_tolerance = f.f(44).unwrap_or(1e-10);
            s.normal = f.normal();
            if s.knots.is_empty() && s.control_points.len() > s.degree as usize {
                // clamped uniform knot vector
                let n = s.control_points.len();
                let p = s.degree as usize;
                let inner = n - p;
                for i in 0..=p {
                    let _ = i;
                    s.knots.push(0.0);
                }
                for i in 1..inner {
                    s.knots.push(i as f64 / inner as f64);
                }
                for _ in 0..=p {
                    s.knots.push(1.0);
                }
            }
            EntityType::Spline(s)
        }
        "TEXT" => {
            let ins = f.p(10).unwrap_or(zero);
            let mut t = CadText::with_value(f.s(1).unwrap_or_default(), ins)
                .with_height(f.f(40).unwrap_or(2.5))
                .with_rotation(f.f(50).unwrap_or(0.0));
            if let Some(w) = f.f(41) {
                t.width_factor = w;
            }
            if let Some(o) = f.f(51) {
                t.oblique_angle = o;
            }
            if let Some(st) = f.s(7) {
                t.style = st;
            }
            t.normal = f.normal();
            t.thickness = f.f(39).unwrap_or(0.0);
            if f.i(72).unwrap_or(0) != 0 || f.i(73).unwrap_or(0) != 0 {
                // non-default justification: let the codec map the alignment codes
                if let Ok(EntityType::Text(parsed)) = via_dxf_reader(elist) {
                    t = parsed;
                }
            }
            EntityType::Text(t)
        }
        "MTEXT" => {
            let mut m = MText::default();
            let mut value = String::new();
            for (code, v) in elist {
                if let (3, DxfValue::Str(s)) = (*code, v) {
                    value.push_str(s);
                }
            }
            value.push_str(&f.s(1).unwrap_or_default());
            m.value = value;
            m.insertion_point = f.p(10).unwrap_or(zero);
            m.height = f.f(40).unwrap_or(2.5);
            m.rectangle_width = f.f(41).unwrap_or(0.0);
            m.rotation = f.f(50).unwrap_or(0.0);
            if let Some(a) = f.i(71) {
                m.attachment_point = (a as i16).into();
            }
            if let Some(st) = f.s(7) {
                m.style = st;
            }
            if let Some(ls) = f.f(44) {
                m.line_spacing_factor = ls;
            }
            m.normal = f.normal();
            EntityType::MText(Box::new(m))
        }
        "INSERT" => {
            let mut i = Insert::new(f.s(2).unwrap_or_default(), f.p(10).unwrap_or(zero));
            i.set_x_scale(f.f(41).unwrap_or(1.0));
            i.set_y_scale(f.f(42).unwrap_or(1.0));
            i.set_z_scale(f.f(43).unwrap_or(1.0));
            i.rotation = f.f(50).unwrap_or(0.0);
            i.column_count = f.i(70).unwrap_or(1).max(1) as u16;
            i.row_count = f.i(71).unwrap_or(1).max(1) as u16;
            i.column_spacing = f.f(44).unwrap_or(0.0);
            i.row_spacing = f.f(45).unwrap_or(0.0);
            i.normal = f.normal();
            EntityType::Insert(i)
        }
        "SOLID" | "TRACE" => {
            let c0 = f.p(10).unwrap_or(zero);
            let c1 = f.p(11).unwrap_or(c0);
            let c2 = f.p(12).unwrap_or(c1);
            let c3 = f.p(13).unwrap_or(c2);
            let mut s = Solid::new(c0, c1, c2, c3);
            s.is_trace = etype == "TRACE";
            s.thickness = f.f(39).unwrap_or(0.0);
            s.normal = f.normal();
            EntityType::Solid(s)
        }
        "3DFACE" => {
            let c0 = f.p(10).unwrap_or(zero);
            let c1 = f.p(11).unwrap_or(c0);
            let c2 = f.p(12).unwrap_or(c1);
            let c3 = f.p(13).unwrap_or(c2);
            EntityType::Face3D(Face3D::new(c0, c1, c2, c3))
        }
        "RAY" => EntityType::Ray(Ray::new(f.p(10).unwrap_or(zero), f.p(11).unwrap_or(Vector3::new(1.0, 0.0, 0.0)))),
        "XLINE" => EntityType::XLine(XLine::new(f.p(10).unwrap_or(zero), f.p(11).unwrap_or(Vector3::new(1.0, 0.0, 0.0)))),
        "" => return Err("entmake: entity type (group 0) is missing".into()),
        _ => via_dxf_reader(elist)?,
    };
    let c = ent.common_mut();
    c.layer = f.s(8).unwrap_or_else(|| default_layer.to_string());
    if let Some(aci) = f.i(62) {
        c.color = color_from_aci(aci);
    } else if let Some(col) = default_color {
        c.color = col;
    }
    if let Some(lt) = f.s(6) {
        c.linetype = lt;
    }
    if let Some(s) = f.f(48) {
        c.linetype_scale = s;
    }
    if let Some(v) = f.i(60) {
        c.invisible = v != 0;
    }
    Ok(ent)
}

/// `entmod`: rebuilds the entity from a full entity list (one that names the
/// entity type) and keeps its identity; partial lists update the codes given.
pub fn rebuild_for_entmod(old: &EntityType, elist: &[(i16, DxfValue)]) -> Option<EntityType> {
    let f = Fields { list: elist };
    let ty = f.s(0)?;
    if !ty.eq_ignore_ascii_case(&dxf_type_name(old)) {
        return None;
    }
    // POLYLINE headers do not carry their vertices; keep those entities as they are.
    if matches!(old, EntityType::Polyline(_) | EntityType::Polyline2D(_) | EntityType::Polyline3D(_)) {
        return None;
    }
    let mut new = dxf_to_entity(elist, &old.common().layer, Some(old.common().color)).ok()?;
    if std::mem::discriminant(&new) != std::mem::discriminant(old) {
        return None;
    }
    let mut common = old.common().clone();
    let nc = new.common();
    common.layer = nc.layer.clone();
    common.color = nc.color.clone();
    common.linetype = nc.linetype.clone();
    common.linetype_scale = nc.linetype_scale;
    common.invisible = nc.invisible;
    *new.common_mut() = common;
    new.preserve_storage_data_from(old);
    Some(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(items: &[(i16, DxfValue)]) -> Rec {
        items.to_vec()
    }

    #[test]
    fn lwpolyline_bulge_belongs_to_its_vertex() {
        let r = rec(&[
            (0, DxfValue::Str("LWPOLYLINE".into())),
            (70, DxfValue::Int(1)),
            (10, DxfValue::Point([0.0, 0.0, 0.0])),
            (42, DxfValue::Real(0.0)),
            (10, DxfValue::Point([10.0, 0.0, 0.0])),
            (42, DxfValue::Real(1.0)),
            (10, DxfValue::Point([10.0, 10.0, 0.0])),
        ]);
        let EntityType::LwPolyline(p) = dxf_to_entity(&r, "0", None).unwrap() else { panic!() };
        assert_eq!(p.vertices[0].bulge, 0.0);
        assert_eq!(p.vertices[1].bulge, 1.0);
        assert_eq!(p.vertices[2].bulge, 0.0);
        assert!(p.is_closed);
    }

    #[test]
    fn ellipse_roundtrip() {
        let r = rec(&[
            (0, DxfValue::Str("ELLIPSE".into())),
            (10, DxfValue::Point([1.0, 2.0, 0.0])),
            (11, DxfValue::Point([20.0, 0.0, 0.0])),
            (40, DxfValue::Real(0.5)),
            (41, DxfValue::Real(0.0)),
            (42, DxfValue::Real(std::f64::consts::TAU)),
        ]);
        let e = dxf_to_entity(&r, "0", None).unwrap();
        let back = entity_to_dxf(&e);
        assert!(back.iter().any(|(c, v)| *c == 0 && matches!(v, DxfValue::Str(s) if s == "ELLIPSE")));
        assert!(back.iter().any(|(c, v)| *c == 40 && matches!(v, DxfValue::Real(x) if (*x - 0.5).abs() < 1e-12)));
        let c = lisp_cad::geom::Curve::from_records(&back).unwrap();
        assert!((c.area() - 200.0 * std::f64::consts::PI).abs() < 1e-8);
    }

    #[test]
    fn arc_angles_are_radians() {
        let r = rec(&[
            (0, DxfValue::Str("ARC".into())),
            (10, DxfValue::Point([0.0, 0.0, 0.0])),
            (40, DxfValue::Real(5.0)),
            (50, DxfValue::Real(0.0)),
            (51, DxfValue::Real(std::f64::consts::FRAC_PI_2)),
        ]);
        let e = dxf_to_entity(&r, "0", None).unwrap();
        let EntityType::Arc(a) = &e else { panic!() };
        assert!((a.end_angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        let back = entity_to_dxf(&e);
        assert!(back.iter().any(|(c, v)| *c == 51 && matches!(v, DxfValue::Real(x) if (*x - std::f64::consts::FRAC_PI_2).abs() < 1e-12)));
    }

    #[test]
    fn writer_and_reader_fallbacks_cover_other_entities() {
        // MLINE / HATCH etc. have no direct converter: they go through the codec.
        let r = rec(&[
            (0, DxfValue::Str("SHAPE".into())),
            (10, DxfValue::Point([1.0, 1.0, 0.0])),
            (40, DxfValue::Real(2.0)),
            (2, DxfValue::Str("BOX".into())),
        ]);
        match dxf_to_entity(&r, "0", None) {
            Ok(e) => {
                let back = entity_to_dxf(&e);
                assert!(back.iter().any(|(c, v)| *c == 0 && matches!(v, DxfValue::Str(s) if s == "SHAPE")), "{back:?}");
            }
            Err(e) => panic!("reader fallback failed: {e}"),
        }
        let spline = rec(&[
            (0, DxfValue::Str("SPLINE".into())),
            (71, DxfValue::Int(3)),
            (10, DxfValue::Point([0.0, 0.0, 0.0])),
            (10, DxfValue::Point([10.0, 10.0, 0.0])),
            (10, DxfValue::Point([20.0, -10.0, 0.0])),
            (10, DxfValue::Point([30.0, 0.0, 0.0])),
        ]);
        let e = dxf_to_entity(&spline, "0", None).unwrap();
        let back = entity_to_dxf(&e);
        let c = lisp_cad::geom::Curve::from_records(&back).unwrap();
        let end = c.end_point();
        assert!((end[0] - 30.0).abs() < 1e-9 && end[1].abs() < 1e-9);
    }
}
