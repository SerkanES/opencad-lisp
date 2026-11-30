//! DCL (dialog control language) support.
//!
//! `load_dialog` parses `.dcl` files (with user prototypes such as
//! `_button : image_button { ... }`), `new_dialog` / `start_dialog` turn a
//! dialog definition into a native host dialog, and the tile functions
//! (`action_tile`, `set_tile`, `get_tile`, `mode_tile`, `done_dialog`, list and
//! image functions) behave as DCL programs expect. Action expressions run with
//! `$key`, `$value`, `$reason` and `$data` bound.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lisp_core::{Env, LispError, Symbol, Value};

use crate::bridge::CadBridge;
use crate::ui_types::{DialogActionResponse, DialogControl, DialogDef, DialogEvent, DialogResponse, DialogRow, DialogValue};

#[derive(Debug, Clone, Default)]
pub struct Tile {
    pub kind: String,
    pub attrs: HashMap<String, String>,
    pub children: Vec<Tile>,
}

impl Tile {
    fn attr(&self, k: &str) -> Option<&str> {
        self.attrs.get(k).map(|s| s.as_str())
    }
    fn key(&self) -> Option<String> {
        self.attr("key").map(|s| s.to_string())
    }
    fn label(&self) -> String {
        self.attr("label").unwrap_or("").to_string()
    }
    fn is_true(&self, k: &str) -> bool {
        self.attr(k).map(|v| v.eq_ignore_ascii_case("true")).unwrap_or(false)
    }
}

// ───────────────────────────── parser ─────────────────────────────

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Num(String),
    Colon,
    LBrace,
    RBrace,
    Eq,
    Semi,
}

fn tokenize(src: &str) -> Vec<Tok> {
    let c: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if ch == '/' && c.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < c.len() && !(c[i] == '*' && c[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else if ch == '"' {
            i += 1;
            let mut s = String::new();
            while i < c.len() && c[i] != '"' {
                if c[i] == '\\' && i + 1 < c.len() {
                    i += 1;
                    s.push(match c[i] {
                        'n' => '\n',
                        't' => '\t',
                        other => other,
                    });
                } else {
                    s.push(c[i]);
                }
                i += 1;
            }
            i += 1;
            out.push(Tok::Str(s));
        } else if ch == ':' {
            out.push(Tok::Colon);
            i += 1;
        } else if ch == '{' {
            out.push(Tok::LBrace);
            i += 1;
        } else if ch == '}' {
            out.push(Tok::RBrace);
            i += 1;
        } else if ch == '=' {
            out.push(Tok::Eq);
            i += 1;
        } else if ch == ';' {
            out.push(Tok::Semi);
            i += 1;
        } else if ch.is_ascii_digit() || ch == '-' || ch == '.' {
            let mut s = String::new();
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '.' || c[i] == '-') {
                s.push(c[i]);
                i += 1;
            }
            out.push(Tok::Num(s));
        } else if ch.is_alphanumeric() || ch == '_' || ch == '@' || ch == '$' {
            let mut s = String::new();
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '@' || c[i] == '$' || c[i] == '.') {
                s.push(c[i]);
                i += 1;
            }
            out.push(Tok::Ident(s));
        } else {
            i += 1;
        }
    }
    out
}

/// Predefined tiles available in every DCL file.
fn builtin_tile(name: &str) -> Option<Tile> {
    let button = |key: &str, label: &str, extra: &[(&str, &str)]| {
        let mut t = Tile { kind: "button".into(), ..Default::default() };
        t.attrs.insert("key".into(), key.into());
        t.attrs.insert("label".into(), label.into());
        for (k, v) in extra {
            t.attrs.insert((*k).into(), (*v).into());
        }
        t
    };
    let row = |children: Vec<Tile>| Tile { kind: "row".into(), attrs: HashMap::new(), children };
    Some(match name.to_ascii_lowercase().as_str() {
        "ok_only" => row(vec![button("accept", "OK", &[("is_default", "true")])]),
        "ok_cancel" => row(vec![button("accept", "OK", &[("is_default", "true")]), button("cancel", "Cancel", &[("is_cancel", "true")])]),
        "ok_cancel_help" | "ok_cancel_help_info" | "ok_cancel_help_errtile" => row(vec![
            button("accept", "OK", &[("is_default", "true")]),
            button("cancel", "Cancel", &[("is_cancel", "true")]),
            button("help", "Help...", &[]),
        ]),
        "errtile" => {
            let mut t = Tile { kind: "text".into(), ..Default::default() };
            t.attrs.insert("key".into(), "error".into());
            t
        }
        "spacer" | "spacer_0" | "spacer_1" => Tile { kind: "spacer".into(), ..Default::default() },
        "default_button" | "retirement_button" => Tile { kind: "button".into(), ..Default::default() },
        _ => return None,
    })
}

