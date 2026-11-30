//! LISP-level tests for curve queries, BPOLY / OC-BOUNDARY and entget lists.
use std::sync::{Arc, Mutex};

use lisp_cad::{create_cad_env, MockCadBridge};
use lisp_core::{eval_str, Value};

fn setup() -> std::rc::Rc<std::cell::RefCell<lisp_core::Env>> {
    let mock = Arc::new(Mutex::new(MockCadBridge::new()));
    create_cad_env(mock)
}

fn real(env: &mut std::rc::Rc<std::cell::RefCell<lisp_core::Env>>, src: &str) -> f64 {
    match eval_str(src, env).unwrap_or_else(|e| panic!("{src}: {e}")) {
        Value::Real(r) => r,
        Value::Int(n) => n as f64,
        other => panic!("{src} => {other}"),
    }
}

fn line(env: &mut std::rc::Rc<std::cell::RefCell<lisp_core::Env>>, a: (f64, f64), b: (f64, f64)) {
    eval_str(
        &format!("(entmake '((0 . \"LINE\") (10 {} {} 0.0) (11 {} {} 0.0)))", a.0, a.1, b.0, b.1),
        env,
    )
    .unwrap();
}

#[test]
fn boundary_area_from_lines_and_circle() {
    let mut env = setup();
    line(&mut env, (0.0, 0.0), (100.0, 0.0));
    line(&mut env, (100.0, 0.0), (100.0, 50.0));
    line(&mut env, (100.0, 50.0), (0.0, 50.0));
    line(&mut env, (0.0, 50.0), (0.0, 0.0));
    line(&mut env, (60.0, 0.0), (60.0, 50.0));
    eval_str("(entmake '((0 . \"CIRCLE\") (10 30.0 25.0 0.0) (40 . 10.0)))", &mut env).unwrap();

    let a = real(&mut env, "(oc-area-at '(10 10))");
    assert!((a - (3000.0 - 100.0 * std::f64::consts::PI)).abs() < 1e-8, "{a}");
    let a = real(&mut env, "(car (oc-boundary '(80 25)))");
    assert!((a - 2000.0).abs() < 1e-9);
    assert_eq!(eval_str("(oc-area-at '(500 500))", &mut env).unwrap(), Value::Nil);

    // BPOLY creates closed polylines and returns the outer one
    eval_str("(setq bp (bpoly '(10 10)))", &mut env).unwrap();
    assert_eq!(eval_str("(cdr (assoc 0 (entget bp)))", &mut env).unwrap(), Value::Str("LWPOLYLINE".into()));
    let a = real(&mut env, "(vlax-curve-getArea bp)");
    assert!((a - 3000.0).abs() < 1e-9, "{a}");
    let a = real(&mut env, "(vla-get-Area (vlax-ename->vla-object bp))");
    assert!((a - 3000.0).abs() < 1e-9, "{a}");
}

#[test]
fn entget_starts_with_ename_and_roundtrips() {
    let mut env = setup();
    line(&mut env, (0.0, 0.0), (3.0, 4.0));
    eval_str("(setq e (entlast) d (entget e))", &mut env).unwrap();
    assert_eq!(eval_str("(eq (cdr (assoc -1 d)) e)", &mut env).unwrap(), Value::T);
    assert_eq!(eval_str("(type (cdr (assoc -1 d)))", &mut env).unwrap(), Value::Sym(lisp_core::Symbol::new("ENAME")));
    let len = real(&mut env, "(vlax-curve-getDistAtParam e (vlax-curve-getEndParam e))");
    assert!((len - 5.0).abs() < 1e-12);
    assert_eq!(eval_str("(vla-get-ObjectName (vlax-ename->vla-object e))", &mut env).unwrap(), Value::Str("AcDbLine".into()));
}

#[test]
fn ellipse_and_arc_queries() {
    let mut env = setup();
    eval_str(
        "(entmake '((0 . \"ELLIPSE\") (10 0.0 0.0 0.0) (11 20.0 0.0 0.0) (40 . 0.5) (41 . 0.0) (42 . 6.283185307179586)))",
        &mut env,
    )
    .unwrap();
    eval_str("(setq el (entlast))", &mut env).unwrap();
    let a = real(&mut env, "(vlax-curve-getArea el)");
    assert!((a - 200.0 * std::f64::consts::PI).abs() < 1e-8, "{a}");
    assert_eq!(eval_str("(vlax-curve-isClosed el)", &mut env).unwrap(), Value::T);
    let y = real(&mut env, "(cadr (vlax-curve-getPointAtParam el (/ pi 2)))");
    assert!((y - 10.0).abs() < 1e-12);
    // arc angles are radians in entity lists
    eval_str("(entmake (list '(0 . \"ARC\") '(10 0.0 0.0 0.0) '(40 . 10.0) (cons 50 0.0) (cons 51 pi)))", &mut env).unwrap();
    let l = real(&mut env, "(vlax-curve-getDistAtParam (entlast) pi)");
    assert!((l - 10.0 * std::f64::consts::PI).abs() < 1e-9, "{l}");
    assert_eq!(eval_str("(vlax-curve-getPointAtParam (entlast) 4.0)", &mut env).unwrap(), Value::Nil);
}

#[test]
fn highlight_returns_area_and_perimeter() {
    let mut env = setup();
    line(&mut env, (0.0, 0.0), (100.0, 0.0));
    line(&mut env, (100.0, 0.0), (100.0, 50.0));
    line(&mut env, (100.0, 50.0), (0.0, 50.0));
    line(&mut env, (0.0, 50.0), (0.0, 0.0));
    eval_str("(entmake '((0 . \"CIRCLE\") (10 30.0 25.0 0.0) (40 . 10.0)))", &mut env).unwrap();
    let a = real(&mut env, "(car (oc-highlight '(10 10)))");
    assert!((a - (5000.0 - 100.0 * std::f64::consts::PI)).abs() < 1e-8, "{a}");
    let p = real(&mut env, "(cadr (oc-highlight '(10 10)))");
    assert!((p - (300.0 + 20.0 * std::f64::consts::PI)).abs() < 1e-8, "{p}");
    assert_eq!(eval_str("(oc-highlight nil)", &mut env).unwrap(), Value::Nil);
    assert_eq!(eval_str("(oc-highlight '(500 500))", &mut env).unwrap(), Value::Nil);
    assert_eq!(eval_str("(grdraw '(0 0) '(10 10) 1)", &mut env).unwrap(), Value::Nil);
    assert_eq!(eval_str("(grvecs '(2 (0 0) (5 5) (5 5) (9 0)))", &mut env).unwrap(), Value::Nil);
    assert_eq!(eval_str("(redraw)", &mut env).unwrap(), Value::Nil);
}

#[test]
fn ring_shapes_split_lines_and_arcs() {
    use lisp_cad::bridge::OverlayShape;
    // square with one semicircular side
    let ring = vec![[0.0, 0.0, 0.0], [10.0, 0.0, 1.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]];
    let shapes = lisp_cad::geom_builtins::ring_shapes(&ring);
    let arcs = shapes.iter().filter(|s| matches!(s, OverlayShape::Arc { .. })).count();
    assert_eq!(arcs, 1);
    if let Some(OverlayShape::Arc { radius, start, end, .. }) = shapes.iter().find(|s| matches!(s, OverlayShape::Arc { .. })) {
        assert!((radius - 5.0).abs() < 1e-12);
        assert!(((end - start) - std::f64::consts::PI).abs() < 1e-12);
    }
}
