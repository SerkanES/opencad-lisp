//! Object-model (ActiveX-style) emulation for routines written for other CAD
//! LISP environments:
//!
//! * `vlax-create-object "VBScript.RegExp"` — a regular-expression object with
//!   the `Pattern`, `Global`, `IgnoreCase`, `MultiLine` properties and the
//!   `Replace`, `Test`, `Execute` methods.
//! * Document / ModelSpace / PaperSpace objects and their `Add*` methods
//!   (`vla-AddLine`, `vla-AddCircle`, `vla-AddArc`, `vla-AddPoint`,
//!   `vla-AddText`, `vla-AddMText`, `vla-AddLightWeightPolyline`).
//! * `vlax-3d-point`, `vlax-release-object`, `vlax-object-released-p`,
//!   `:vlax-true` / `:vlax-false` / `actrue` / `acfalse`, `tblobjname`,
//!   `trans`, `vl-filename-mktemp`.
//!
//! The existing `vlax-get-property`, `vlax-put-property`, `vlax-invoke-method`
//! and `vlax-property-available-p` are wrapped: emulated objects are handled
//! here, entities fall through to the previous implementation.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lisp_core::{Env, LispError, Symbol, Value};

use crate::bridge::{CadBridge, DxfValue};

/// Handles of the emulated application objects (entity handles never reach this range).
pub const ACAD_APP: u64 = 1;
pub const ACAD_DOC: u64 = 2;
pub const MODEL_SPACE: u64 = 0x7FFF_FFFF_FF01;
pub const PAPER_SPACE: u64 = 0x7FFF_FFFF_FF02;
const REGEXP_BASE: u64 = 0x7FFF_FFF0_0000;

#[derive(Default, Clone)]
struct RegExpObj {
    pattern: String,
    global: bool,
    ignore_case: bool,
    multiline: bool,
}

#[derive(Default)]
struct ComState {
    regexps: HashMap<u64, RegExpObj>,
    released: std::collections::HashSet<u64>,
    next: u64,
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Nil => false,
        Value::Int(n) => *n != 0,
        Value::Real(r) => *r != 0.0,
        Value::Sym(s) => !s.as_str().eq_ignore_ascii_case(":VLAX-FALSE"),
        _ => true,
    }
}

fn vbool(b: bool) -> Value {
    Value::Sym(Symbol::new(if b { ":VLAX-TRUE" } else { ":VLAX-FALSE" }))
}

fn name_of(v: &Value) -> Result<String, LispError> {
    match v {
        Value::Sym(s) => Ok(s.as_str().to_ascii_uppercase()),
        Value::Str(s) => Ok(s.to_ascii_uppercase()),
        other => Err(LispError::TypeError { expected: "property or method name", actual: other.to_string() }),
    }
}

fn str_arg(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        other => other.to_string(),
    }
}

fn num(v: &Value) -> Result<f64, LispError> {
    match v {
        Value::Int(n) => Ok(*n as f64),
        Value::Real(r) => Ok(*r),
        other => Err(LispError::TypeError { expected: "number", actual: other.to_string() }),
    }
}

fn point(v: &Value) -> Result<[f64; 3], LispError> {
    let items = v.to_vec().unwrap_or_default();
    if items.len() < 2 {
        return Err(LispError::TypeError { expected: "point", actual: v.to_string() });
    }
    Ok([num(&items[0])?, num(&items[1])?, items.get(2).map(num).transpose()?.unwrap_or(0.0)])
}