const BASE_TILES: &[&str] = &[
    "dialog", "row", "column", "boxed_row", "boxed_column", "radio_row", "radio_column",
    "boxed_radio_row", "boxed_radio_column", "concatenation", "paragraph", "button",
    "image_button", "edit_box", "list_box", "popup_list", "toggle", "radio_button", "text",
    "text_part", "slider", "image", "spacer", "spacer_0", "spacer_1",
];

struct Parser<'a> {
    t: &'a [Tok],
    i: usize,
    defs: &'a HashMap<String, Tile>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.t.get(self.i).cloned();
        self.i += 1;
        t
    }

    /// Resolve a tile type/prototype name to a base tile.
    fn base(&self, name: &str) -> Tile {
        let lower = name.to_ascii_lowercase();
        if let Some(t) = self.defs.get(&lower) {
            return t.clone();
        }
        if let Some(t) = builtin_tile(&lower) {
            return t;
        }
        Tile { kind: if BASE_TILES.contains(&lower.as_str()) { lower } else { "text".into() }, ..Default::default() }
    }

    /// Parses `{ attr = v; : child { } ref; }` into `tile`.
    fn body(&mut self, tile: &mut Tile) {
        if self.peek() != Some(&Tok::LBrace) {
            return;
        }
        self.next();
        while let Some(tok) = self.peek().cloned() {
            match tok {
                Tok::RBrace => {
                    self.next();
                    return;
                }
                Tok::Colon => {
                    self.next();
                    let name = match self.next() {
                        Some(Tok::Ident(n)) => n,
                        _ => continue,
                    };
                    let mut child = self.base(&name);
                    self.body(&mut child);
                    tile.children.push(child);
                }
                Tok::Ident(name) => {
                    self.next();
                    match self.peek() {
                        Some(Tok::Eq) => {
                            self.next();
                            let v = match self.next() {
                                Some(Tok::Str(s)) | Some(Tok::Num(s)) | Some(Tok::Ident(s)) => s,
                                _ => String::new(),
                            };
                            if self.peek() == Some(&Tok::Semi) {
                                self.next();
                            }
                            tile.attrs.insert(name.to_ascii_lowercase(), v);
                        }
                        Some(Tok::Semi) => {
                            self.next();
                            tile.children.push(self.base(&name));
                        }
                        _ => {}
                    }
                }
                _ => {
                    self.next();
                }
            }
        }
    }
}

/// Parses a DCL source into named definitions (dialogs and prototypes).
pub fn parse_dcl(src: &str) -> HashMap<String, Tile> {
    let toks = tokenize(src);
    let mut defs: HashMap<String, Tile> = HashMap::new();
    let mut i = 0;
    while i < toks.len() {
        // name : base { ... }
        if let (Some(Tok::Ident(name)), Some(Tok::Colon), Some(Tok::Ident(base))) = (toks.get(i), toks.get(i + 1), toks.get(i + 2)) {
            let (name, base) = (name.clone(), base.clone());
            let mut p = Parser { t: &toks, i: i + 3, defs: &defs };
            let mut tile = p.base(&base);
            p.body(&mut tile);
            let end = p.i;
            defs.insert(name.to_ascii_lowercase(), tile);
            i = end;
        } else {
            i += 1;
        }
    }
    defs
}

// ───────────────────────────── runtime state ─────────────────────────────

#[derive(Default)]
struct Active {
    tile: Tile,
    values: HashMap<String, String>,
    actions: HashMap<String, String>,
    lists: HashMap<String, Vec<String>>,
    enabled: HashMap<String, bool>,
    client: HashMap<String, String>,
    images: HashMap<String, Vec<(f64, f64, f64, f64, i64)>>,
    done: Option<i64>,
    running: bool,
    changes: HashMap<String, DialogValue>,
}

