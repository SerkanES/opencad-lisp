//! Exact curve geometry for OpenCAD LISP.
//!
//! * [`Curve`] is built from an entity's DXF group codes (LINE, ARC, CIRCLE,
//!   ELLIPSE, LWPOLYLINE, POLYLINE, SPLINE, RAY, XLINE) and answers every
//!   `vlax-curve-*` query: points, derivatives, parameters, distances, closest
//!   points, length and area. Lines, arcs and ellipses are evaluated in closed
//!   form; splines are evaluated as rational B-splines (NURBS).
//! * [`find_boundary`] is the planar boundary search behind `BPOLY` and
//!   `OC-BOUNDARY`: given curves and a pick point it returns the smallest closed
//!   region around the point, the islands inside it and the exact net area,
//!   the way a hatch finds its boundary.
//!
//! Parameters follow the usual conventions: LINE = distance from the start,
//! ARC/CIRCLE = angle, ELLIPSE = parametric angle, polylines = vertex index
//! (+ fraction), SPLINE = knot value, RAY/XLINE = distance along the direction.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use crate::bridge::DxfValue;

pub type P3 = [f64; 3];

// ───────────────────────────── vector helpers ─────────────────────────────

#[inline]
fn add(a: P3, b: P3) -> P3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline]
fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
fn mul(a: P3, s: f64) -> P3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
#[inline]
fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
fn cross3(a: P3, b: P3) -> P3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
#[inline]
fn norm(a: P3) -> f64 {
    dot(a, a).sqrt()
}
#[inline]
fn unit(a: P3) -> P3 {
    let n = norm(a);
    if n > 0.0 {
        mul(a, 1.0 / n)
    } else {
        a
    }
}
#[inline]
fn dist(a: P3, b: P3) -> f64 {
    norm(sub(a, b))
}
/// z-component of the 2D cross product (XY projection).
#[inline]
fn cross_z(a: P3, b: P3) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

/// Arbitrary-axis algorithm: OCS x/y axes for an extrusion direction.
pub fn ocs_axes(n: P3) -> (P3, P3, P3) {
    let n = unit(n);
    let ax = if n[0].abs() < 1.0 / 64.0 && n[1].abs() < 1.0 / 64.0 {
        unit(cross3([0.0, 1.0, 0.0], n))
    } else {
        unit(cross3([0.0, 0.0, 1.0], n))
    };
    let ay = unit(cross3(n, ax));
    (ax, ay, n)
}

fn ocs_to_wcs(p: P3, n: P3) -> P3 {
    if (n[2] - 1.0).abs() < 1e-12 && n[0].abs() < 1e-12 && n[1].abs() < 1e-12 {
        return p;
    }
    let (ax, ay, az) = ocs_axes(n);
    add(add(mul(ax, p[0]), mul(ay, p[1])), mul(az, p[2]))
}

// 8-point Gauss–Legendre nodes/weights on [-1, 1].
const GL_X: [f64; 8] = [
    -0.960_289_856_497_536_2,
    -0.796_666_477_413_626_7,
    -0.525_532_409_916_329_0,
    -0.183_434_642_495_649_8,
    0.183_434_642_495_649_8,
    0.525_532_409_916_329_0,
    0.796_666_477_413_626_7,
    0.960_289_856_497_536_2,
];
const GL_W: [f64; 8] = [
    0.101_228_536_290_376_3,
    0.222_381_034_453_374_5,
    0.313_706_645_877_887_3,
    0.362_683_783_378_362_0,
    0.362_683_783_378_362_0,
    0.313_706_645_877_887_3,
    0.222_381_034_453_374_5,
    0.101_228_536_290_376_3,
];

/// ∫ f over [a, b] with composite 8-point Gauss–Legendre on `pieces` pieces.
fn integrate(a: f64, b: f64, pieces: usize, f: impl Fn(f64) -> f64) -> f64 {
    if (b - a).abs() < 1e-300 {
        return 0.0;
    }
    let h = (b - a) / pieces as f64;
    let mut sum = 0.0;
    for k in 0..pieces {
        let lo = a + h * k as f64;
        let mid = lo + h * 0.5;
        for i in 0..8 {
            sum += GL_W[i] * f(mid + 0.5 * h * GL_X[i]);
        }
    }
    sum * h * 0.5
}

// ─────────────────────────────── segments ────────────────────────────────

/// One smooth piece of a curve, parameterised by a local `u` in `[0, 1]`.
#[derive(Debug, Clone)]
pub enum Seg {
    Line { a: P3, b: P3 },
    /// P(t) = c + U cos t + V sin t for t in [t0, t1] (circle when |U| = |V|, U ⊥ V).
    Conic { c: P3, u: P3, v: P3, t0: f64, t1: f64 },
    /// Rational B-spline evaluated over [k0, k1].
    Nurbs { degree: usize, knots: Vec<f64>, ctrl: Vec<P3>, weights: Vec<f64>, k0: f64, k1: f64 },
    /// base + t·dir (dir unit length); `ray` limits t to t ≥ 0. Local u == t.
    Infinite { base: P3, dir: P3, ray: bool },
}

impl Seg {
    pub fn is_infinite(&self) -> bool {
        matches!(self, Seg::Infinite { .. })
    }

    /// Circle data (center, radius, +1 for counter-clockwise in XY) for circular conics.
    pub fn as_circle(&self) -> Option<(P3, f64, f64)> {
        if let Seg::Conic { c, u, v, .. } = self {
            let (ru, rv) = (norm(*u), norm(*v));
            if ru > 0.0 && (ru - rv).abs() <= 1e-9 * ru && dot(*u, *v).abs() <= 1e-9 * ru * rv {
                let s = cross_z(*u, *v);
                if s.abs() > 0.5 * ru * rv {
                    return Some((*c, ru, s.signum()));
                }
            }
        }
        None
    }

    pub fn point(&self, u: f64) -> P3 {
        match self {
            Seg::Line { a, b } => add(*a, mul(sub(*b, *a), u)),
            Seg::Conic { c, u: uu, v, t0, t1 } => {
                let t = t0 + (t1 - t0) * u;
                add(add(*c, mul(*uu, t.cos())), mul(*v, t.sin()))
            }
            Seg::Nurbs { .. } => self.nurbs_eval(u),
            Seg::Infinite { base, dir, .. } => add(*base, mul(*dir, u)),
        }
    }

    /// dP/du
    pub fn deriv(&self, u: f64) -> P3 {
        match self {
            Seg::Line { a, b } => sub(*b, *a),
            Seg::Conic { u: uu, v, t0, t1, .. } => {
                let t = t0 + (t1 - t0) * u;
                mul(add(mul(*uu, -t.sin()), mul(*v, t.cos())), t1 - t0)
            }
            Seg::Nurbs { .. } => {
                let h = 1e-6;
                let (a, b) = ((u - h).max(0.0), (u + h).min(1.0));
                mul(sub(self.point(b), self.point(a)), 1.0 / (b - a))
            }
            Seg::Infinite { dir, .. } => *dir,
        }
    }

    /// d²P/du²
    pub fn deriv2(&self, u: f64) -> P3 {
        match self {
            Seg::Line { .. } | Seg::Infinite { .. } => [0.0; 3],
            Seg::Conic { u: uu, v, t0, t1, .. } => {
                let t = t0 + (t1 - t0) * u;
                let k = (t1 - t0) * (t1 - t0);
                mul(add(mul(*uu, -t.cos()), mul(*v, -t.sin())), k)
            }
            Seg::Nurbs { .. } => {
                let h = 1e-4;
                let m = u.clamp(h, 1.0 - h);
                let p0 = self.point(m - h);
                let p1 = self.point(m);
                let p2 = self.point(m + h);
                mul(add(sub(p2, mul(p1, 2.0)), p0), 1.0 / (h * h))
            }
        }
    }

