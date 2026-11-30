//! LISP bindings for [`crate::geom`]: the `vlax-curve-*` family, geometric
//! object properties (`vlax-get-property`, `vla-get-*`), `BPOLY` and
//! `OC-BOUNDARY`.

use std::sync::{Arc, Mutex};

use lisp_core::{Env, LispError, Value};

use crate::bridge::{CadBridge, DxfValue, OverlayShape};
use crate::geom::{bulge_arc, find_boundary, Curve, P3};

fn handle_of(v: &Value) -> Result<u64, LispError> {
    match v {
        Value::Ename(h) | Value::VlaObject(h) => Ok(*h),
        other => Err(LispError::TypeError { expected: "curve ename or vla-object", actual: other.to_string() }),
    }
}

fn num(v: &Value) -> Result<f64, LispError> {
    match v {
        Value::Real(r) => Ok(*r),
        Value::Int(n) => Ok(*n as f64),
        other => Err(LispError::TypeError { expected: "number", actual: other.to_string() }),
    }
}

fn point_arg(v: &Value) -> Result<P3, LispError> {
    let items = v.to_vec().unwrap_or_default();
    if items.len() < 2 {
        return Err(LispError::TypeError { expected: "point list", actual: v.to_string() });
    }
    Ok([num(&items[0])?, num(&items[1])?, items.get(2).map(num).transpose()?.unwrap_or(0.0)])
}

pub fn pt_value(p: P3) -> Value {
    Value::from_slice(&[Value::Real(p[0]), Value::Real(p[1]), Value::Real(p[2])])
}

fn load_curve(bridge: &Arc<Mutex<dyn CadBridge>>, h: u64) -> Result<Curve, LispError> {
    let records = bridge.lock().unwrap().curve_records(h).map_err(LispError::Cad)?;
    Curve::from_records(&records)
        .ok_or_else(|| LispError::Cad(format!("entity <{h:X}> is not a curve")))
}

fn argc(args: &[Value], min: usize, max: usize, expected: &'static str) -> Result<(), LispError> {
    if args.len() < min || args.len() > max {
        Err(LispError::WrongArgCount { expected, actual: args.len() })
    } else {
        Ok(())
    }
}

fn on_curve_tol(c: &Curve) -> f64 {
    let s = c.start_point();
    let e = c.end_point();
    1e-6 * (1.0 + s.iter().chain(e.iter()).map(|v| v.abs()).fold(0.0, f64::max))
}

fn in_range(c: &Curve, g: f64) -> bool {
    let (a, b) = (c.start_param(), c.end_param());
    let eps = 1e-9 * (1.0 + a.abs().max(b.abs()).min(1e12));
    g >= a - eps && g <= b + eps
}

fn str_of(records: &[(i16, DxfValue)], code: i16) -> Option<String> {
    records.iter().find(|(c, _)| *c == code).and_then(|(_, v)| match v {
        DxfValue::Str(s) => Some(s.clone()),
        DxfValue::Handle(h) => Some(format!("{h:X}")),
        _ => None,
    })
}
fn real_of(records: &[(i16, DxfValue)], code: i16) -> Option<f64> {
    records.iter().find(|(c, _)| *c == code).and_then(|(_, v)| match v {
        DxfValue::Real(r) => Some(*r),
        DxfValue::Int(n) => Some(*n as f64),
        _ => None,
    })
}
fn int_of(records: &[(i16, DxfValue)], code: i16) -> Option<i64> {
    records.iter().find(|(c, _)| *c == code).and_then(|(_, v)| match v {
        DxfValue::Int(n) => Some(*n),
        DxfValue::Real(r) => Some(*r as i64),
        _ => None,
    })
}
fn pt_of(records: &[(i16, DxfValue)], code: i16) -> Option<P3> {
    records.iter().find(|(c, _)| *c == code).and_then(|(_, v)| match v {
        DxfValue::Point(p) => Some(*p),
        _ => None,
    })
}