#[derive(Default)]
struct DclState {
    files: HashMap<i64, HashMap<String, Tile>>,
    next_id: i64,
    stack: Vec<Active>,
    list_build: Option<(String, i64, Vec<String>)>,
    image_key: Option<String>,
}

fn walk<'a>(t: &'a Tile, out: &mut Vec<&'a Tile>) {
    out.push(t);
    for c in &t.children {
        walk(c, out);
    }
}

fn find<'a>(t: &'a Tile, key: &str) -> Option<&'a Tile> {
    let mut all = Vec::new();
    walk(t, &mut all);
    all.into_iter().find(|x| x.key().as_deref() == Some(key))
}

fn str_of(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Nil => String::new(),
        other => other.to_string(),
    }
}

fn int_of(v: &Value) -> i64 {
    match v {
        Value::Int(n) => *n,
        Value::Real(r) => *r as i64,
        Value::Str(s) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// DCL string value of a host control value.
fn dcl_value(v: &DialogValue) -> String {
    match v {
        DialogValue::Text(s) | DialogValue::FilePath(s) => s.clone(),
        DialogValue::Number(n) => {
            if n.fract() == 0.0 {
                format!("{}", *n as i64)
            } else {
                format!("{n}")
            }
        }
        DialogValue::Bool(b) => if *b { "1".into() } else { "0".into() },
        DialogValue::Choice { index, .. } => index.to_string(),
        DialogValue::ChoiceOptions { selected_index, .. } => selected_index.to_string(),
        _ => String::new(),
    }
}

fn aci_hex(c: i64) -> &'static str {
    match c {
        1 => "#ff2020",
        2 => "#ffff20",
        3 => "#20ff20",
        4 => "#20ffff",
        5 => "#3060ff",
        6 => "#ff20ff",
        0 | 250..=255 => "#202020",
        _ => "#e0e0e0",
    }
}

/// Builds a native control for a DCL tile; `None` for tiles with no visual (spacers, hidden buttons).
fn control(a: &Active, t: &Tile, skip: &[String]) -> Option<DialogControl> {
    let key = t.key().unwrap_or_default();
    if !key.is_empty() && skip.contains(&key) {
        return None;
    }
    let value = a.values.get(&key).cloned().or_else(|| t.attr("value").map(|s| s.to_string())).unwrap_or_default();
    let children = |a: &Active| -> Vec<DialogControl> { t.children.iter().filter_map(|c| control(a, c, skip)).collect() };
    match t.kind.as_str() {
        "row" | "boxed_row" | "radio_row" | "boxed_radio_row" | "concatenation" => {
            let mut cs = children(a);
            if cs.is_empty() {
                return None;
            }
            if t.kind.starts_with("boxed") && !t.label().is_empty() {
                return Some(DialogControl::Column {
                    controls: vec![DialogControl::Label { id: format!("{key}__title"), text: t.label(), align_h: None }, DialogControl::Row { controls: std::mem::take(&mut cs), align_h: None, align_v: None }],
                    align_h: None,
                    align_v: None,
                });
            }
            Some(DialogControl::Row { controls: cs, align_h: None, align_v: None })
        }
        "column" | "boxed_column" | "radio_column" | "boxed_radio_column" | "paragraph" | "dialog" => {
            let mut cs = children(a);
            if t.kind.starts_with("boxed") && !t.label().is_empty() {
                cs.insert(0, DialogControl::Label { id: format!("{key}__title"), text: t.label(), align_h: None });
            }
            if cs.is_empty() {
                return None;
            }
            Some(DialogControl::Column { controls: cs, align_h: None, align_v: None })
        }
        "button" | "image_button" => {
            let label = if t.label().is_empty() { key.clone() } else { t.label() };
            if label.is_empty() {
                return None;
            }
            let width = t.attr("width").and_then(|w| w.parse::<f32>().ok()).map(|w| w * 8.0);
            Some(DialogControl::Button { id: key.clone(), label, action: Some(key), align_h: None, width })
        }
        "edit_box" => Some(DialogControl::Text { id: key, label: t.label(), default: value }),
        "list_box" | "popup_list" => {
            let options = a.lists.get(&key).cloned().unwrap_or_else(|| t.attr("list").map(|l| l.split('\n').map(|s| s.to_string()).collect()).unwrap_or_default());
            let idx = value.split_whitespace().next().and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
            Some(DialogControl::Choice { id: key, label: t.label(), options, default_index: idx })
        }
        "toggle" | "radio_button" => Some(DialogControl::Checkbox { id: key, label: t.label(), default: value.trim() == "1" }),
        "slider" => Some(DialogControl::Number {
            id: key,
            label: t.label(),
            default: value.parse().unwrap_or(0.0),
            min: t.attr("min_value").and_then(|v| v.parse().ok()),
            max: t.attr("max_value").and_then(|v| v.parse().ok()),
            step: t.attr("small_increment").and_then(|v| v.parse().ok()),
        }),
        "text" | "text_part" => {
            let text = if !value.is_empty() { value } else { t.label() };
            if key.is_empty() {
                if text.is_empty() {
                    None
                } else {
                    Some(DialogControl::InfoText { text, align_h: None })
                }
            } else {
                Some(DialogControl::Label { id: key, text, align_h: None })
            }
        }
        "image" => {
            let vecs = a.images.get(&key)?;
            let (w, h) = (t.attr("width").and_then(|v| v.parse::<f64>().ok()).unwrap_or(10.0) * 8.0, t.attr("height").and_then(|v| v.parse::<f64>().ok()).unwrap_or(5.0) * 16.0);
            let mut svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}' viewBox='0 0 {w} {h}'>");
            for (x1, y1, x2, y2, c) in vecs {
                svg.push_str(&format!("<line x1='{x1}' y1='{y1}' x2='{x2}' y2='{y2}' stroke='{}' stroke-width='1'/>", aci_hex(*c)));
            }
            svg.push_str("</svg>");
            Some(DialogControl::Svg { id: key, svg, height: Some(h as f32) })
        }
        _ => None,
    }
}