    /// Arc length between local parameters u0 ≤ u1.
    pub fn length(&self, u0: f64, u1: f64) -> f64 {
        match self {
            Seg::Line { a, b } => dist(*a, *b) * (u1 - u0),
            Seg::Infinite { .. } => u1 - u0,
            Seg::Conic { t0, t1, .. } => {
                if let Some((_, r, _)) = self.as_circle() {
                    return r * (t1 - t0).abs() * (u1 - u0);
                }
                integrate(u0, u1, 24, |u| norm(self.deriv(u)))
            }
            Seg::Nurbs { ctrl, .. } => {
                let pieces = (ctrl.len() * 4).clamp(16, 256);
                integrate(u0, u1, pieces, |u| norm(self.deriv(u)))
            }
        }
    }

    /// ½ ∫ (x dy − y dx) over [u0, u1] in the XY projection (signed).
    pub fn area_term(&self, u0: f64, u1: f64) -> f64 {
        match self {
            Seg::Line { .. } | Seg::Infinite { .. } => 0.5 * cross_z(self.point(u0), self.point(u1)),
            Seg::Conic { c, u, v, t0, t1 } => {
                let (ta, tb) = (t0 + (t1 - t0) * u0, t0 + (t1 - t0) * u1);
                let pa = self.point(u0);
                let pb = self.point(u1);
                0.5 * (cross_z(*c, sub(pb, pa)) + cross_z(*u, *v) * (tb - ta))
            }
            Seg::Nurbs { ctrl, .. } => {
                let pieces = (ctrl.len() * 4).clamp(16, 256);
                0.5 * integrate(u0, u1, pieces, |s| cross_z(self.point(s), self.deriv(s)))
            }
        }
    }

    /// Local parameter of the point on this piece closest to `p` (clamped to [0, 1]).
    pub fn closest_u(&self, p: P3) -> f64 {
        match self {
            Seg::Line { a, b } => {
                let d = sub(*b, *a);
                let l2 = dot(d, d);
                if l2 <= 0.0 {
                    0.0
                } else {
                    (dot(sub(p, *a), d) / l2).clamp(0.0, 1.0)
                }
            }
            Seg::Infinite { base, dir, ray } => {
                let t = dot(sub(p, *base), *dir);
                if *ray {
                    t.max(0.0)
                } else {
                    t
                }
            }
            _ => {
                if let (Some((c, _, _)), Seg::Conic { t0, t1, u, v, .. }) = (self.as_circle(), self) {
                    // angle of p in the (U, V) frame
                    let w = sub(p, c);
                    let ang = dot(w, *v).atan2(dot(w, *u));
                    let span = t1 - t0;
                    let mut best = 0.0;
                    let mut best_d = f64::MAX;
                    for k in -2..=2 {
                        let t = ang + TAU * k as f64;
                        let uu = ((t - t0) / span).clamp(0.0, 1.0);
                        let d = dist(self.point(uu), p);
                        if d < best_d {
                            best_d = d;
                            best = uu;
                        }
                    }
                    return best;
                }
                // sample, then refine with golden-section search
                let n = 64;
                let mut best = 0.0;
                let mut best_d = f64::MAX;
                for i in 0..=n {
                    let u = i as f64 / n as f64;
                    let d = dist(self.point(u), p);
                    if d < best_d {
                        best_d = d;
                        best = u;
                    }
                }
                let (mut lo, mut hi) = ((best - 1.0 / n as f64).max(0.0), (best + 1.0 / n as f64).min(1.0));
                let g = 0.618_033_988_749_895;
                for _ in 0..60 {
                    let m1 = hi - g * (hi - lo);
                    let m2 = lo + g * (hi - lo);
                    if dist(self.point(m1), p) < dist(self.point(m2), p) {
                        hi = m2;
                    } else {
                        lo = m1;
                    }
                }
                0.5 * (lo + hi)
            }
        }
    }

    /// Local parameters splitting the piece into chords whose deviation from the
    /// true curve is small (≤ 5° of turn for conics, dense sampling for splines).
    pub fn chord_params(&self) -> Vec<f64> {
        let n = match self {
            Seg::Line { .. } | Seg::Infinite { .. } => 1,
            Seg::Conic { t0, t1, .. } => ((t1 - t0).abs() / (PI / 36.0)).ceil().max(1.0) as usize,
            Seg::Nurbs { ctrl, degree, .. } => (ctrl.len() * (*degree).max(1) * 8).clamp(32, 2048),
        };
        (0..=n).map(|i| i as f64 / n as f64).collect()
    }

    fn bbox(&self) -> [f64; 4] {
        let mut bb = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        let mut grow = |p: P3| {
            bb[0] = bb[0].min(p[0]);
            bb[1] = bb[1].min(p[1]);
            bb[2] = bb[2].max(p[0]);
            bb[3] = bb[3].max(p[1]);
        };
        match self {
            Seg::Line { a, b } => {
                grow(*a);
                grow(*b);
            }
            Seg::Conic { c, u, v, .. } => {
                let r = norm(*u).max(norm(*v));
                grow(sub(*c, [r, r, 0.0]));
                grow(add(*c, [r, r, 0.0]));
            }
            Seg::Nurbs { ctrl, .. } => ctrl.iter().for_each(|p| grow(*p)),
            Seg::Infinite { .. } => {}
        }
        bb
    }

    fn nurbs_eval(&self, u: f64) -> P3 {
        let Seg::Nurbs { degree, knots, ctrl, weights, k0, k1 } = self else { return [0.0; 3] };
        let p = *degree;
        let n = ctrl.len();
        if n == 0 {
            return [0.0; 3];
        }
        if n == 1 || knots.len() < n + p + 1 {
            // malformed: fall back to a polyline through the control points
            let x = u.clamp(0.0, 1.0) * (n - 1) as f64;
            let i = (x.floor() as usize).min(n.saturating_sub(2));
            let f = x - i as f64;
            return add(ctrl[i], mul(sub(ctrl[(i + 1).min(n - 1)], ctrl[i]), f));
        }
        let t = (k0 + (k1 - k0) * u).clamp(*k0, *k1);
        // knot span
        let mut span = p;
        while span + 1 < n && knots[span + 1] <= t {
            span += 1;
        }
        // de Boor in homogeneous coordinates
        let w = |i: usize| weights.get(i).copied().unwrap_or(1.0);
        let mut d: Vec<[f64; 4]> = (0..=p)
            .map(|j| {
                let idx = (span + j).saturating_sub(p).min(n - 1);
                let q = ctrl[idx];
                let wi = w(idx);
                [q[0] * wi, q[1] * wi, q[2] * wi, wi]
            })
            .collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = span + j - p;
                let lo = knots.get(i).copied().unwrap_or(0.0);
                let hi = knots.get(i + p + 1 - r).copied().unwrap_or(1.0);
                let den = hi - lo;
                let a = if den.abs() < 1e-300 { 0.0 } else { (t - lo) / den };
                for k in 0..4 {
                    d[j][k] = (1.0 - a) * d[j - 1][k] + a * d[j][k];
                }
            }
        }
        let h = d[p];
        if h[3].abs() < 1e-300 {
            [h[0], h[1], h[2]]
        } else {
            [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
        }
    }
}

// ──────────────────────────────── curves ─────────────────────────────────

#[derive(Debug, Clone)]
pub struct Piece {
    pub seg: Seg,
    /// Global parameter at u = 0 and u = 1.
    pub g0: f64,
    pub g1: f64,
}

#[derive(Debug, Clone)]
pub struct Curve {
    pub entity_type: String,
    pub pieces: Vec<Piece>,
    pub closed: bool,
    pub periodic: bool,
    pub planar: bool,
}