/// ActiveX-style class name for a DXF entity type.
pub fn object_name(dxf_type: &str, records: &[(i16, DxfValue)]) -> String {
    let t = dxf_type.to_ascii_uppercase();
    let name = match t.as_str() {
        "LINE" => "AcDbLine",
        "ARC" => "AcDbArc",
        "CIRCLE" => "AcDbCircle",
        "ELLIPSE" => "AcDbEllipse",
        "LWPOLYLINE" => "AcDbPolyline",
        "POLYLINE" => {
            let flags = int_of(records, 70).unwrap_or(0);
            if flags & 8 != 0 {
                "AcDb3dPolyline"
            } else if flags & 16 != 0 {
                "AcDbPolygonMesh"
            } else if flags & 64 != 0 {
                "AcDbPolyFaceMesh"
            } else {
                "AcDb2dPolyline"
            }
        }
        "SPLINE" => "AcDbSpline",
        "POINT" => "AcDbPoint",
        "TEXT" => "AcDbText",
        "MTEXT" => "AcDbMText",
        "INSERT" => "AcDbBlockReference",
        "ATTRIB" => "AcDbAttribute",
        "ATTDEF" => "AcDbAttributeDefinition",
        "HATCH" => "AcDbHatch",
        "SOLID" => "AcDbSolid",
        "TRACE" => "AcDbTrace",
        "3DFACE" => "AcDbFace",
        "RAY" => "AcDbRay",
        "XLINE" => "AcDbXline",
        "DIMENSION" => "AcDbDimension",
        "LEADER" => "AcDbLeader",
        "MULTILEADER" | "MLEADER" => "AcDbMLeader",
        "MLINE" => "AcDbMline",
        "REGION" => "AcDbRegion",
        "3DSOLID" => "AcDb3dSolid",
        "BODY" => "AcDbBody",
        "VIEWPORT" => "AcDbViewport",
        "IMAGE" => "AcDbRasterImage",
        "WIPEOUT" => "AcDbWipeout",
        "TABLE" => "AcDbTable",
        "TOLERANCE" => "AcDbFcf",
        "SHAPE" => "AcDbShape",
        "MESH" => "AcDbSubDMesh",
        "HELIX" => "AcDbHelix",
        _ => return format!("AcDb{}", titlecase(&t)),
    };
    name.to_string()
}

fn titlecase(s: &str) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i == 0 {
            out.extend(ch.to_uppercase());
        } else {
            out.extend(ch.to_lowercase());
        }
    }
    out
}

fn flat_coords(points: &[P3], dims: usize) -> Value {
    let mut flat = Vec::with_capacity(points.len() * dims);
    for p in points {
        for &c in p.iter().take(dims) {
            flat.push(Value::Real(c));
        }
    }
    Value::from_slice(&flat)
}