fn dialog_def(a: &Active) -> DialogDef {
    let mut all = Vec::new();
    walk(&a.tile, &mut all);
    let is_button = |t: &&Tile| t.kind == "button" || t.kind == "image_button";
    let accept = all.iter().find(|t| is_button(t) && (t.key().as_deref() == Some("accept") || t.is_true("is_default")));
    let cancel = all.iter().find(|t| is_button(t) && (t.key().as_deref() == Some("cancel") || t.is_true("is_cancel")));
    let mut skip = Vec::new();
    let mut def = DialogDef::new(a.values.get(a.tile.key().as_deref().unwrap_or("\u{0}")).cloned().unwrap_or_else(|| a.tile.label()));
    if let Some(t) = accept {
        def.submit_label = if t.label().is_empty() { "OK".into() } else { t.label() };
        if let Some(k) = t.key() {
            skip.push(k);
        }
    }
    if let Some(t) = cancel {
        def.cancel_label = if t.label().is_empty() { "Cancel".into() } else { t.label() };
        if let Some(k) = t.key() {
            skip.push(k);
        }
    }
    for c in &a.tile.children {
        if let Some(ctrl) = control(a, c, &skip) {
            def.rows.push(DialogRow::single(ctrl));
        }
    }
    def
}

fn bind(env: &mut std::rc::Rc<std::cell::RefCell<Env>>, name: &str, v: Value) {
    Env::setq(env, Symbol::new(name), v);
}