fn rec_str(records: &[(i16, DxfValue)], code: i16) -> Option<String> {
    records.iter().find(|(c, _)| *c == code).and_then(|(_, v)| match v {
        DxfValue::Str(s) => Some(s.clone()),
        _ => None,
    })
}
fn rec_f64(records: &[(i16, DxfValue)], code: i16) -> Option<f64> {
    records.iter().find(|(c, _)| *c == code).and_then(|(_, v)| match v {
        DxfValue::Real(r) => Some(*r),
        DxfValue::Int(n) => Some(*n as f64),
        _ => None,
    })
}
fn rec_i64(records: &[(i16, DxfValue)], code: i16) -> Option<i64> {
    records.iter().find(|(c, _)| *c == code).and_then(|(_, v)| match v {
        DxfValue::Int(n) => Some(*n),
        DxfValue::Real(r) => Some(*r as i64),
        _ => None,
    })
}
fn rec_pt(records: &[(i16, DxfValue)], code: i16) -> Option<P3> {
    records.iter().find(|(c, _)| *c == code).and_then(|(_, v)| match v {
        DxfValue::Point(p) => Some(*p),
        _ => None,
    })
}

/// Center, radius, start angle and signed sweep of the arc from `p` to `q`
/// with polyline bulge `b` (XY plane). `None` for straight segments.
pub fn bulge_arc(p: P3, q: P3, b: f64) -> Option<(P3, f64, f64, f64)> {
    match bulge_seg(p, q, b) {
        Seg::Conic { c, u, t0, t1, .. } => Some((c, norm(u), t0, t1 - t0)),
        _ => None,
    }
}

/// Circular arc from `p` to `q` with polyline bulge `b` (both in WCS, normal +Z
/// unless `n` says otherwise).
fn bulge_seg(p: P3, q: P3, b: f64) -> Seg {
    if b.abs() < 1e-12 || dist(p, q) < 1e-300 {
        return Seg::Line { a: p, b: q };
    }
    let c = dist(p, q);
    let ux = (q[0] - p[0]) / c;
    let uy = (q[1] - p[1]) / c;
    let off = c * (1.0 - b * b) / (4.0 * b);
    let center = [
        (p[0] + q[0]) / 2.0 - uy * off,
        (p[1] + q[1]) / 2.0 + ux * off,
        p[2],
    ];
    let r = ((p[0] - center[0]).powi(2) + (p[1] - center[1]).powi(2)).sqrt();
    let a0 = (p[1] - center[1]).atan2(p[0] - center[0]);
    let sweep = 4.0 * b.atan();
    Seg::Conic { c: center, u: [r, 0.0, 0.0], v: [0.0, r, 0.0], t0: a0, t1: a0 + sweep }
}

impl Curve {
    /// Builds a curve from entity DXF group codes. Angles (codes 50/51) are radians.
    pub fn from_records(records: &[(i16, DxfValue)]) -> Option<Curve> {
        let etype = rec_str(records, 0)?.to_ascii_uppercase();
        let normal = rec_pt(records, 210).unwrap_or([0.0, 0.0, 1.0]);
        let mut curve = Curve { entity_type: etype.clone(), pieces: Vec::new(), closed: false, periodic: false, planar: true };
        match etype.as_str() {
            "LINE" => {
                let a = rec_pt(records, 10)?;
                let b = rec_pt(records, 11)?;
                curve.pieces.push(Piece { seg: Seg::Line { a, b }, g0: 0.0, g1: dist(a, b) });
            }
            "RAY" | "XLINE" => {
                let base = rec_pt(records, 10)?;
                let dir = unit(rec_pt(records, 11)?);
                let ray = etype == "RAY";
                let (g0, g1) = if ray { (0.0, f64::INFINITY) } else { (f64::NEG_INFINITY, f64::INFINITY) };
                curve.pieces.push(Piece { seg: Seg::Infinite { base, dir, ray }, g0, g1 });
            }
            "CIRCLE" | "ARC" => {
                let c = ocs_to_wcs(rec_pt(records, 10)?, normal);
                let r = rec_f64(records, 40)?;
                let (ax, ay, _) = ocs_axes(normal);
                let (t0, mut t1) = if etype == "CIRCLE" {
                    curve.closed = true;
                    curve.periodic = true;
                    (0.0, TAU)
                } else {
                    (rec_f64(records, 50).unwrap_or(0.0), rec_f64(records, 51).unwrap_or(TAU))
                };
                while t1 <= t0 {
                    t1 += TAU;
                }
                curve.pieces.push(Piece { seg: Seg::Conic { c, u: mul(ax, r), v: mul(ay, r), t0, t1 }, g0: t0, g1: t1 });
            }
            "ELLIPSE" => {
                let c = rec_pt(records, 10)?;
                let major = rec_pt(records, 11)?;
                let ratio = rec_f64(records, 40).unwrap_or(1.0);
                let t0 = rec_f64(records, 41).unwrap_or(0.0);
                let mut t1 = rec_f64(records, 42).unwrap_or(TAU);
                while t1 <= t0 {
                    t1 += TAU;
                }
                if (t1 - t0 - TAU).abs() < 1e-9 {
                    curve.closed = true;
                    curve.periodic = true;
                }
                let minor = mul(cross3(unit(normal), major), ratio);
                curve.pieces.push(Piece { seg: Seg::Conic { c, u: major, v: minor, t0, t1 }, g0: t0, g1: t1 });
            }
            "LWPOLYLINE" | "POLYLINE" => {
                let flags = rec_i64(records, 70).unwrap_or(0);
                let is_3d = etype == "POLYLINE" && (flags & 8) != 0;
                let elev = rec_f64(records, 38).unwrap_or(0.0);
                let mut verts: Vec<(P3, f64)> = Vec::new();
                for (code, val) in records {
                    match (*code, val) {
                        (10, DxfValue::Point(p)) => {
                            let z = if is_3d { p[2] } else if etype == "LWPOLYLINE" { elev } else { p[2] };
                            verts.push(([p[0], p[1], z], 0.0));
                        }
                        (42, v) => {
                            if let (Some(last), Some(b)) = (verts.last_mut(), match v {
                                DxfValue::Real(r) => Some(*r),
                                DxfValue::Int(n) => Some(*n as f64),
                                _ => None,
                            }) {
                                last.1 = b;
                            }
                        }
                        _ => {}
                    }
                }
                if verts.is_empty() {
                    return None;
                }
                curve.closed = (flags & 1) != 0;
                let n = verts.len();
                let seg_count = if curve.closed { n } else { n.saturating_sub(1) };
                for i in 0..seg_count {
                    let (p, b) = verts[i];
                    let q = verts[(i + 1) % n].0;
                    let (p, q) = if is_3d { (p, q) } else { (ocs_to_wcs(p, normal), ocs_to_wcs(q, normal)) };
                    let mut seg = if is_3d { Seg::Line { a: p, b: q } } else { bulge_seg(p, q, b) };
                    if !is_3d && (normal[2] - 1.0).abs() > 1e-12 {
                        // bulge arcs in a tilted/flipped OCS: rebuild in that plane
                        if let Seg::Conic { c, t0, t1, .. } = seg {
                            let (ax, ay, _) = ocs_axes(normal);
                            let pl = verts[i].0;
                            let ql = verts[(i + 1) % n].0;
                            if let Seg::Conic { c: cl, u, .. } = bulge_seg(pl, ql, b) {
                                let r = norm(u);
                                let _ = c;
                                seg = Seg::Conic { c: ocs_to_wcs(cl, normal), u: mul(ax, r), v: mul(ay, r), t0, t1 };
                            }
                        }
                    }
                    curve.pieces.push(Piece { seg, g0: i as f64, g1: (i + 1) as f64 });
                }
                if curve.pieces.is_empty() {
                    // single vertex: degenerate point curve
                    let p = verts[0].0;
                    curve.pieces.push(Piece { seg: Seg::Line { a: p, b: p }, g0: 0.0, g1: 0.0 });
                }
                curve.planar = !is_3d;
            }
            "SPLINE" => {
                let flags = rec_i64(records, 70).unwrap_or(0);
                let degree = rec_i64(records, 71).unwrap_or(3).max(1) as usize;
                let mut knots = Vec::new();
                let mut weights = Vec::new();
                let mut ctrl = Vec::new();
                let mut fit = Vec::new();
                for (code, val) in records {
                    match (*code, val) {
                        (40, DxfValue::Real(r)) => knots.push(*r),
                        (41, DxfValue::Real(r)) => weights.push(*r),
                        (10, DxfValue::Point(p)) => ctrl.push(*p),
                        (11, DxfValue::Point(p)) => fit.push(*p),
                        _ => {}
                    }
                }
                curve.closed = (flags & 1) != 0;
                curve.periodic = (flags & 2) != 0;
                curve.planar = (flags & 8) != 0 || ctrl.iter().chain(fit.iter()).all(|p| p[2].abs() < 1e-12);
                if ctrl.len() >= 2 && knots.len() >= ctrl.len() + degree + 1 {
                    let k0 = knots[degree];
                    let k1 = knots[ctrl.len()];
                    curve.pieces.push(Piece { seg: Seg::Nurbs { degree, knots, ctrl, weights, k0, k1 }, g0: k0, g1: k1 });
                } else if fit.len() >= 2 {
                    // fit points only: interpolate them with a Catmull-Rom spline
                    // expressed as cubic Bézier NURBS pieces.
                    let n = fit.len();
                    for i in 0..n - 1 {
                        let p0 = fit[i.saturating_sub(1)];
                        let p1 = fit[i];
                        let p2 = fit[i + 1];
                        let p3 = fit[(i + 2).min(n - 1)];
                        let b1 = add(p1, mul(sub(p2, p0), 1.0 / 6.0));
                        let b2 = sub(p2, mul(sub(p3, p1), 1.0 / 6.0));
                        curve.pieces.push(Piece {
                            seg: Seg::Nurbs {
                                degree: 3,
                                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                                ctrl: vec![p1, b1, b2, p2],
                                weights: vec![],
                                k0: 0.0,
                                k1: 1.0,
                            },
                            g0: i as f64,
                            g1: (i + 1) as f64,
                        });
                    }
                } else if ctrl.len() >= 2 {
                    for (i, w) in ctrl.windows(2).enumerate() {
                        curve.pieces.push(Piece { seg: Seg::Line { a: w[0], b: w[1] }, g0: i as f64, g1: (i + 1) as f64 });
                    }
                } else {
                    return None;
                }
                if !curve.closed {
                    let s = curve.point_at_param(curve.start_param());
                    let e = curve.point_at_param(curve.end_param());
                    curve.closed = dist(s, e) < 1e-10 * (1.0 + norm(s));
                }
            }
            _ => return None,
        }
        Some(curve)
    }