/// Geometric / text / block properties computed from entity records.
/// Returns `None` when the property does not apply (the caller decides).
pub fn geometric_property(
    bridge: &Arc<Mutex<dyn CadBridge>>,
    h: u64,
    records: &[(i16, DxfValue)],
    prop: &str,
) -> Option<Value> {
    let etype = str_of(records, 0).unwrap_or_default().to_ascii_uppercase();
    let curve = || load_curve(bridge, h).ok();
    let real = |r: f64| Some(Value::Real(r));
    match prop {
        "OBJECTNAME" | "ENTITYNAME" => Some(Value::Str(object_name(&etype, records))),
        "AREA" => curve().map(|c| Value::Real(c.area())),
        "LENGTH" | "ARCLENGTH" => curve().map(|c| Value::Real(c.length())),
        "CIRCUMFERENCE" => curve().map(|c| Value::Real(c.length())),
        "CLOSED" => curve().map(|c| if c.closed { Value::T } else { Value::Nil }),
        "CENTER" => pt_of(records, 10).filter(|_| matches!(etype.as_str(), "ARC" | "CIRCLE" | "ELLIPSE")).map(pt_value),
        "RADIUS" => real_of(records, 40).filter(|_| matches!(etype.as_str(), "ARC" | "CIRCLE")).map(Value::Real),
        "DIAMETER" => real_of(records, 40).filter(|_| etype == "CIRCLE").map(|r| Value::Real(2.0 * r)),
        "STARTPOINT" => curve().map(|c| pt_value(c.start_point())),
        "ENDPOINT" => curve().map(|c| pt_value(c.end_point())),
        "STARTANGLE" => match etype.as_str() {
            "ARC" => real_of(records, 50).map(Value::Real),
            "ELLIPSE" => real_of(records, 41).map(Value::Real),
            _ => None,
        },
        "ENDANGLE" => match etype.as_str() {
            "ARC" => real_of(records, 51).map(Value::Real),
            "ELLIPSE" => real_of(records, 42).map(Value::Real),
            _ => None,
        },
        "TOTALANGLE" => curve().map(|c| Value::Real(c.end_param() - c.start_param())),
        "STARTPARAMETER" => curve().map(|c| Value::Real(c.start_param())),
        "ENDPARAMETER" => curve().map(|c| Value::Real(c.end_param())),
        "MAJORAXIS" => pt_of(records, 11).filter(|_| etype == "ELLIPSE").map(pt_value),
        "MINORAXIS" => {
            let m = pt_of(records, 11)?;
            let r = real_of(records, 40)?;
            let n = pt_of(records, 210).unwrap_or([0.0, 0.0, 1.0]);
            Some(pt_value([(n[1] * m[2] - n[2] * m[1]) * r, (n[2] * m[0] - n[0] * m[2]) * r, (n[0] * m[1] - n[1] * m[0]) * r]))
        }
        "MAJORRADIUS" => pt_of(records, 11).map(|m| Value::Real((m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt())),
        "MINORRADIUS" => {
            let m = pt_of(records, 11)?;
            let r = real_of(records, 40)?;
            Some(Value::Real((m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt() * r))
        }
        "RADIUSRATIO" => real_of(records, 40).filter(|_| etype == "ELLIPSE").map(Value::Real),
        "NORMAL" => Some(pt_value(pt_of(records, 210).unwrap_or([0.0, 0.0, 1.0]))),
        "ELEVATION" => real_of(records, 38).map(Value::Real),
        "THICKNESS" => real_of(records, 39).map(Value::Real).or_else(|| real(0.0)),
        "CONSTANTWIDTH" => real_of(records, 43).map(Value::Real),
        "DELTA" => {
            let a = pt_of(records, 10)?;
            let b = pt_of(records, 11)?;
            (etype == "LINE").then(|| pt_value([b[0] - a[0], b[1] - a[1], b[2] - a[2]]))
        }
        "ANGLE" => {
            let a = pt_of(records, 10)?;
            let b = pt_of(records, 11)?;
            (etype == "LINE").then(|| Value::Real((b[1] - a[1]).atan2(b[0] - a[0]).rem_euclid(std::f64::consts::TAU)))
        }
        "BASEPOINT" => pt_of(records, 10).filter(|_| matches!(etype.as_str(), "RAY" | "XLINE")).map(pt_value),
        "DIRECTIONVECTOR" | "SECONDPOINT" => pt_of(records, 11).filter(|_| matches!(etype.as_str(), "RAY" | "XLINE")).map(pt_value),
        "COORDINATES" => {
            let pts: Vec<P3> = match etype.as_str() {
                "LWPOLYLINE" | "POLYLINE" | "SPLINE" => {
                    let recs = bridge.lock().unwrap().curve_records(h).unwrap_or_else(|_| records.to_vec());
                    recs.iter().filter_map(|(c, v)| match (c, v) {
                        (10, DxfValue::Point(p)) => Some(*p),
                        _ => None,
                    }).collect()
                }
                _ => return None,
            };
            let three_d = etype != "LWPOLYLINE";
            Some(flat_coords(&pts, if three_d { 3 } else { 2 }))
        }
        "CONTROLPOINTS" => {
            let pts: Vec<P3> = records.iter().filter_map(|(c, v)| match (c, v) {
                (10, DxfValue::Point(p)) => Some(*p),
                _ => None,
            }).collect();
            (etype == "SPLINE").then(|| flat_coords(&pts, 3))
        }
        "FITPOINTS" => {
            let pts: Vec<P3> = records.iter().filter_map(|(c, v)| match (c, v) {
                (11, DxfValue::Point(p)) => Some(*p),
                _ => None,
            }).collect();
            (etype == "SPLINE").then(|| flat_coords(&pts, 3))
        }
        "NUMBEROFCONTROLPOINTS" => int_of(records, 73).map(Value::Int),
        "NUMBEROFFITPOINTS" => int_of(records, 74).map(Value::Int),
        "DEGREE" => int_of(records, 71).filter(|_| etype == "SPLINE").map(Value::Int),
        "TEXTSTRING" | "CONTENTS" => str_of(records, 1).map(Value::Str),
        "INSERTIONPOINT" | "POSITION" => pt_of(records, 10).map(pt_value),
        "TEXTALIGNMENTPOINT" => pt_of(records, 11).map(pt_value),
        "HEIGHT" => real_of(records, 40).map(Value::Real),
        "ROTATION" => real_of(records, 50).map(Value::Real),
        "STYLENAME" => str_of(records, 7).map(Value::Str).or_else(|| Some(Value::Str("Standard".into()))),
        "NAME" | "EFFECTIVENAME" => str_of(records, 2).map(Value::Str),
        "XSCALEFACTOR" | "XEFFECTIVESCALEFACTOR" => real_of(records, 41).map(Value::Real).or_else(|| real(1.0)),
        "YSCALEFACTOR" | "YEFFECTIVESCALEFACTOR" => real_of(records, 42).map(Value::Real).or_else(|| real(1.0)),
        "ZSCALEFACTOR" | "ZEFFECTIVESCALEFACTOR" => real_of(records, 43).map(Value::Real).or_else(|| real(1.0)),
        "LINETYPE" => Some(Value::Str(str_of(records, 6).unwrap_or_else(|| "ByLayer".into()))),
        "LINETYPESCALE" => Some(Value::Real(real_of(records, 48).unwrap_or(1.0))),
        "LINEWEIGHT" => Some(Value::Int(int_of(records, 370).unwrap_or(-1))),
        "PATTERNNAME" => str_of(records, 2).filter(|_| etype == "HATCH").map(Value::Str),
        "MEASUREMENT" => real_of(records, 42).filter(|_| etype.contains("DIMENSION")).map(Value::Real),
        _ => None,
    }
}

/// Visible-layer filter: entities on frozen or switched-off layers are skipped.
fn layer_visible(br: &dyn CadBridge, records: &[(i16, DxfValue)]) -> bool {
    let Some(layer) = str_of(records, 8) else { return true };
    match br.tbl_search("LAYER", &layer) {
        Some(lrec) => {
            let frozen = int_of(&lrec, 70).map(|f| f & 1 != 0).unwrap_or(false);
            let off = int_of(&lrec, 62).map(|c| c < 0).unwrap_or(false);
            !frozen && !off
        }
        None => true,
    }
}

fn boundary_curves(bridge: &Arc<Mutex<dyn CadBridge>>, ss: Option<u64>) -> Vec<Curve> {
    let mut br = bridge.lock().unwrap();
    let handles: Vec<u64> = match ss {
        Some(ss) => (0..br.ss_length(ss)).filter_map(|i| br.ss_name(ss, i)).collect(),
        None => br.boundary_candidates(),
    };
    let mut out = Vec::with_capacity(handles.len());
    for h in handles {
        if let Ok(recs) = br.curve_records(h) {
            if ss.is_none() && !layer_visible(&*br, &recs) {
                continue;
            }
            if let Some(c) = Curve::from_records(&recs) {
                out.push(c);
            }
        }
    }
    out
}

fn ring_value(ring: &[[f64; 3]]) -> Value {
    Value::from_slice(
        &ring
            .iter()
            .map(|v| Value::from_slice(&[Value::Real(v[0]), Value::Real(v[1]), Value::Real(v[2])]))
            .collect::<Vec<_>>(),
    )
}

fn ss_arg(args: &[Value], idx: usize) -> Result<Option<u64>, LispError> {
    match args.get(idx) {
        None | Some(Value::Nil) => Ok(None),
        Some(Value::PickSet(s)) => Ok(Some(*s)),
        Some(other) => Err(LispError::TypeError { expected: "selection set or nil", actual: other.to_string() }),
    }
}

/// RGBA for an ACI color number (1-7 standard colors); others: highlight blue.
fn aci_rgba(aci: Option<i64>) -> [f32; 4] {
    match aci.unwrap_or(-1) {
        1 => [1.0, 0.15, 0.15, 1.0],
        2 => [1.0, 1.0, 0.1, 1.0],
        3 => [0.1, 1.0, 0.1, 1.0],
        4 => [0.1, 1.0, 1.0, 1.0],
        5 => [0.2, 0.35, 1.0, 1.0],
        6 => [1.0, 0.2, 1.0, 1.0],
        7 | -1 | 0 => [1.0, 1.0, 1.0, 1.0],
        _ => [0.35, 0.6, 1.0, 1.0],
    }
}

/// Overlay shapes for a boundary ring of (x y bulge) vertices.
pub fn ring_shapes(ring: &[[f64; 3]]) -> Vec<OverlayShape> {
    let mut out = Vec::new();
    let n = ring.len();
    let mut run: Vec<[f64; 3]> = Vec::new();
    for i in 0..n {
        let p = [ring[i][0], ring[i][1], 0.0];
        let q = [ring[(i + 1) % n][0], ring[(i + 1) % n][1], 0.0];
        match bulge_arc(p, q, ring[i][2]) {
            None => {
                if run.is_empty() {
                    run.push(p);
                }
                run.push(q);
            }
            Some((c, r, a0, sweep)) => {
                if run.len() >= 2 {
                    out.push(OverlayShape::Polyline(std::mem::take(&mut run)));
                }
                run.clear();
                let (start, end) = if sweep >= 0.0 { (a0, a0 + sweep) } else { (a0 + sweep, a0) };
                out.push(OverlayShape::Arc { center: c, radius: r, start, end });
            }
        }
    }
    if run.len() >= 2 {
        out.push(OverlayShape::Polyline(run));
    }
    out
}

#[derive(Default)]
struct Overlay {
    highlight: Vec<(OverlayShape, [f32; 4])>,
    vectors: Vec<(OverlayShape, [f32; 4])>,
}

fn publish(bridge: &Arc<Mutex<dyn CadBridge>>, ov: &Overlay) {
    let mut all = ov.highlight.clone();
    all.extend(ov.vectors.iter().cloned());
    bridge.lock().unwrap().set_overlay(all);
}

pub fn register_geom_builtins(env: &mut Env, bridge: Arc<Mutex<dyn CadBridge>>) {
    macro_rules! curve_fn {
        ($name:expr, $min:expr, $max:expr, $exp:expr, |$c:ident, $args:ident| $body:expr) => {{
            let b = bridge.clone();
            env.def_subr($name, move |$args, _| {
                argc($args, $min, $max, $exp)?;
                let $c = load_curve(&b, handle_of(&$args[0])?)?;
                $body
            });
        }};
    }

    curve_fn!("VLAX-CURVE-GETSTARTPOINT", 1, 1, "1 (curve)", |c, _a| Ok(pt_value(c.start_point())));
    curve_fn!("VLAX-CURVE-GETENDPOINT", 1, 1, "1 (curve)", |c, _a| Ok(pt_value(c.end_point())));
    curve_fn!("VLAX-CURVE-GETSTARTPARAM", 1, 1, "1 (curve)", |c, _a| Ok(Value::Real(c.start_param())));
    curve_fn!("VLAX-CURVE-GETENDPARAM", 1, 1, "1 (curve)", |c, _a| Ok(Value::Real(c.end_param())));
    curve_fn!("VLAX-CURVE-ISCLOSED", 1, 1, "1 (curve)", |c, _a| Ok(if c.closed { Value::T } else { Value::Nil }));
    curve_fn!("VLAX-CURVE-ISPERIODIC", 1, 1, "1 (curve)", |c, _a| Ok(if c.periodic { Value::T } else { Value::Nil }));
    curve_fn!("VLAX-CURVE-ISPLANAR", 1, 1, "1 (curve)", |c, _a| Ok(if c.planar { Value::T } else { Value::Nil }));
    curve_fn!("VLAX-CURVE-GETAREA", 1, 1, "1 (curve)", |c, _a| Ok(Value::Real(c.area())));
    curve_fn!("VLAX-CURVE-GETPOINTATPARAM", 2, 2, "2 (curve param)", |c, a| {
        let g = num(&a[1])?;
        Ok(if in_range(&c, g) { pt_value(c.point_at_param(g)) } else { Value::Nil })
    });
    curve_fn!("VLAX-CURVE-GETFIRSTDERIV", 2, 2, "2 (curve param)", |c, a| {
        let g = num(&a[1])?;
        Ok(if in_range(&c, g) { pt_value(c.first_deriv(g)) } else { Value::Nil })
    });
    curve_fn!("VLAX-CURVE-GETSECONDDERIV", 2, 2, "2 (curve param)", |c, a| {
        let g = num(&a[1])?;
        Ok(if in_range(&c, g) { pt_value(c.second_deriv(g)) } else { Value::Nil })
    });
    curve_fn!("VLAX-CURVE-GETDISTATPARAM", 2, 2, "2 (curve param)", |c, a| {
        let g = num(&a[1])?;
        Ok(if in_range(&c, g) { Value::Real(c.dist_at_param(g)) } else { Value::Nil })
    });
    curve_fn!("VLAX-CURVE-GETPARAMATDIST", 2, 2, "2 (curve dist)", |c, a| {
        let d = num(&a[1])?;
        let len = c.length();
        Ok(if d < -1e-9 || (len.is_finite() && d > len * (1.0 + 1e-12) + 1e-9) { Value::Nil } else { Value::Real(c.param_at_dist(d)) })
    });
    curve_fn!("VLAX-CURVE-GETPOINTATDIST", 2, 2, "2 (curve dist)", |c, a| {
        let d = num(&a[1])?;
        let len = c.length();
        Ok(if d < -1e-9 || (len.is_finite() && d > len * (1.0 + 1e-12) + 1e-9) { Value::Nil } else { pt_value(c.point_at_dist(d)) })
    });
    curve_fn!("VLAX-CURVE-GETCLOSESTPOINTTO", 2, 3, "2 or 3 (curve point [extend])", |c, a| {
        let p = point_arg(&a[1])?;
        let extend = a.get(2).map(|v| !v.is_nil()).unwrap_or(false);
        Ok(pt_value(if extend { c.closest_extended(p) } else { c.closest(p).1 }))
    });
    curve_fn!("VLAX-CURVE-GETCLOSESTPOINTTOPROJECTION", 3, 4, "3 or 4 (curve point normal [extend])", |c, a| {
        let p = point_arg(&a[1])?;
        let n = point_arg(&a[2])?;
        // closest point measured perpendicular to the projection direction
        let nn = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-300);
        let n = [n[0] / nn, n[1] / nn, n[2] / nn];
        let mut best = c.start_point();
        let mut best_d = f64::MAX;
        for q in c.sample_points() {
            let w = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
            let along = w[0] * n[0] + w[1] * n[1] + w[2] * n[2];
            let perp = [w[0] - along * n[0], w[1] - along * n[1], w[2] - along * n[2]];
            let d = (perp[0] * perp[0] + perp[1] * perp[1] + perp[2] * perp[2]).sqrt();
            if d < best_d {
                best_d = d;
                best = q;
            }
        }
        Ok(pt_value(best))
    });
    curve_fn!("VLAX-CURVE-GETPARAMATPOINT", 2, 2, "2 (curve point)", |c, a| {
        let p = point_arg(&a[1])?;
        let (g, q) = c.closest(p);
        let d = ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) + (q[2] - p[2]).powi(2)).sqrt();
        Ok(if d <= on_curve_tol(&c) { Value::Real(g) } else { Value::Nil })
    });
    curve_fn!("VLAX-CURVE-GETDISTATPOINT", 2, 2, "2 (curve point)", |c, a| {
        let p = point_arg(&a[1])?;
        let (g, q) = c.closest(p);
        let d = ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) + (q[2] - p[2]).powi(2)).sqrt();
        Ok(if d <= on_curve_tol(&c) { Value::Real(c.dist_at_param(g)) } else { Value::Nil })
    });

    // (oc-boundary pt [ss]) -> (net-area (outer ring) (island ring) ...) or nil.
    // A ring is a list of (x y bulge) vertices, like LWPOLYLINE vertex data.
    let b = bridge.clone();
    env.def_subr("OC-BOUNDARY", move |args, _| {
        argc(args, 1, 2, "1 or 2 (point [selection-set])")?;
        let pt = point_arg(&args[0])?;
        let curves = boundary_curves(&b, ss_arg(args, 1)?);
        match find_boundary(&curves, pt) {
            Some(bd) => {
                let mut items = vec![Value::Real(bd.area)];
                items.extend(bd.rings.iter().map(|r| ring_value(r)));
                Ok(Value::from_slice(&items))
            }
            None => Ok(Value::Nil),
        }
    });

    // (oc-area-at pt [ss]) -> net area of the closed region around pt, or nil.
    let b = bridge.clone();
    env.def_subr("OC-AREA-AT", move |args, _| {
        argc(args, 1, 2, "1 or 2 (point [selection-set])")?;
        let pt = point_arg(&args[0])?;
        let curves = boundary_curves(&b, ss_arg(args, 1)?);
        Ok(find_boundary(&curves, pt).map(|bd| Value::Real(bd.area)).unwrap_or(Value::Nil))
    });

    // (bpoly pt [ss] [vector]) -> ename of a new closed LWPOLYLINE around pt
    // (islands are created as well), or nil when no closed area contains pt.
    let b = bridge.clone();
    env.def_subr("BPOLY", move |args, _| {
        argc(args, 1, 3, "1 to 3 (point [selection-set] [vector])")?;
        let pt = point_arg(&args[0])?;
        let curves = boundary_curves(&b, ss_arg(args, 1)?);
        let Some(bd) = find_boundary(&curves, pt) else { return Ok(Value::Nil) };
        let mut br = b.lock().unwrap();
        let mut first = None;
        for ring in &bd.rings {
            let mut rec = vec![
                (0i16, DxfValue::Str("LWPOLYLINE".into())),
                (100, DxfValue::Str("AcDbEntity".into())),
                (100, DxfValue::Str("AcDbPolyline".into())),
                (90, DxfValue::Int(ring.len() as i64)),
                (70, DxfValue::Int(1)),
            ];
            for v in ring {
                rec.push((10, DxfValue::Point([v[0], v[1], 0.0])));
                if v[2] != 0.0 {
                    rec.push((42, DxfValue::Real(v[2])));
                }
            }
            let h = br.ent_make(&rec).map_err(LispError::Cad)?;
            first.get_or_insert(h);
        }
        Ok(first.map(Value::Ename).unwrap_or(Value::Nil))
    });

    // ── temporary on-screen geometry ───────────────────────────────────────
    let overlay = Arc::new(Mutex::new(Overlay::default()));

    // (oc-highlight pt [aci]) -> (net-area perimeter) | nil ; (oc-highlight nil) clears.
    // Shows the boundary of the closed area around pt (outer and islands)
    // while the command waits for the next input.
    let (b, ov) = (bridge.clone(), overlay.clone());
    env.def_subr("OC-HIGHLIGHT", move |args, _| {
        argc(args, 1, 3, "1 to 3 (point|nil [aci] [selection-set])")?;
        let mut o = ov.lock().unwrap();
        o.highlight.clear();
        if args[0].is_nil() {
            publish(&b, &o);
            return Ok(Value::Nil);
        }
        let pt = point_arg(&args[0])?;
        let aci = match args.get(1) {
            Some(Value::Int(n)) => Some(*n),
            _ => None,
        };
        let color = if aci.is_some() { aci_rgba(aci) } else { [0.35, 0.6, 1.0, 1.0] };
        let curves = boundary_curves(&b, ss_arg(args, 2)?);
        let res = find_boundary(&curves, pt);
        if let Some(bd) = &res {
            for ring in &bd.rings {
                o.highlight.extend(ring_shapes(ring).into_iter().map(|s| (s, color)));
            }
        }
        publish(&b, &o);
        Ok(res.map(|bd| Value::from_slice(&[Value::Real(bd.area), Value::Real(bd.perimeter)])).unwrap_or(Value::Nil))
    });

    // (grdraw from to color [highlight])
    let (b, ov) = (bridge.clone(), overlay.clone());
    env.def_subr("GRDRAW", move |args, _| {
        argc(args, 3, 4, "3 or 4 (from to color [highlight])")?;
        let a = point_arg(&args[0])?;
        let c = point_arg(&args[1])?;
        let aci = match &args[2] { Value::Int(n) => Some(*n), _ => None };
        let mut o = ov.lock().unwrap();
        o.vectors.push((OverlayShape::Polyline(vec![a, c]), aci_rgba(aci)));
        publish(&b, &o);
        Ok(Value::Nil)
    });

    // (grvecs '(color from to [from to ...] color ...) [matrix])
    let (b, ov) = (bridge.clone(), overlay.clone());
    env.def_subr("GRVECS", move |args, _| {
        argc(args, 1, 2, "1 or 2 (vector-list [matrix])")?;
        let items = args[0].to_vec().unwrap_or_default();
        let mut o = ov.lock().unwrap();
        let mut color = aci_rgba(Some(7));
        let mut pending: Option<P3> = None;
        for it in items {
            match it {
                Value::Int(n) => color = aci_rgba(Some(n)),
                other => {
                    let p = point_arg(&other)?;
                    match pending.take() {
                        None => pending = Some(p),
                        Some(a) => o.vectors.push((OverlayShape::Polyline(vec![a, p]), color)),
                    }
                }
            }
        }
        publish(&b, &o);
        Ok(Value::Nil)
    });

    // (redraw [ename [mode]]) clears the temporary overlay.
    let (b, ov) = (bridge.clone(), overlay.clone());
    env.def_subr("REDRAW", move |args, _| {
        argc(args, 0, 2, "0 to 2 ([ename [mode]])")?;
        let mut o = ov.lock().unwrap();
        o.highlight.clear();
        o.vectors.clear();
        publish(&b, &o);
        Ok(Value::Nil)
    });

    // vla-get-<prop> / vla-put-<prop> shortcuts for the common properties.
    const PROPS: &[&str] = &[
        "AREA", "LENGTH", "ARCLENGTH", "CIRCUMFERENCE", "CLOSED", "CENTER", "RADIUS", "DIAMETER",
        "STARTPOINT", "ENDPOINT", "STARTANGLE", "ENDANGLE", "TOTALANGLE", "STARTPARAMETER",
        "ENDPARAMETER", "MAJORAXIS", "MINORAXIS", "MAJORRADIUS", "MINORRADIUS", "RADIUSRATIO",
        "NORMAL", "ELEVATION", "THICKNESS", "CONSTANTWIDTH", "DELTA", "ANGLE", "BASEPOINT",
        "DIRECTIONVECTOR", "COORDINATES", "CONTROLPOINTS", "FITPOINTS", "NUMBEROFCONTROLPOINTS",
        "NUMBEROFFITPOINTS", "DEGREE", "TEXTSTRING", "INSERTIONPOINT", "HEIGHT", "ROTATION",
        "STYLENAME", "NAME", "EFFECTIVENAME", "XSCALEFACTOR", "YSCALEFACTOR", "ZSCALEFACTOR",
        "LINETYPE", "LINETYPESCALE", "LINEWEIGHT", "LAYER", "COLOR", "HANDLE", "OBJECTNAME",
        "PATTERNNAME", "MEASUREMENT", "TEXTALIGNMENTPOINT", "CONTENTS", "POSITION",
    ];
    for prop in PROPS {
        let get_name: &'static str = Box::leak(format!("VLA-GET-{prop}").into_boxed_str());
        let p: &'static str = prop;
        env.def_subr(get_name, move |args, env_rc| {
            if args.len() != 1 {
                return Err(LispError::WrongArgCount { expected: "1 (object)", actual: args.len() });
            }
            let f = env_rc.borrow().get(&lisp_core::Symbol::new("VLAX-GET-PROPERTY"));
            match f {
                Some(f) => lisp_core::apply(&f, &[args[0].clone(), Value::Str(p.to_string())], env_rc),
                None => Ok(Value::Nil),
            }
        });
        let put_name: &'static str = Box::leak(format!("VLA-PUT-{prop}").into_boxed_str());
        env.def_subr(put_name, move |args, env_rc| {
            if args.len() != 2 {
                return Err(LispError::WrongArgCount { expected: "2 (object value)", actual: args.len() });
            }
            let f = env_rc.borrow().get(&lisp_core::Symbol::new("VLAX-PUT-PROPERTY"));
            match f {
                Some(f) => lisp_core::apply(&f, &[args[0].clone(), Value::Str(p.to_string()), args[1].clone()], env_rc),
                None => Ok(Value::Nil),
            }
        });
    }
}