pub fn register_dcl_builtins(env: &mut Env, bridge: Arc<Mutex<dyn CadBridge>>) {
    let state = Arc::new(Mutex::new(DclState { next_id: 1, ..Default::default() }));

    let st = state.clone();
    env.def_subr("LOAD_DIALOG", move |args, _| {
        let file = args.first().map(str_of).unwrap_or_default();
        let mut cands = vec![file.clone()];
        if !file.to_ascii_lowercase().ends_with(".dcl") {
            cands.push(format!("{file}.dcl"));
        }
        for c in cands {
            if let Ok(bytes) = std::fs::read(&c) {
                let src = String::from_utf8(bytes.clone()).unwrap_or_else(|_| bytes.iter().map(|&b| b as char).collect());
                let defs = parse_dcl(&src);
                let mut s = st.lock().unwrap();
                let id = s.next_id;
                s.next_id += 1;
                s.files.insert(id, defs);
                return Ok(Value::Int(id));
            }
        }
        Ok(Value::Int(-1))
    });

    let st = state.clone();
    env.def_subr("UNLOAD_DIALOG", move |args, _| {
        if let Some(v) = args.first() {
            st.lock().unwrap().files.remove(&int_of(v));
        }
        Ok(Value::Nil)
    });

    let st = state.clone();
    env.def_subr("NEW_DIALOG", move |args, _| {
        if args.len() < 2 {
            return Err(LispError::WrongArgCount { expected: "2 to 4 (name id [action [pt]])", actual: args.len() });
        }
        let name = str_of(&args[0]).to_ascii_lowercase();
        let id = int_of(&args[1]);
        let mut s = st.lock().unwrap();
        let Some(tile) = s.files.get(&id).and_then(|d| d.get(&name)).cloned() else { return Ok(Value::Nil) };
        if tile.kind != "dialog" {
            return Ok(Value::Nil);
        }
        let mut a = Active { tile, ..Default::default() };
        let mut all = Vec::new();
        walk(&a.tile, &mut all);
        for t in all {
            if let (Some(k), Some(v)) = (t.key(), t.attr("value")) {
                a.values.insert(k, v.to_string());
            }
        }
        if let Some(def_action) = args.get(2) {
            let s = str_of(def_action);
            if !s.is_empty() {
                a.actions.insert("\u{0}default".into(), s);
            }
        }
        s.stack.push(a);
        Ok(Value::T)
    });

    let st = state.clone();
    env.def_subr("ACTION_TILE", move |args, _| {
        if args.len() != 2 {
            return Err(LispError::WrongArgCount { expected: "2 (key action)", actual: args.len() });
        }
        if let Some(a) = st.lock().unwrap().stack.last_mut() {
            a.actions.insert(str_of(&args[0]), str_of(&args[1]));
        }
        Ok(Value::T)
    });

    let st = state.clone();
    env.def_subr("SET_TILE", move |args, _| {
        if args.len() != 2 {
            return Err(LispError::WrongArgCount { expected: "2 (key value)", actual: args.len() });
        }
        let (k, v) = (str_of(&args[0]), str_of(&args[1]));
        if let Some(a) = st.lock().unwrap().stack.last_mut() {
            a.values.insert(k.clone(), v.clone());
            if a.running {
                let kind = find(&a.tile, &k).map(|t| t.kind.clone()).unwrap_or_default();
                let dv = match kind.as_str() {
                    "toggle" | "radio_button" => DialogValue::Bool(v.trim() == "1"),
                    "list_box" | "popup_list" => {
                        let idx = v.split_whitespace().next().and_then(|x| x.parse().ok()).unwrap_or(0);
                        let text = a.lists.get(&k).and_then(|l| l.get(idx)).cloned().unwrap_or_default();
                        DialogValue::Choice { index: idx, text }
                    }
                    "slider" => DialogValue::Number(v.parse().unwrap_or(0.0)),
                    _ => DialogValue::Text(v.clone()),
                };
                a.changes.insert(k, dv);
            }
        }
        Ok(Value::Str(v))
    });

    let st = state.clone();
    env.def_subr("GET_TILE", move |args, _| {
        let k = args.first().map(str_of).unwrap_or_default();
        let s = st.lock().unwrap();
        Ok(s.stack.last().and_then(|a| a.values.get(&k).cloned()).map(Value::Str).unwrap_or(Value::Str(String::new())))
    });

    let st = state.clone();
    env.def_subr("GET_ATTR", move |args, _| {
        let k = args.first().map(str_of).unwrap_or_default();
        let at = args.get(1).map(str_of).unwrap_or_default().to_ascii_lowercase();
        let s = st.lock().unwrap();
        Ok(s.stack.last().and_then(|a| find(&a.tile, &k).and_then(|t| t.attr(&at).map(|v| v.to_string()))).map(Value::Str).unwrap_or(Value::Nil))
    });

    let st = state.clone();
    env.def_subr("MODE_TILE", move |args, _| {
        let k = args.first().map(str_of).unwrap_or_default();
        let m = args.get(1).map(int_of).unwrap_or(0);
        if let Some(a) = st.lock().unwrap().stack.last_mut() {
            match m {
                0 | 1 => {
                    a.enabled.insert(k.clone(), m == 0);
                    if a.running {
                        a.changes.insert(k, DialogValue::Enabled(m == 0));
                    }
                }
                4 => {
                    let cur = *a.enabled.get(&k).unwrap_or(&true);
                    a.enabled.insert(k.clone(), !cur);
                    if a.running {
                        a.changes.insert(k, DialogValue::Enabled(!cur));
                    }
                }
                _ => {}
            }
        }
        Ok(Value::Nil)
    });

    let st = state.clone();
    env.def_subr("CLIENT_DATA_TILE", move |args, _| {
        if let Some(a) = st.lock().unwrap().stack.last_mut() {
            a.client.insert(args.first().map(str_of).unwrap_or_default(), args.get(1).map(str_of).unwrap_or_default());
        }
        Ok(Value::Nil)
    });

    let st = state.clone();
    env.def_subr("START_LIST", move |args, _| {
        let k = args.first().map(str_of).unwrap_or_default();
        let op = args.get(1).map(int_of).unwrap_or(3);
        let mut s = st.lock().unwrap();
        let existing = s.stack.last().and_then(|a| a.lists.get(&k).cloned()).unwrap_or_default();
        s.list_build = Some((k.clone(), op, if op == 3 { Vec::new() } else { existing }));
        Ok(Value::Str(k))
    });
    let st = state.clone();
    env.def_subr("ADD_LIST", move |args, _| {
        let item = args.first().map(str_of).unwrap_or_default();
        if let Some((_, _, l)) = st.lock().unwrap().list_build.as_mut() {
            l.push(item.clone());
        }
        Ok(Value::Str(item))
    });
    let st = state.clone();
    env.def_subr("END_LIST", move |_args, _| {
        let mut s = st.lock().unwrap();
        if let Some((k, _, l)) = s.list_build.take() {
            if let Some(a) = s.stack.last_mut() {
                if a.running {
                    let idx = a.values.get(&k).and_then(|v| v.split_whitespace().next()?.parse().ok()).unwrap_or(0);
                    a.changes.insert(k.clone(), DialogValue::ChoiceOptions { options: l.clone(), selected_index: idx });
                }
                a.lists.insert(k, l);
            }
        }
        Ok(Value::Nil)
    });

    let st = state.clone();
    env.def_subr("START_IMAGE", move |args, _| {
        let k = args.first().map(str_of).unwrap_or_default();
        let mut s = st.lock().unwrap();
        s.image_key = Some(k.clone());
        if let Some(a) = s.stack.last_mut() {
            a.images.insert(k.clone(), Vec::new());
        }
        Ok(Value::Str(k))
    });
    let st = state.clone();
    env.def_subr("VECTOR_IMAGE", move |args, _| {
        let n: Vec<f64> = args.iter().map(|v| int_of(v) as f64).collect();
        let mut s = st.lock().unwrap();
        let key = s.image_key.clone();
        if let (Some(k), Some(a), true) = (key, s.stack.last_mut(), n.len() >= 5) {
            a.images.entry(k).or_default().push((n[0], n[1], n[2], n[3], n[4] as i64));
        }
        Ok(Value::Nil)
    });
    let st = state.clone();
    env.def_subr("FILL_IMAGE", move |args, _| {
        let n: Vec<f64> = args.iter().map(|v| int_of(v) as f64).collect();
        let mut s = st.lock().unwrap();
        let key = s.image_key.clone();
        if let (Some(k), Some(a), true) = (key, s.stack.last_mut(), n.len() >= 5) {
            // outline of the filled rectangle
            let (x, y, w, h, c) = (n[0], n[1], n[2], n[3], n[4] as i64);
            let v = a.images.entry(k).or_default();
            v.push((x, y, x + w, y, c));
            v.push((x + w, y, x + w, y + h, c));
            v.push((x + w, y + h, x, y + h, c));
            v.push((x, y + h, x, y, c));
        }
        Ok(Value::Nil)
    });
    env.def_subr("SLIDE_IMAGE", |_args, _| Ok(Value::Nil));
    let st = state.clone();
    env.def_subr("END_IMAGE", move |_args, _| {
        st.lock().unwrap().image_key = None;
        Ok(Value::Nil)
    });

    let st = state.clone();
    let dim = move |args: &[Value], attr: &str, scale: f64, dflt: f64| -> Value {
        let k = args.first().map(str_of).unwrap_or_default();
        let s = st.lock().unwrap();
        let v = s.stack.last().and_then(|a| find(&a.tile, &k)).and_then(|t| t.attr(attr)).and_then(|v| v.parse::<f64>().ok()).map(|v| v * scale).unwrap_or(dflt);
        Value::Int(v.round() as i64)
    };
    let dim = Arc::new(dim);
    let d = dim.clone();
    env.def_subr("DIMX_TILE", move |args, _| Ok(d(args, "width", 8.0, 100.0)));
    let d = dim.clone();
    env.def_subr("DIMY_TILE", move |args, _| Ok(d(args, "height", 16.0, 50.0)));

    let st = state.clone();
    env.def_subr("DONE_DIALOG", move |args, _| {
        let status = args.first().map(int_of).unwrap_or(1);
        if let Some(a) = st.lock().unwrap().stack.last_mut() {
            a.done = Some(status);
        }
        Ok(Value::from_slice(&[Value::Int(0), Value::Int(0)]))
    });

    let st = state.clone();
    env.def_subr("TERM_DIALOG", move |_args, _| {
        let mut s = st.lock().unwrap();
        for a in s.stack.iter_mut() {
            a.done = Some(0);
        }
        Ok(Value::Nil)
    });

    let st = state.clone();
    let b = bridge.clone();
    env.def_subr("START_DIALOG", move |_args, env_rc| {
        let def = {
            let mut s = st.lock().unwrap();
            let Some(a) = s.stack.last_mut() else { return Ok(Value::Int(-1)) };
            a.running = true;
            a.done = None;
            dialog_def(a)
        };
        let json = serde_json::to_string(&def).map_err(|e| LispError::Eval(format!("dialog: {e}")))?;
        let st2 = st.clone();
        let mut env2 = env_rc.clone();
        let mut run_action = move |key: &str, value: &str, reason: i64| -> Result<(), String> {
            let action = {
                let s = st2.lock().unwrap();
                let a = s.stack.last();
                a.and_then(|a| a.actions.get(key).cloned().or_else(|| a.actions.get("\u{0}default").cloned()))
            };
            match action {
                Some(code) => {
                    bind(&mut env2, "$KEY", Value::Str(key.to_string()));
                    bind(&mut env2, "$VALUE", Value::Str(value.to_string()));
                    bind(&mut env2, "$REASON", Value::Int(reason));
                    let data = st2.lock().unwrap().stack.last().and_then(|a| a.client.get(key).cloned()).unwrap_or_default();
                    bind(&mut env2, "$DATA", Value::Str(data));
                    lisp_core::eval_str(&code, &mut env2).map(|_| ()).map_err(|e| e.to_string())
                }
                None => {
                    let mut s = st2.lock().unwrap();
                    if let Some(a) = s.stack.last_mut() {
                        match key {
                            "accept" => a.done = Some(1),
                            "cancel" => a.done = Some(0),
                            _ => {}
                        }
                    }
                    Ok(())
                }
            }
        };
        let resp_json = {
            let st3 = st.clone();
            let mut cb = |evt_json: &str| -> Result<String, String> {
                let evt: DialogEvent = serde_json::from_str(evt_json).map_err(|e| e.to_string())?;
                {
                    let mut s = st3.lock().unwrap();
                    if let Some(a) = s.stack.last_mut() {
                        for (k, v) in &evt.current_values {
                            a.values.insert(k.clone(), dcl_value(v));
                        }
                        a.changes.clear();
                    }
                }
                let value = {
                    let s = st3.lock().unwrap();
                    s.stack.last().and_then(|a| a.values.get(&evt.control_id).cloned()).unwrap_or_default()
                };
                if let Err(e) = run_action(&evt.control_id, &value, 1) {
                    eprintln!("[dcl] action error: {e}");
                }
                let mut s = st3.lock().unwrap();
                let a = s.stack.last_mut();
                let resp = match a {
                    Some(a) if a.done.is_some() => DialogActionResponse::Close,
                    Some(a) if !a.changes.is_empty() => DialogActionResponse::UpdateValues(std::mem::take(&mut a.changes)),
                    _ => DialogActionResponse::None,
                };
                serde_json::to_string(&resp).map_err(|e| e.to_string())
            };
            b.lock().unwrap().show_dialog_interactive(&json, &mut cb).map_err(LispError::Cad)?
        };
        let response: DialogResponse = serde_json::from_str(&resp_json).unwrap_or(DialogResponse::Cancelled);
        let status = {
            let done = st.lock().unwrap().stack.last().and_then(|a| a.done);
            match (done, response) {
                (Some(d), _) => d,
                (None, DialogResponse::Submitted(values)) => {
                    {
                        let mut s = st.lock().unwrap();
                        if let Some(a) = s.stack.last_mut() {
                            for (k, v) in &values {
                                a.values.insert(k.clone(), dcl_value(v));
                            }
                        }
                    }
                    // the OK button: run its action (default: done_dialog 1)
                    let mut env3 = env_rc.clone();
                    let action = st.lock().unwrap().stack.last().and_then(|a| a.actions.get("accept").cloned());
                    if let Some(code) = action {
                        bind(&mut env3, "$KEY", Value::Str("accept".into()));
                        bind(&mut env3, "$VALUE", Value::Str(String::new()));
                        bind(&mut env3, "$REASON", Value::Int(1));
                        let _ = lisp_core::eval_str(&code, &mut env3);
                    }
                    st.lock().unwrap().stack.last().and_then(|a| a.done).unwrap_or(1)
                }
                (None, DialogResponse::Cancelled) => {
                    let mut env3 = env_rc.clone();
                    let action = st.lock().unwrap().stack.last().and_then(|a| a.actions.get("cancel").cloned());
                    if let Some(code) = action {
                        bind(&mut env3, "$KEY", Value::Str("cancel".into()));
                        let _ = lisp_core::eval_str(&code, &mut env3);
                    }
                    0
                }
            }
        };
        st.lock().unwrap().stack.pop();
        Ok(Value::Int(status))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXTCALC: &str = r#"
_button  : image_button { width = 8.33; height = 3.85; fixed_width = true; fixed_height = true; alignment = centered; color = -15; }

textcalc : dialog { key = "dcltitle"; spacer;
  : row {
    : _button { label = "+"; key = "+"; }
    : _button { label = "-"; key = "-"; }
  }
  spacer;
  : button { key = "accept"; label = "Place Result >>"; is_default = true; height = 2; fixed_height = true; }
  : button { key = "cancel"; label = "Cancel";           is_cancel = true; }
}
"#;

    #[test]
    fn parses_prototypes_and_dialog() {
        let defs = parse_dcl(TEXTCALC);
        let d = defs.get("textcalc").unwrap();
        assert_eq!(d.kind, "dialog");
        let row = d.children.iter().find(|c| c.kind == "row").unwrap();
        assert_eq!(row.children.len(), 2);
        assert_eq!(row.children[0].kind, "image_button");
        assert_eq!(row.children[0].attr("label"), Some("+"));
        assert_eq!(row.children[0].attr("width"), Some("8.33"));
        let a = Active { tile: d.clone(), ..Default::default() };
        let def = dialog_def(&a);
        assert_eq!(def.submit_label, "Place Result >>");
        assert_eq!(def.cancel_label, "Cancel");
        assert_eq!(def.rows.len(), 1, "{def:?}");
    }

    #[test]
    fn ok_cancel_and_edit_box() {
        let src = r#"d : dialog { label = "Test"; : edit_box { key = "e"; label = "Name"; value = "abc"; } ok_cancel; }"#;
        let defs = parse_dcl(src);
        let a = Active { tile: defs["d"].clone(), ..Default::default() };
        let def = dialog_def(&a);
        assert_eq!(def.title, "Test");
        assert!(matches!(&def.rows[0].controls[0], DialogControl::Text { default, .. } if default == "abc"));
    }
}