    pub fn start_param(&self) -> f64 {
        self.pieces.first().map(|p| p.g0).unwrap_or(0.0)
    }
    pub fn end_param(&self) -> f64 {
        self.pieces.last().map(|p| p.g1).unwrap_or(0.0)
    }

    fn locate(&self, g: f64) -> (usize, f64) {
        let last = self.pieces.len() - 1;
        for (i, pc) in self.pieces.iter().enumerate() {
            if g <= pc.g1 || i == last {
                if let Seg::Infinite { .. } = pc.seg {
                    return (i, g);
                }
                let span = pc.g1 - pc.g0;
                let u = if span.abs() < 1e-300 { 0.0 } else { (g - pc.g0) / span };
                return (i, u);
            }
        }
        (last, 1.0)
    }

    fn global(&self, i: usize, u: f64) -> f64 {
        let pc = &self.pieces[i];
        if pc.seg.is_infinite() {
            return u;
        }
        pc.g0 + (pc.g1 - pc.g0) * u
    }

    fn dg_du(&self, i: usize) -> f64 {
        let pc = &self.pieces[i];
        if pc.seg.is_infinite() {
            1.0
        } else {
            pc.g1 - pc.g0
        }
    }

    pub fn point_at_param(&self, g: f64) -> P3 {
        let (i, u) = self.locate(g);
        self.pieces[i].seg.point(u)
    }

    pub fn first_deriv(&self, g: f64) -> P3 {
        let (i, u) = self.locate(g);
        let k = self.dg_du(i);
        mul(self.pieces[i].seg.deriv(u), if k.abs() < 1e-300 { 0.0 } else { 1.0 / k })
    }

    pub fn second_deriv(&self, g: f64) -> P3 {
        let (i, u) = self.locate(g);
        let k = self.dg_du(i);
        mul(self.pieces[i].seg.deriv2(u), if k.abs() < 1e-300 { 0.0 } else { 1.0 / (k * k) })
    }

    pub fn start_point(&self) -> P3 {
        match &self.pieces[0].seg {
            Seg::Infinite { base, .. } => *base,
            s => s.point(0.0),
        }
    }

    pub fn end_point(&self) -> P3 {
        let last = &self.pieces[self.pieces.len() - 1].seg;
        match last {
            Seg::Infinite { base, .. } => *base,
            s => s.point(1.0),
        }
    }

    fn piece_length(&self, i: usize) -> f64 {
        let s = &self.pieces[i].seg;
        if s.is_infinite() {
            f64::INFINITY
        } else {
            s.length(0.0, 1.0)
        }
    }

    pub fn length(&self) -> f64 {
        (0..self.pieces.len()).map(|i| self.piece_length(i)).sum()
    }

    pub fn dist_at_param(&self, g: f64) -> f64 {
        let (i, u) = self.locate(g);
        if let Seg::Infinite { .. } = self.pieces[i].seg {
            return if let Seg::Infinite { ray: true, .. } = self.pieces[i].seg { u } else { u };
        }
        let before: f64 = (0..i).map(|k| self.piece_length(k)).sum();
        before + self.pieces[i].seg.length(0.0, u.clamp(0.0, 1.0))
    }