/// VBScript/JavaScript pattern to the regex crate's syntax: a `{` or `}` that
/// is not part of a `{n}`, `{n,}`, `{n,m}` repeat is a literal character there.
fn translate_pattern(p: &str) -> String {
    let c: Vec<char> = p.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut in_class = false;
    let mut open_quant = false;
    while i < c.len() {
        let ch = c[i];
        if ch == '\\' && i + 1 < c.len() {
            out.push(ch);
            out.push(c[i + 1]);
            i += 2;
            continue;
        }
        if in_class {
            if ch == ']' {
                in_class = false;
            }
            out.push(ch);
        } else if ch == '[' {
            in_class = true;
            out.push(ch);
        } else if ch == '{' {
            let rest: String = c[i + 1..].iter().collect();
            let is_quant = !out.is_empty()
                && rest.find('}').map(|end| {
                    let body = &rest[..end];
                    let mut parts = body.splitn(2, ',');
                    let a = parts.next().unwrap_or("");
                    let b = parts.next();
                    !a.is_empty() && a.chars().all(|d| d.is_ascii_digit()) && b.map(|b| b.chars().all(|d| d.is_ascii_digit())).unwrap_or(true)
                }).unwrap_or(false);
            if is_quant {
                open_quant = true;
                out.push('{');
            } else {
                out.push_str("\\{");
            }
        } else if ch == '}' {
            if open_quant {
                open_quant = false;
                out.push('}');
            } else {
                out.push_str("\\}");
            }
        } else {
            out.push(ch);
        }
        i += 1;
    }
    out
}

fn build_regex(o: &RegExpObj) -> Result<regex::Regex, LispError> {
    regex::RegexBuilder::new(&translate_pattern(&o.pattern))
        .case_insensitive(o.ignore_case)
        .multi_line(o.multiline)
        .build()
        .map_err(|e| LispError::Eval(format!("RegExp pattern error: {e}")))
}