    pub fn param_at_dist(&self, d: f64) -> f64 {
        if let Seg::Infinite { .. } = self.pieces[0].seg {
            return d;
        }
        let mut acc = 0.0;
        for i in 0..self.pieces.len() {
            let len = self.piece_length(i);
            if d <= acc + len || i == self.pieces.len() - 1 {
                let target = (d - acc).clamp(0.0, len);
                let seg = &self.pieces[i].seg;
                let (mut lo, mut hi) = (0.0f64, 1.0f64);
                if let Seg::Line { .. } = seg {
                    return self.global(i, if len > 0.0 { target / len } else { 0.0 });
                }
                if seg.as_circle().is_some() {
                    return self.global(i, if len > 0.0 { target / len } else { 0.0 });
                }
                for _ in 0..60 {
                    let mid = 0.5 * (lo + hi);
                    if seg.length(0.0, mid) < target {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                return self.global(i, 0.5 * (lo + hi));
            }
            acc += len;
        }
        self.end_param()
    }

    pub fn point_at_dist(&self, d: f64) -> P3 {
        self.point_at_param(self.param_at_dist(d))
    }

    /// (global param, point) on the curve closest to `p`.
    pub fn closest(&self, p: P3) -> (f64, P3) {
        let mut best = (self.start_param(), self.start_point());
        let mut best_d = f64::MAX;
        for (i, pc) in self.pieces.iter().enumerate() {
            let u = pc.seg.closest_u(p);
            let q = pc.seg.point(u);
            let d = dist(p, q);
            if d < best_d {
                best_d = d;
                best = (self.global(i, u), q);
            }
        }
        best
    }

    /// Closest point allowing the end pieces to extend (lines/arcs) — `extend` flag.
    pub fn closest_extended(&self, p: P3) -> P3 {
        let (_, base) = self.closest(p);
        let mut best = base;
        let mut best_d = dist(p, base);
        let n = self.pieces.len();
        for i in [0, n - 1] {
            match &self.pieces[i].seg {
                Seg::Line { a, b } => {
                    let d = sub(*b, *a);
                    let l2 = dot(d, d);
                    if l2 > 0.0 {
                        let q = add(*a, mul(d, dot(sub(p, *a), d) / l2));
                        if dist(p, q) < best_d {
                            best_d = dist(p, q);
                            best = q;
                        }
                    }
                }
                s => {
                    if let Some((c, r, _)) = s.as_circle() {
                        let w = sub(p, c);
                        let q = add(c, mul(unit([w[0], w[1], 0.0]), r));
                        if dist(p, q) < best_d {
                            best_d = dist(p, q);
                            best = q;
                        }
                    }
                }
            }
        }
        best
    }

    /// Area enclosed by the curve (an open curve is closed by a straight chord).
    pub fn area(&self) -> f64 {
        if self.pieces.iter().any(|p| p.seg.is_infinite()) {
            return 0.0;
        }
        let mut a: f64 = self.pieces.iter().map(|p| p.seg.area_term(0.0, 1.0)).sum();
        a += 0.5 * cross_z(self.end_point(), self.start_point());
        a.abs()
    }

    /// Polyline approximation (for intersections / previews).
    pub fn sample_points(&self) -> Vec<P3> {
        let mut out = Vec::new();
        for pc in &self.pieces {
            if pc.seg.is_infinite() {
                continue;
            }
            for u in pc.seg.chord_params() {
                let q = pc.seg.point(u);
                if out.last().map(|l| dist(*l, q) > 0.0).unwrap_or(true) {
                    out.push(q);
                }
            }
        }
        out
    }
}

// ───────────────────────────── boundary search ─────────────────────────────

/// Polyline vertex of a boundary ring: x, y and bulge to the next vertex.
pub type RingVertex = [f64; 3];

#[derive(Debug, Clone)]
pub struct Boundary {
    /// Net area: outer ring minus islands.
    pub area: f64,
    /// Outer ring first, then the islands (counter-clockwise outer, clockwise islands).
    pub rings: Vec<Vec<RingVertex>>,
    /// Area enclosed by each ring (absolute values).
    pub ring_areas: Vec<f64>,
    /// Total boundary length: outer ring plus islands (true curve lengths).
    pub perimeter: f64,
}

/// A splittable piece of input geometry.
struct Prim {
    seg: Seg,
    bbox: [f64; 4],
    /// split parameters (local u)
    splits: Vec<f64>,
}

#[derive(Clone, Copy)]
struct Edge {
    a: usize,
    b: usize,
    /// signed area between the chord a→b and the true curve, for traversal a→b
    extra: f64,
    /// circle id (for merging chords back into exact polyline arcs), and its sweep a→b
    arc: Option<(usize, f64)>,
    /// true length of the curve piece this chord stands for
    len: f64,
}

struct Graph {
    verts: Vec<P3>,
    grid: HashMap<(i64, i64), Vec<usize>>,
    tol: f64,
    edges: Vec<Edge>,
    /// outgoing half-edges per vertex: (angle, half-edge id); half-edge 2k = edge k a→b, 2k+1 = b→a
    out: Vec<Vec<(f64, usize)>>,
}

impl Graph {
    fn vid(&mut self, p: P3) -> usize {
        let ix = (p[0] / self.tol).floor() as i64;
        let iy = (p[1] / self.tol).floor() as i64;
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(list) = self.grid.get(&(ix + dx, iy + dy)) {
                    for &v in list {
                        let q = self.verts[v];
                        if (q[0] - p[0]).abs() <= self.tol && (q[1] - p[1]).abs() <= self.tol {
                            return v;
                        }
                    }
                }
            }
        }
        let id = self.verts.len();
        self.verts.push([p[0], p[1], 0.0]);
        self.out.push(Vec::new());
        self.grid.entry((ix, iy)).or_default().push(id);
        id
    }

    fn half(&self, h: usize) -> (usize, usize, f64, Option<(usize, f64)>) {
        let e = self.edges[h / 2];
        if h % 2 == 0 {
            (e.a, e.b, e.extra, e.arc)
        } else {
            (e.b, e.a, -e.extra, e.arc.map(|(id, s)| (id, -s)))
        }
    }
}

fn bbox_overlap(a: &[f64; 4], b: &[f64; 4], tol: f64) -> bool {
    a[0] <= b[2] + tol && b[0] <= a[2] + tol && a[1] <= b[3] + tol && b[1] <= a[3] + tol
}

/// Intersections between two primitives as (u on a, u on b).
fn intersect(a: &Seg, b: &Seg, tol: f64) -> Vec<(f64, f64)> {
    match (a, b) {
        (Seg::Line { a: p, b: p2 }, Seg::Line { a: q, b: q2 }) => {
            let r = sub(*p2, *p);
            let s = sub(*q2, *q);
            let (lr, ls) = (norm(r), norm(s));
            if lr <= 0.0 || ls <= 0.0 {
                return vec![];
            }
            let (ea, eb) = (tol / lr, tol / ls);
            let den = cross_z(r, s);
            let qp = sub(*q, *p);
            let mut out = Vec::new();
            if den.abs() > 1e-12 * lr * ls {
                let t = cross_z(qp, s) / den;
                let u = cross_z(qp, r) / den;
                if t >= -ea && t <= 1.0 + ea && u >= -eb && u <= 1.0 + eb {
                    out.push((t.clamp(0.0, 1.0), u.clamp(0.0, 1.0)));
                }
            } else if (cross_z(qp, r) / lr).abs() < tol {
                // collinear overlap: split each at the other's ends
                for (pt, ub) in [(*q, 0.0), (*q2, 1.0)] {
                    let t = dot(sub(pt, *p), r) / (lr * lr);
                    if t >= -ea && t <= 1.0 + ea {
                        out.push((t.clamp(0.0, 1.0), ub));
                    }
                }
                for (pt, ta) in [(*p, 0.0), (*p2, 1.0)] {
                    let u = dot(sub(pt, *q), s) / (ls * ls);
                    if u >= -eb && u <= 1.0 + eb {
                        out.push((ta, u.clamp(0.0, 1.0)));
                    }
                }
            }
            out
        }
        (Seg::Line { .. }, other) if other.as_circle().is_some() => line_circle(a, other, tol),
        (other, Seg::Line { .. }) if other.as_circle().is_some() => {
            line_circle(b, other, tol).into_iter().map(|(x, y)| (y, x)).collect()
        }
        (x, y) if x.as_circle().is_some() && y.as_circle().is_some() => circle_circle(x, y, tol),
        _ => chord_intersections(a, b, tol),
    }
}

/// Local u on a circular conic for a point on its circle, if inside the span.
fn circle_u(seg: &Seg, p: P3, tol: f64) -> Option<f64> {
    let Seg::Conic { c, u, v, t0, t1 } = seg else { return None };
    let r = norm(*u);
    let w = sub(p, *c);
    let ang = dot(w, *v).atan2(dot(w, *u));
    let span = t1 - t0;
    let ea = tol / r;
    let mut off = (ang - t0).rem_euclid(TAU);
    if span >= TAU - 1e-12 {
        return Some(off / span);
    }
    if off > span + ea && off >= TAU - ea {
        off -= TAU;
    }
    if off >= -ea && off <= span + ea {
        Some((off / span).clamp(0.0, 1.0))
    } else {
        None
    }
}

fn line_circle(line: &Seg, circ: &Seg, tol: f64) -> Vec<(f64, f64)> {
    let Seg::Line { a: p, b: p2 } = line else { return vec![] };
    let (c, r, _) = circ.as_circle().unwrap();
    let d = sub(*p2, *p);
    let a = d[0] * d[0] + d[1] * d[1];
    if a <= 0.0 {
        return vec![];
    }
    let len = a.sqrt();
    let e = tol / len;
    let f = [p[0] - c[0], p[1] - c[1]];
    let b = 2.0 * (d[0] * f[0] + d[1] * f[1]);
    let cc = f[0] * f[0] + f[1] * f[1] - r * r;
    let disc = b * b - 4.0 * a * cc;
    let ts: Vec<f64> = if disc >= 0.0 {
        let s = disc.sqrt();
        vec![(-b - s) / (2.0 * a), (-b + s) / (2.0 * a)]
    } else if ((cross_z(d, [c[0] - p[0], c[1] - p[1], 0.0]) / len).abs() - r).abs() < tol {
        vec![-b / (2.0 * a)]
    } else {
        vec![]
    };
    let mut out = Vec::new();
    for t in ts {
        if t >= -e && t <= 1.0 + e {
            let t = t.clamp(0.0, 1.0);
            let pt = add(*p, mul(d, t));
            if let Some(u) = circle_u(circ, pt, tol) {
                out.push((t, u));
            }
        }
    }
    out
}

fn circle_circle(x: &Seg, y: &Seg, tol: f64) -> Vec<(f64, f64)> {
    let (c1, r1, _) = x.as_circle().unwrap();
    let (c2, r2, _) = y.as_circle().unwrap();
    let d = ((c2[0] - c1[0]).powi(2) + (c2[1] - c1[1]).powi(2)).sqrt();
    let mut pts = Vec::new();
    if d < tol {
        if (r1 - r2).abs() < tol {
            // same circle: split at each other's ends
            for s in [x, y] {
                pts.push(s.point(0.0));
                pts.push(s.point(1.0));
            }
        }
    } else if d <= r1 + r2 + tol && d >= (r1 - r2).abs() - tol {
        let a = (r1 * r1 - r2 * r2 + d * d) / (2.0 * d);
        let h = (r1 * r1 - a * a).max(0.0).sqrt();
        let (ux, uy) = ((c2[0] - c1[0]) / d, (c2[1] - c1[1]) / d);
        let (mx, my) = (c1[0] + a * ux, c1[1] + a * uy);
        pts.push([mx - h * uy, my + h * ux, 0.0]);
        if h > tol {
            pts.push([mx + h * uy, my - h * ux, 0.0]);
        }
    }
    pts.into_iter()
        .filter_map(|p| Some((circle_u(x, p, tol)?, circle_u(y, p, tol)?)))
        .collect()
}

/// General intersections (ellipses, splines): intersect fine chords, then refine.
fn chord_intersections(a: &Seg, b: &Seg, tol: f64) -> Vec<(f64, f64)> {
    let ua = a.chord_params();
    let ub = b.chord_params();
    let pa: Vec<P3> = ua.iter().map(|&u| a.point(u)).collect();
    let pb: Vec<P3> = ub.iter().map(|&u| b.point(u)).collect();
    let mut out: Vec<(f64, f64)> = Vec::new();
    for i in 0..pa.len().saturating_sub(1) {
        let bi = [
            pa[i][0].min(pa[i + 1][0]),
            pa[i][1].min(pa[i + 1][1]),
            pa[i][0].max(pa[i + 1][0]),
            pa[i][1].max(pa[i + 1][1]),
        ];
        for j in 0..pb.len().saturating_sub(1) {
            let bj = [
                pb[j][0].min(pb[j + 1][0]),
                pb[j][1].min(pb[j + 1][1]),
                pb[j][0].max(pb[j + 1][0]),
                pb[j][1].max(pb[j + 1][1]),
            ];
            if !bbox_overlap(&bi, &bj, tol) {
                continue;
            }
            let la = Seg::Line { a: pa[i], b: pa[i + 1] };
            let lb = Seg::Line { a: pb[j], b: pb[j + 1] };
            for (s, t) in intersect(&la, &lb, tol) {
                let mut u = ua[i] + (ua[i + 1] - ua[i]) * s;
                let mut v = ub[j] + (ub[j + 1] - ub[j]) * t;
                // Newton refinement on P_a(u) = P_b(v)
                for _ in 0..8 {
                    let f = sub(a.point(u), b.point(v));
                    let da = a.deriv(u);
                    let db = b.deriv(v);
                    let det = -da[0] * db[1] + db[0] * da[1];
                    if det.abs() < 1e-300 {
                        break;
                    }
                    let du = (-f[0] * -db[1] + db[0] * -f[1]) / det;
                    let dv = (da[0] * -f[1] - -f[0] * da[1]) / det;
                    u = (u + du).clamp(0.0, 1.0);
                    v = (v + dv).clamp(0.0, 1.0);
                    if du.abs() + dv.abs() < 1e-14 {
                        break;
                    }
                }
                if dist(a.point(u), b.point(v)) <= tol * 10.0
                    && !out.iter().any(|(x, y)| (x - u).abs() < 1e-9 && (y - v).abs() < 1e-9)
                {
                    out.push((u, v));
                }
            }
        }
    }
    out
}

fn point_in_poly(p: P3, poly: &[P3]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]);
            if p[0] < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

struct Face {
    area: f64,
    length: f64,
    halves: Vec<usize>,
    poly: Vec<P3>,
    bbox: [f64; 4],
}

/// Clip infinite lines to a finite segment covering `ext` generously.
fn finite_seg(seg: &Seg, ext: &[f64; 4]) -> Seg {
    if let Seg::Infinite { base, dir, ray } = seg {
        let size = (ext[2] - ext[0]).max(ext[3] - ext[1]).max(1.0);
        let reach = size * 4.0 + norm(sub(*base, [ext[0], ext[1], 0.0])) + norm(sub(*base, [ext[2], ext[3], 0.0]));
        let a = if *ray { *base } else { sub(*base, mul(*dir, reach)) };
        let b = add(*base, mul(*dir, reach));
        return Seg::Line { a, b };
    }
    seg.clone()
}