/// VBScript replacement syntax (`$1`, `$&`, `$$`) to the regex crate's.
fn convert_replacement(rep: &str) -> String {
    let mut out = String::new();
    let mut chars = rep.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '$' {
            match chars.peek().copied() {
                Some(d) if d.is_ascii_digit() => {
                    let mut n = String::new();
                    while let Some(&d) = chars.peek() {
                        if d.is_ascii_digit() && n.len() < 2 {
                            n.push(d);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    out.push_str(&format!("${{{n}}}"));
                }
                Some('&') => {
                    chars.next();
                    out.push_str("${0}");
                }
                Some('$') => {
                    chars.next();
                    out.push_str("$$");
                }
                _ => out.push_str("$$"),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn entmake(bridge: &Arc<Mutex<dyn CadBridge>>, rec: Vec<(i16, DxfValue)>) -> Result<Value, LispError> {
    let h = bridge.lock().unwrap().ent_make(&rec).map_err(LispError::Cad)?;
    Ok(Value::VlaObject(h))
}

/// `Add*` methods of a block (ModelSpace / PaperSpace). `args` excludes the object and method name.
fn space_add(bridge: &Arc<Mutex<dyn CadBridge>>, method: &str, args: &[Value]) -> Result<Option<Value>, LispError> {
    let p = |i: usize| -> Result<[f64; 3], LispError> {
        args.get(i).map(point).transpose()?.ok_or(LispError::WrongArgCount { expected: "more arguments", actual: args.len() })
    };
    let n = |i: usize| -> Result<f64, LispError> {
        args.get(i).map(num).transpose()?.ok_or(LispError::WrongArgCount { expected: "more arguments", actual: args.len() })
    };
    let res = match method {
        "ADDLINE" => entmake(bridge, vec![(0, DxfValue::Str("LINE".into())), (10, DxfValue::Point(p(0)?)), (11, DxfValue::Point(p(1)?))])?,
        "ADDCIRCLE" => entmake(bridge, vec![(0, DxfValue::Str("CIRCLE".into())), (10, DxfValue::Point(p(0)?)), (40, DxfValue::Real(n(1)?))])?,
        "ADDARC" => entmake(bridge, vec![
            (0, DxfValue::Str("ARC".into())),
            (10, DxfValue::Point(p(0)?)),
            (40, DxfValue::Real(n(1)?)),
            (50, DxfValue::Real(n(2)?)),
            (51, DxfValue::Real(n(3)?)),
        ])?,
        "ADDPOINT" => entmake(bridge, vec![(0, DxfValue::Str("POINT".into())), (10, DxfValue::Point(p(0)?))])?,
        "ADDTEXT" => entmake(bridge, vec![
            (0, DxfValue::Str("TEXT".into())),
            (1, DxfValue::Str(str_arg(&args[0]))),
            (10, DxfValue::Point(p(1)?)),
            (40, DxfValue::Real(n(2)?)),
        ])?,
        "ADDMTEXT" => {
            let width = n(1).unwrap_or(0.0);
            let text = args.get(2).map(str_arg).unwrap_or_default();
            let height = bridge
                .lock()
                .unwrap()
                .get_var("TEXTSIZE")
                .ok()
                .and_then(|v| match v {
                    DxfValue::Real(r) => Some(r),
                    DxfValue::Int(i) => Some(i as f64),
                    _ => None,
                })
                .filter(|h| *h > 0.0)
                .unwrap_or(2.5);
            entmake(bridge, vec![
                (0, DxfValue::Str("MTEXT".into())),
                (10, DxfValue::Point(p(0)?)),
                (40, DxfValue::Real(height)),
                (41, DxfValue::Real(width)),
                (71, DxfValue::Int(1)),
                (1, DxfValue::Str(text)),
            ])?
        }
        "ADDLIGHTWEIGHTPOLYLINE" => {
            let coords: Vec<f64> = args.first().and_then(|v| v.to_vec()).unwrap_or_default().iter().filter_map(|v| num(v).ok()).collect();
            let mut rec = vec![(0, DxfValue::Str("LWPOLYLINE".into())), (90, DxfValue::Int((coords.len() / 2) as i64)), (70, DxfValue::Int(0))];
            for c in coords.chunks(2) {
                if c.len() == 2 {
                    rec.push((10, DxfValue::Point([c[0], c[1], 0.0])));
                }
            }
            entmake(bridge, rec)?
        }
        _ => return Ok(None),
    };
    Ok(Some(res))
}

/// Keeps the current definition of `name` under `%BASE-<name>` so a wrapper can delegate to it.
fn keep_base(env: &mut Env, name: &str) -> &'static str {
    let alias: &'static str = Box::leak(format!("%BASE-{name}").into_boxed_str());
    if let Some(v) = env.get(&Symbol::new(name)) {
        env.set_local(Symbol::new(alias), v);
    }
    alias
}

fn call_base(alias: &str, args: &[Value], env_rc: &mut std::rc::Rc<std::cell::RefCell<Env>>) -> Result<Value, LispError> {
    let f = env_rc.borrow().get(&Symbol::new(alias));
    match f {
        Some(f) => lisp_core::apply(&f, args, env_rc),
        None => Ok(Value::Nil),
    }
}

pub fn register_com_builtins(env: &mut Env, bridge: Arc<Mutex<dyn CadBridge>>) {
    let state = Arc::new(Mutex::new(ComState { next: 1, ..Default::default() }));

    // constants
    env.set_local(Symbol::new(":VLAX-TRUE"), Value::Sym(Symbol::new(":VLAX-TRUE")));
    env.set_local(Symbol::new(":VLAX-FALSE"), Value::Sym(Symbol::new(":VLAX-FALSE")));
    env.set_local(Symbol::new("ACTRUE"), Value::Int(-1));
    env.set_local(Symbol::new("ACFALSE"), Value::Int(0));
    env.set_local(Symbol::new(":VLAX-NULL"), Value::Nil);

    let st = state.clone();
    env.def_subr("VLAX-CREATE-OBJECT", move |args, _| {
        if args.len() != 1 {
            return Err(LispError::WrongArgCount { expected: "1 (prog-id)", actual: args.len() });
        }
        let progid = str_arg(&args[0]).to_ascii_uppercase();
        if progid.starts_with("VBSCRIPT.REGEXP") {
            let mut s = st.lock().unwrap();
            let h = REGEXP_BASE + s.next;
            s.next += 1;
            s.regexps.insert(h, RegExpObj::default());
            return Ok(Value::VlaObject(h));
        }
        Err(LispError::Cad(format!("COM object \"{}\" is not available in OpenCAD LISP", str_arg(&args[0]))))
    });
    let st = state.clone();
    env.def_subr("VLAX-GET-OR-CREATE-OBJECT", move |args, env_rc| {
        let f = env_rc.borrow().get(&Symbol::new("VLAX-CREATE-OBJECT"));
        let _ = &st;
        match f {
            Some(f) => lisp_core::apply(&f, args, env_rc),
            None => Ok(Value::Nil),
        }
    });

    let st = state.clone();
    env.def_subr("VLAX-RELEASE-OBJECT", move |args, _| {
        if let Some(Value::VlaObject(h)) = args.first() {
            let mut s = st.lock().unwrap();
            s.regexps.remove(h);
            s.released.insert(*h);
        }
        Ok(Value::Int(0))
    });
    let st = state.clone();
    env.def_subr("VLAX-OBJECT-RELEASED-P", move |args, _| {
        Ok(match args.first() {
            Some(Value::VlaObject(h)) => {
                if st.lock().unwrap().released.contains(h) {
                    Value::T
                } else {
                    Value::Nil
                }
            }
            _ => Value::T,
        })
    });

    env.def_subr("VLAX-3D-POINT", |args, _| {
        let p = if args.len() == 1 {
            point(&args[0])?
        } else if args.len() >= 2 {
            [num(&args[0])?, num(&args[1])?, args.get(2).map(num).transpose()?.unwrap_or(0.0)]
        } else {
            return Err(LispError::WrongArgCount { expected: "1 to 3", actual: 0 });
        };
        Ok(Value::from_slice(&[Value::Real(p[0]), Value::Real(p[1]), Value::Real(p[2])]))
    });

    // (trans pt from to [disp]) — drawings use the world coordinate system, so points pass through.
    env.def_subr("TRANS", |args, _| {
        if args.len() < 3 || args.len() > 4 {
            return Err(LispError::WrongArgCount { expected: "3 or 4 (pt from to [disp])", actual: args.len() });
        }
        let p = point(&args[0])?;
        Ok(Value::from_slice(&[Value::Real(p[0]), Value::Real(p[1]), Value::Real(p[2])]))
    });

    // (vl-filename-mktemp [pattern [dir [ext]]])
    env.def_subr("VL-FILENAME-MKTEMP", |args, _| {
        let pattern = match args.first() {
            Some(Value::Str(s)) => s.clone(),
            _ => "$VL~~".to_string(),
        };
        let dir = match args.get(1) {
            Some(Value::Str(s)) if !s.is_empty() => std::path::PathBuf::from(s),
            _ => std::env::temp_dir(),
        };
        let ext = match args.get(2) {
            Some(Value::Str(s)) => s.clone(),
            _ => String::new(),
        };
        let stem = std::path::Path::new(&pattern).file_stem().and_then(|s| s.to_str()).unwrap_or("$VL~~").to_string();
        let ext = if ext.is_empty() {
            std::path::Path::new(&pattern).extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default()
        } else {
            ext
        };
        for i in 1..100_000u32 {
            let cand = dir.join(format!("{stem}{i:03X}{ext}"));
            if !cand.exists() {
                return Ok(Value::Str(cand.to_string_lossy().replace('\\', "/")));
            }
        }
        Ok(Value::Nil)
    });

    // (tblobjname table name) -> ename of the table record, or nil
    let b = bridge.clone();
    env.def_subr("TBLOBJNAME", move |args, _| {
        if args.len() != 2 {
            return Err(LispError::WrongArgCount { expected: "2 (table name)", actual: args.len() });
        }
        let t = str_arg(&args[0]);
        let n = str_arg(&args[1]);
        let rec = b.lock().unwrap().tbl_search(&t, &n);
        Ok(rec
            .and_then(|r| {
                r.iter().find_map(|(c, v)| match (c, v) {
                    (5, DxfValue::Handle(h)) => Some(*h),
                    (5, DxfValue::Str(s)) => u64::from_str_radix(s, 16).ok(),
                    _ => None,
                })
            })
            .map(Value::Ename)
            .unwrap_or(Value::Nil))
    });

    // ---- wrap the object-model functions ------------------------------------
    let prev_get = keep_base(env, "VLAX-GET-PROPERTY");
    let st = state.clone();
    env.def_subr("VLAX-GET-PROPERTY", move |args, env_rc| {
        if args.len() == 2 {
            if let Value::VlaObject(h) = &args[0] {
                let prop = name_of(&args[1])?;
                if let Some(re) = st.lock().unwrap().regexps.get(h).cloned() {
                    return Ok(match prop.as_str() {
                        "PATTERN" => Value::Str(re.pattern),
                        "GLOBAL" => vbool(re.global),
                        "IGNORECASE" => vbool(re.ignore_case),
                        "MULTILINE" => vbool(re.multiline),
                        _ => Value::Nil,
                    });
                }
                match (*h, prop.as_str()) {
                    (ACAD_APP, "ACTIVEDOCUMENT") | (ACAD_DOC, "ACTIVEDOCUMENT") => return Ok(Value::VlaObject(ACAD_DOC)),
                    (ACAD_DOC, "MODELSPACE") => return Ok(Value::VlaObject(MODEL_SPACE)),
                    (ACAD_DOC, "PAPERSPACE") => return Ok(Value::VlaObject(PAPER_SPACE)),
                    (ACAD_DOC, "APPLICATION") | (ACAD_APP, "APPLICATION") => return Ok(Value::VlaObject(ACAD_APP)),
                    (MODEL_SPACE | PAPER_SPACE, _) => return Ok(Value::Nil),
                    _ => {}
                }
                if prop == "MTEXTATTRIBUTE" {
                    return Ok(vbool(false));
                }
            }
        }
        call_base(prev_get, args, env_rc)
    });

    let prev_put = keep_base(env, "VLAX-PUT-PROPERTY");
    let st = state.clone();
    env.def_subr("VLAX-PUT-PROPERTY", move |args, env_rc| {
        if args.len() == 3 {
            if let Value::VlaObject(h) = &args[0] {
                let mut s = st.lock().unwrap();
                if let Some(re) = s.regexps.get_mut(h) {
                    match name_of(&args[1])?.as_str() {
                        "PATTERN" => re.pattern = str_arg(&args[2]),
                        "GLOBAL" => re.global = truthy(&args[2]),
                        "IGNORECASE" => re.ignore_case = truthy(&args[2]),
                        "MULTILINE" => re.multiline = truthy(&args[2]),
                        _ => {}
                    }
                    return Ok(Value::Nil);
                }
            }
        }
        call_base(prev_put, args, env_rc)
    });

    let prev_invoke = keep_base(env, "VLAX-INVOKE-METHOD");
    let st = state.clone();
    let b = bridge.clone();
    let invoke = move |args: &[Value], env_rc: &mut std::rc::Rc<std::cell::RefCell<Env>>| -> Result<Value, LispError> {
        if args.len() >= 2 {
            if let Value::VlaObject(h) = &args[0] {
                let method = name_of(&args[1])?;
                let rest = &args[2..];
                let re = st.lock().unwrap().regexps.get(h).cloned();
                if let Some(re) = re {
                    let rx = build_regex(&re)?;
                    let text = rest.first().map(str_arg).unwrap_or_default();
                    return Ok(match method.as_str() {
                        "TEST" => vbool(rx.is_match(&text)),
                        "REPLACE" => {
                            let rep = convert_replacement(&rest.get(1).map(str_arg).unwrap_or_default());
                            Value::Str(if re.global { rx.replace_all(&text, rep.as_str()).into_owned() } else { rx.replace(&text, rep.as_str()).into_owned() })
                        }
                        // matches as a list of (value index length)
                        "EXECUTE" => {
                            let items: Vec<Value> = rx
                                .find_iter(&text)
                                .take(if re.global { usize::MAX } else { 1 })
                                .map(|m| Value::from_slice(&[Value::Str(m.as_str().to_string()), Value::Int(m.start() as i64), Value::Int(m.as_str().len() as i64)]))
                                .collect();
                            Value::from_slice(&items)
                        }
                        _ => Value::Nil,
                    });
                }
                if *h == MODEL_SPACE || *h == PAPER_SPACE {
                    if let Some(v) = space_add(&b, &method, rest)? {
                        return Ok(v);
                    }
                }
            }
        }
        call_base(prev_invoke, args, env_rc)
    };
    let invoke = Arc::new(invoke);
    let inv = invoke.clone();
    env.def_subr("VLAX-INVOKE-METHOD", move |args, env_rc| inv(args, env_rc));
    let inv = invoke.clone();
    env.def_subr("VLAX-INVOKE", move |args, env_rc| inv(args, env_rc));

    for m in ["ADDLINE", "ADDCIRCLE", "ADDARC", "ADDPOINT", "ADDTEXT", "ADDMTEXT", "ADDLIGHTWEIGHTPOLYLINE"] {
        let name: &'static str = Box::leak(format!("VLA-{m}").into_boxed_str());
        let inv = invoke.clone();
        env.def_subr(name, move |args, env_rc| {
            if args.is_empty() {
                return Err(LispError::WrongArgCount { expected: "at least 1 (space ...)", actual: 0 });
            }
            let mut full = vec![args[0].clone(), Value::Str(m.to_string())];
            full.extend_from_slice(&args[1..]);
            inv(&full, env_rc)
        });
    }

    let prev_avail = keep_base(env, "VLAX-PROPERTY-AVAILABLE-P");
    let st = state.clone();
    env.def_subr("VLAX-PROPERTY-AVAILABLE-P", move |args, env_rc| {
        if let (Some(Value::VlaObject(h)), Some(p)) = (args.first(), args.get(1)) {
            let prop = name_of(p)?;
            if st.lock().unwrap().regexps.contains_key(h) {
                return Ok(if matches!(prop.as_str(), "PATTERN" | "GLOBAL" | "IGNORECASE" | "MULTILINE") { Value::T } else { Value::Nil });
            }
            if prop == "MTEXTATTRIBUTE" {
                return Ok(Value::Nil);
            }
        }
        call_base(prev_avail, args, env_rc)
    });

    env.def_subr("VLA-GET-MTEXTATTRIBUTE", |_args, _| Ok(vbool(false)));
    env.def_subr("VLA-GET-MODELSPACE", |_args, _| Ok(Value::VlaObject(MODEL_SPACE)));
    env.def_subr("VLA-GET-PAPERSPACE", |_args, _| Ok(Value::VlaObject(PAPER_SPACE)));
    env.def_subr("VLA-GET-ACTIVEDOCUMENT", |_args, _| Ok(Value::VlaObject(ACAD_DOC)));
}

#[cfg(test)]
mod tests {
    use super::convert_replacement;

    #[test]
    fn literal_braces_in_patterns() {
        assert_eq!(super::translate_pattern(r"[\\]({)|{"), r"[\\](\{)|\{");
        assert_eq!(super::translate_pattern("a{2,3}"), "a{2,3}");
        assert_eq!(super::translate_pattern(r"[\\](})|}"), r"[\\](\})|\}");
        assert!(regex::Regex::new(&super::translate_pattern(r"\\(\\S)|[\\](})|}")).is_ok());
    }

    #[test]
    fn replacement_syntax() {
        assert_eq!(convert_replacement("$1$2/$3"), "${1}${2}/${3}");
        assert_eq!(convert_replacement("a$&b"), "a${0}b");
        assert_eq!(convert_replacement("$$"), "$$");
    }
}