fn build_faces(prims: &mut [Prim], tol: f64) -> (Graph, Vec<Face>) {
    // 1. pairwise intersections (sweep on x)
    let mut order: Vec<usize> = (0..prims.len()).collect();
    order.sort_by(|&i, &j| prims[i].bbox[0].total_cmp(&prims[j].bbox[0]));
    for oi in 0..order.len() {
        let i = order[oi];
        for &j in &order[oi + 1..] {
            if prims[j].bbox[0] > prims[i].bbox[2] + tol {
                break;
            }
            if !bbox_overlap(&prims[i].bbox, &prims[j].bbox, tol) {
                continue;
            }
            let xs = intersect(&prims[i].seg, &prims[j].seg, tol);
            for (u, v) in xs {
                prims[i].splits.push(u);
                prims[j].splits.push(v);
            }
        }
    }
    // 2. split into chords and build the graph
    let mut g = Graph { verts: Vec::new(), grid: HashMap::new(), tol, edges: Vec::new(), out: Vec::new() };
    let mut seen: HashMap<(usize, usize), Vec<f64>> = HashMap::new();
    for (pid, pr) in prims.iter_mut().enumerate() {
        pr.splits.push(0.0);
        pr.splits.push(1.0);
        pr.splits.sort_by(|a, b| a.total_cmp(b));
        pr.splits.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
        let chords = pr.seg.chord_params();
        let circle = pr.seg.as_circle();
        let span = if let Seg::Conic { t0, t1, .. } = pr.seg { t1 - t0 } else { 0.0 };
        for w in pr.splits.windows(2) {
            let (u0, u1) = (w[0], w[1]);
            if pr.seg.length(u0, u1) <= tol {
                continue;
            }
            let mut us = vec![u0];
            us.extend(chords.iter().copied().filter(|&u| u > u0 + 1e-12 && u < u1 - 1e-12));
            us.push(u1);
            for c in us.windows(2) {
                let p = pr.seg.point(c[0]);
                let q = pr.seg.point(c[1]);
                let a = g.vid(p);
                let b = g.vid(q);
                if a == b {
                    continue;
                }
                let extra = pr.seg.area_term(c[0], c[1]) - 0.5 * cross_z(p, q);
                let key = (a.min(b), a.max(b));
                let canon = if a < b { extra } else { -extra };
                let list = seen.entry(key).or_default();
                if list.iter().any(|x| (x - canon).abs() <= 1e-9 * (1.0 + x.abs())) {
                    continue;
                }
                list.push(canon);
                let arc = circle.map(|(_, _, _)| (pid, span * (c[1] - c[0])));
                let len = pr.seg.length(c[0], c[1]);
                g.edges.push(Edge { a, b, extra, arc, len });
            }
        }
    }
    for (k, e) in g.edges.iter().enumerate() {
        let (pa, pb) = (g.verts[e.a], g.verts[e.b]);
        g.out[e.a].push(((pb[1] - pa[1]).atan2(pb[0] - pa[0]), 2 * k));
        g.out[e.b].push(((pa[1] - pb[1]).atan2(pa[0] - pb[0]), 2 * k + 1));
    }
    for list in g.out.iter_mut() {
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    // 3. walk every face (interior on the left)
    let nh = g.edges.len() * 2;
    let mut visited = vec![false; nh];
    let mut faces = Vec::new();
    for start in 0..nh {
        if visited[start] {
            continue;
        }
        let mut h = start;
        let mut face = Face { area: 0.0, length: 0.0, halves: Vec::new(), poly: Vec::new(), bbox: [f64::MAX, f64::MAX, f64::MIN, f64::MIN] };
        let mut guard = 0;
        loop {
            visited[h] = true;
            let (a, b, extra, _) = g.half(h);
            let (pa, pb) = (g.verts[a], g.verts[b]);
            face.area += 0.5 * cross_z(pa, pb) + extra;
            face.length += g.edges[h / 2].len;
            face.halves.push(h);
            face.poly.push(pa);
            if extra.abs() > 0.0 {
                // add the chord midpoint pushed onto the curve side for containment tests
                let c = dist(pa, pb);
                if c > 0.0 {
                    let sag = 1.5 * extra / c; // parabolic segment: area ≈ 2/3 · c · sagitta
                    let (ux, uy) = ((pb[0] - pa[0]) / c, (pb[1] - pa[1]) / c);
                    face.poly.push([(pa[0] + pb[0]) / 2.0 + sag * uy, (pa[1] + pb[1]) / 2.0 - sag * ux, 0.0]);
                }
            }
            face.bbox = [face.bbox[0].min(pa[0]), face.bbox[1].min(pa[1]), face.bbox[2].max(pa[0]), face.bbox[3].max(pa[1])];
            // next: just clockwise of the twin around b
            let twin = h ^ 1;
            let list = &g.out[b];
            let pos = list.iter().position(|&(_, hh)| hh == twin).unwrap_or(0);
            let next = if pos == 0 { list[list.len() - 1].1 } else { list[pos - 1].1 };
            h = next;
            guard += 1;
            if h == start || visited[h] || guard > nh + 4 {
                break;
            }
        }
        faces.push(face);
    }
    (g, faces)
}

/// Merges consecutive chords of the same circle into exact bulge arcs.
fn face_ring(g: &Graph, halves: &[usize]) -> Vec<RingVertex> {
    let mut ring: Vec<RingVertex> = Vec::new();
    let mut i = 0;
    let n = halves.len();
    // start at a vertex where the arc id changes so merged runs don't wrap
    let mut start = 0;
    for k in 0..n {
        let (_, _, _, cur) = g.half(halves[k]);
        let (_, _, _, prev) = g.half(halves[(k + n - 1) % n]);
        if cur.map(|c| c.0) != prev.map(|p| p.0) {
            start = k;
            break;
        }
    }
    while i < n {
        let h = halves[(start + i) % n];
        let (a, _, _, arc) = g.half(h);
        let pa = g.verts[a];
        match arc {
            Some((id, sweep)) => {
                let mut total = sweep;
                let mut j = i + 1;
                while j < n {
                    let (_, _, _, nxt) = g.half(halves[(start + j) % n]);
                    match nxt {
                        Some((id2, s2)) if id2 == id && s2.signum() == sweep.signum() && (total + s2).abs() < PI * 1.999 => {
                            total += s2;
                            j += 1;
                        }
                        _ => break,
                    }
                }
                ring.push([pa[0], pa[1], (total / 4.0).tan()]);
                i = j;
            }
            None => {
                ring.push([pa[0], pa[1], 0.0]);
                i += 1;
            }
        }
    }
    ring
}

/// Finds the closed region around `pt` formed by `curves`.
///
/// The search starts with the curves near the point and widens until the region
/// found lies inside the searched window, so large drawings stay fast.
pub fn find_boundary(curves: &[Curve], pt: P3) -> Option<Boundary> {
    // all finite pieces with their bboxes
    let mut ext = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for c in curves {
        for p in &c.pieces {
            if !p.seg.is_infinite() {
                let b = p.seg.bbox();
                ext = [ext[0].min(b[0]), ext[1].min(b[1]), ext[2].max(b[2]), ext[3].max(b[3])];
            }
        }
    }
    if ext[0] > ext[2] {
        ext = [pt[0] - 1.0, pt[1] - 1.0, pt[0] + 1.0, pt[1] + 1.0];
    }
    let size = (ext[2] - ext[0]).max(ext[3] - ext[1]).max(1e-9);
    let tol = (size * 1e-9).max(1e-12);
    let mut all: Vec<(Seg, [f64; 4])> = Vec::new();
    for c in curves {
        for p in &c.pieces {
            let s = finite_seg(&p.seg, &ext);
            let b = s.bbox();
            all.push((s, b));
        }
    }
    let mut h = size / 64.0;
    loop {
        let win = [pt[0] - h, pt[1] - h, pt[0] + h, pt[1] + h];
        let mut prims: Vec<Prim> = all
            .iter()
            .filter(|(_, b)| bbox_overlap(b, &win, 0.0))
            .map(|(s, b)| Prim { seg: s.clone(), bbox: *b, splits: Vec::new() })
            .collect();
        let covers_all = win[0] <= ext[0] && win[1] <= ext[1] && win[2] >= ext[2] && win[3] >= ext[3];
        let result = if prims.is_empty() { None } else { region_from(&mut prims, pt, tol) };
        match result {
            Some((b, bb)) if bb[0] > win[0] && bb[1] > win[1] && bb[2] < win[2] && bb[3] < win[3] => return Some(b),
            other if covers_all => return other.map(|(b, _)| b),
            _ => h *= 4.0,
        }
    }
}

fn region_from(prims: &mut [Prim], pt: P3, tol: f64) -> Option<(Boundary, [f64; 4])> {
    let (g, faces) = build_faces(prims, tol);
    let outer = faces
        .iter()
        .enumerate()
        .filter(|(_, f)| f.area > tol && point_in_poly(pt, &f.poly))
        .min_by(|a, b| a.1.area.total_cmp(&b.1.area))?
        .0;
    let of = &faces[outer];
    // islands: outer boundaries (negative faces) of other shapes inside the region
    let cands: Vec<usize> = faces
        .iter()
        .enumerate()
        .filter(|(i, f)| {
            *i != outer
                && f.area < -tol
                && f.area.abs() < of.area
                && f.poly.first().map(|p| point_in_poly(*p, &of.poly)).unwrap_or(false)
                && !point_in_poly(pt, &f.poly)
        })
        .map(|(i, _)| i)
        .collect();
    let islands: Vec<usize> = cands
        .iter()
        .copied()
        .filter(|&i| {
            !cands.iter().any(|&j| {
                j != i && faces[j].area.abs() > faces[i].area.abs() && point_in_poly(faces[i].poly[0], &faces[j].poly)
            })
        })
        .collect();
    let mut area = of.area;
    let mut perimeter = of.length;
    let mut rings = vec![face_ring(&g, &of.halves)];
    let mut ring_areas = vec![of.area];
    for &i in &islands {
        area += faces[i].area;
        perimeter += faces[i].length;
        rings.push(face_ring(&g, &faces[i].halves));
        ring_areas.push(faces[i].area.abs());
    }
    Some((Boundary { area, rings, ring_areas, perimeter }, of.bbox))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(x1: f64, y1: f64, x2: f64, y2: f64) -> Curve {
        Curve::from_records(&[
            (0, DxfValue::Str("LINE".into())),
            (10, DxfValue::Point([x1, y1, 0.0])),
            (11, DxfValue::Point([x2, y2, 0.0])),
        ])
        .unwrap()
    }
    fn circle(x: f64, y: f64, r: f64) -> Curve {
        Curve::from_records(&[
            (0, DxfValue::Str("CIRCLE".into())),
            (10, DxfValue::Point([x, y, 0.0])),
            (40, DxfValue::Real(r)),
        ])
        .unwrap()
    }
    fn ellipse(x: f64, y: f64, a: f64, b: f64) -> Curve {
        Curve::from_records(&[
            (0, DxfValue::Str("ELLIPSE".into())),
            (10, DxfValue::Point([x, y, 0.0])),
            (11, DxfValue::Point([a, 0.0, 0.0])),
            (40, DxfValue::Real(b / a)),
            (41, DxfValue::Real(0.0)),
            (42, DxfValue::Real(TAU)),
        ])
        .unwrap()
    }
    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Curve> {
        vec![line(x0, y0, x1, y0), line(x1, y0, x1, y1), line(x1, y1, x0, y1), line(x0, y1, x0, y0)]
    }
    fn close(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() <= eps * (1.0 + b.abs())
    }

    #[test]
    fn curve_measures() {
        let c = circle(0.0, 0.0, 10.0);
        assert!(close(c.area(), PI * 100.0, 1e-12));
        assert!(close(c.length(), TAU * 10.0, 1e-12));
        let e = ellipse(0.0, 0.0, 20.0, 10.0);
        assert!(close(e.area(), PI * 200.0, 1e-10));
        // Ramanujan II approximation of the ellipse perimeter
        let (a, b) = (20.0f64, 10.0f64);
        let hh = ((a - b) / (a + b)).powi(2);
        let per = PI * (a + b) * (1.0 + 3.0 * hh / (10.0 + (4.0 - 3.0 * hh).sqrt()));
        assert!(close(e.length(), per, 1e-6));
        let p = e.point_at_dist(e.length() / 4.0);
        assert!(close(p[0], 0.0, 1e-6) && close(p[1], 10.0, 1e-6));
        let l = line(0.0, 0.0, 3.0, 4.0);
        assert!(close(l.end_param(), 5.0, 1e-12));
        assert!(close(l.point_at_param(2.5)[0], 1.5, 1e-12));
    }

    #[test]
    fn polyline_with_bulge() {
        let recs = vec![
            (0, DxfValue::Str("LWPOLYLINE".into())),
            (70, DxfValue::Int(1)),
            (10, DxfValue::Point([200.0, 0.0, 0.0])),
            (10, DxfValue::Point([240.0, 0.0, 0.0])),
            (42, DxfValue::Real(1.0)),
            (10, DxfValue::Point([240.0, 40.0, 0.0])),
            (10, DxfValue::Point([200.0, 40.0, 0.0])),
        ];
        let c = Curve::from_records(&recs).unwrap();
        assert!(close(c.area(), 1600.0 + 200.0 * PI, 1e-12));
        assert!(close(c.length(), 120.0 + 20.0 * PI, 1e-12));
        assert!(close(c.end_param(), 4.0, 1e-12));
    }

    #[test]
    fn nurbs_circle_quadrant() {
        // exact rational quadratic quarter circle
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let recs = vec![
            (0, DxfValue::Str("SPLINE".into())),
            (70, DxfValue::Int(8 | 4)),
            (71, DxfValue::Int(2)),
            (40, DxfValue::Real(0.0)),
            (40, DxfValue::Real(0.0)),
            (40, DxfValue::Real(0.0)),
            (40, DxfValue::Real(1.0)),
            (40, DxfValue::Real(1.0)),
            (40, DxfValue::Real(1.0)),
            (41, DxfValue::Real(1.0)),
            (41, DxfValue::Real(w)),
            (41, DxfValue::Real(1.0)),
            (10, DxfValue::Point([1.0, 0.0, 0.0])),
            (10, DxfValue::Point([1.0, 1.0, 0.0])),
            (10, DxfValue::Point([0.0, 1.0, 0.0])),
        ];
        let c = Curve::from_records(&recs).unwrap();
        let p = c.point_at_param(0.5);
        assert!(close(norm(p), 1.0, 1e-12));
        assert!(close(c.length(), PI / 2.0, 1e-9));
    }

    #[test]
    fn boundary_island_and_divider() {
        let mut cs = rect(0.0, 0.0, 100.0, 50.0);
        cs.push(line(60.0, 0.0, 60.0, 50.0));
        cs.push(circle(30.0, 25.0, 10.0));
        let b = find_boundary(&cs, [10.0, 10.0, 0.0]).unwrap();
        assert!(close(b.area, 3000.0 - 100.0 * PI, 1e-9), "{}", b.area);
        assert_eq!(b.rings.len(), 2);
        let b = find_boundary(&cs, [30.0, 25.0, 0.0]).unwrap();
        assert!(close(b.area, 100.0 * PI, 1e-9));
        // circle ring is a polyline with exact bulges
        assert!(b.rings[0].len() <= 4, "{:?}", b.rings[0]);
        let b = find_boundary(&cs, [80.0, 25.0, 0.0]).unwrap();
        assert!(close(b.area, 2000.0, 1e-12));
        assert!(close(b.perimeter, 180.0, 1e-12));
        let b = find_boundary(&cs, [10.0, 10.0, 0.0]).unwrap();
        assert!(close(b.perimeter, 220.0 + 20.0 * PI, 1e-9), "{}", b.perimeter);
        assert!(find_boundary(&cs, [500.0, 500.0, 0.0]).is_none());
    }

    #[test]
    fn boundary_lens_crossing_and_ellipse() {
        let cs = vec![circle(1100.0, 20.0, 10.0), circle(1112.0, 20.0, 10.0)];
        let lens = 200.0 * (0.6f64).acos() - 6.0 * 16.0;
        let b = find_boundary(&cs, [1106.0, 20.0, 0.0]).unwrap();
        assert!(close(b.area, lens, 1e-9), "{}", b.area);
        let b = find_boundary(&cs, [1093.0, 20.0, 0.0]).unwrap();
        assert!(close(b.area, 100.0 * PI - lens, 1e-9));
        // overshooting "#" lines
        let cs = vec![
            line(0.0, 10.0, 40.0, 10.0),
            line(0.0, 30.0, 40.0, 30.0),
            line(10.0, 0.0, 10.0, 40.0),
            line(30.0, 0.0, 30.0, 40.0),
        ];
        let b = find_boundary(&cs, [20.0, 20.0, 0.0]).unwrap();
        assert!(close(b.area, 400.0, 1e-12));
        assert!(find_boundary(&cs, [5.0, 5.0, 0.0]).is_none());
        // ellipse cut by a line through its centre: exact half area
        let cs = vec![ellipse(0.0, 0.0, 20.0, 10.0), line(-30.0, 0.0, 30.0, 0.0)];
        let b = find_boundary(&cs, [0.0, 5.0, 0.0]).unwrap();
        assert!(close(b.area, PI * 100.0, 1e-9), "{}", b.area);
        let b = find_boundary(&vec![ellipse(0.0, 0.0, 20.0, 10.0)], [1.0, 1.0, 0.0]).unwrap();
        assert!(close(b.area, PI * 200.0, 1e-9), "{}", b.area);
    }

    #[test]
    fn boundary_nested_islands_and_bridge() {
        let mut cs = rect(0.0, 0.0, 100.0, 100.0);
        cs.extend(rect(20.0, 20.0, 80.0, 80.0));
        cs.push(circle(50.0, 50.0, 10.0));
        let b = find_boundary(&cs, [10.0, 10.0, 0.0]).unwrap();
        assert!(close(b.area, 6400.0, 1e-12));
        let b = find_boundary(&cs, [30.0, 30.0, 0.0]).unwrap();
        assert!(close(b.area, 3600.0 - 100.0 * PI, 1e-9));
        let mut cs = rect(0.0, 0.0, 100.0, 100.0);
        cs.push(circle(50.0, 50.0, 10.0));
        cs.push(line(0.0, 50.0, 40.0, 50.0));
        let b = find_boundary(&cs, [20.0, 20.0, 0.0]).unwrap();
        assert!(close(b.area, 10000.0 - 100.0 * PI, 1e-9), "{}", b.area);
    }
}
