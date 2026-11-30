//! Constructs used by classic third-party routines: COM RegExp emulation,
//! DCL files written at run time, `((eval (read "+")) a b)`, model-space Add*.
use std::sync::{Arc, Mutex};

use lisp_cad::{create_cad_env, MockCadBridge};
use lisp_core::{eval_str, Value};

fn setup() -> std::rc::Rc<std::cell::RefCell<lisp_core::Env>> {
    create_cad_env(Arc::new(Mutex::new(MockCadBridge::new())))
}

#[test]
fn regexp_object_replace_and_test() {
    let mut env = setup();
    eval_str("(setq rx (vlax-create-object \"VBScript.RegExp\"))", &mut env).unwrap();
    eval_str("(vlax-put-property rx 'global actrue) (vlax-put-property rx 'ignorecase acfalse) (vlax-put-property rx 'pattern \"\\\\d+\")", &mut env).unwrap();
    assert_eq!(eval_str("(vlax-invoke rx 'replace \"a1b22c333\" \"#\")", &mut env).unwrap(), Value::Str("a#b#c#".into()));
    assert_eq!(eval_str("(vlax-get-property rx 'pattern)", &mut env).unwrap(), Value::Str("\\d+".into()));
    assert_eq!(eval_str("(eq :vlax-true (vlax-invoke rx 'test \"x9\"))", &mut env).unwrap(), Value::T);
    // group references in the replacement, MTEXT-style formatting removal
    eval_str("(vlax-put-property rx 'pattern \"\\\\\\\\[ACcFfHLlOopQTW][^\\\\\\\\;]*;\")", &mut env).unwrap();
    assert_eq!(eval_str("(vlax-invoke rx 'replace \"\\\\H2.5;12.5\" \"\")", &mut env).unwrap(), Value::Str("12.5".into()));
    eval_str("(vlax-put-property rx 'pattern \"(a)(b)\")", &mut env).unwrap();
    assert_eq!(eval_str("(vlax-invoke rx 'replace \"ab\" \"$2$1\")", &mut env).unwrap(), Value::Str("ba".into()));
    assert_eq!(eval_str("(vlax-object-released-p rx)", &mut env).unwrap(), Value::Nil);
    eval_str("(vlax-release-object rx)", &mut env).unwrap();
    assert_eq!(eval_str("(vlax-object-released-p rx)", &mut env).unwrap(), Value::T);
}

#[test]
fn eval_read_operator_and_dcl_temp_file() {
    let mut env = setup();
    assert_eq!(eval_str("((eval (read \"+\")) 2 3)", &mut env).unwrap(), Value::Int(5));
    eval_str(
        r#"(setq tmp (vl-filename-mktemp nil nil ".dcl") f (open tmp "w"))
           (write-line "tc : dialog { key = \"t\"; : button { key = \"accept\"; label = \"Go\"; is_default = true; } }" f)
           (close f)
           (setq dch (load_dialog tmp))"#,
        &mut env,
    )
    .unwrap();
    assert_eq!(eval_str("(> dch 0)", &mut env).unwrap(), Value::T);
    assert_eq!(eval_str("(new_dialog \"tc\" dch)", &mut env).unwrap(), Value::T);
    eval_str("(set_tile \"t\" \"Title\") (action_tile \"accept\" \"(done_dialog 7)\")", &mut env).unwrap();
    assert_eq!(eval_str("(get_tile \"t\")", &mut env).unwrap(), Value::Str("Title".into()));
    eval_str("(unload_dialog dch) (vl-file-delete tmp)", &mut env).unwrap();
}

#[test]
fn model_space_add_mtext_and_status_vars() {
    let mut env = setup();
    eval_str("(setq doc (vla-get-ActiveDocument (vlax-get-acad-object)))", &mut env).unwrap();
    eval_str("(setq o (vla-AddMText (vlax-get-property doc 'Modelspace) (vlax-3D-point '(1 2 0)) 0. \"42\"))", &mut env).unwrap();
    assert_eq!(eval_str("(cdr (assoc 1 (entget (vlax-vla-object->ename o))))", &mut env).unwrap(), Value::Str("42".into()));
    assert_eq!(eval_str("(getvar 'UNDOCTL)", &mut env).unwrap(), Value::Int(5));
    assert_eq!(eval_str("(getvar 'CVPORT)", &mut env).unwrap(), Value::Int(2));
    assert_eq!(eval_str("(trans '(1 2 3) 1 0)", &mut env).unwrap(), Value::from_slice(&[Value::Real(1.0), Value::Real(2.0), Value::Real(3.0)]));
}

/// Loads a real third-party routine when `OCL_CLASSIC_LSP` points at it
/// (kept out of the repository); checks it loads and its helpers work.
#[test]
fn optional_external_routine_loads() {
    let Ok(path) = std::env::var("OCL_CLASSIC_LSP") else { return };
    let bytes = std::fs::read(&path).unwrap();
    let src: String = bytes.iter().map(|&b| b as char).collect();
    let mut env = setup();
    eval_str(&src, &mut env).unwrap_or_else(|e| panic!("load failed: {e}"));
    if eval_str("(and LM:ParseNumbers t)", &mut env).unwrap() == Value::T {
        assert_eq!(eval_str("(LM:ParseNumbers \"Area: 12.5 m2\")", &mut env).unwrap(), Value::from_slice(&[Value::Real(12.5), Value::Int(2)]));
        eval_str("(entmake '((0 . \"MTEXT\") (10 0.0 0.0 0.0) (40 . 2.5) (1 . \"{\\\\H2.5;Total 145.75}\")))", &mut env).unwrap();
        eval_str("(setq rx (vlax-create-object \"VBScript.RegExp\")) (LM:GetTrueContent rx (entlast) 'dt 'mt)", &mut env).unwrap();
        assert_eq!(eval_str("dt", &mut env).unwrap(), Value::Str("Total 145.75".into()));
    }
}

#[test]
fn backslash_in_string_literals() {
    let mut env = setup();
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/backslash.lsp")).unwrap();
    assert_eq!(eval_str(&src, &mut env).unwrap(), Value::Int(4));
    assert_eq!(eval_str(r#"(strlen "{\\H}")"#, &mut env).unwrap(), Value::Int(4));
    // an unknown escape keeps only the character
    assert_eq!(eval_str(r#"(strlen "{\H}")"#, &mut env).unwrap(), Value::Int(3));
}

/// Runs the external routine's command against a TEXT holding a number.
#[test]
fn optional_external_routine_runs() {
    let Ok(path) = std::env::var("OCL_CLASSIC_LSP") else { return };
    let Ok(cmd) = std::env::var("OCL_CLASSIC_CMD") else { return };
    let bytes = std::fs::read(&path).unwrap();
    let src: String = bytes.iter().map(|&b| b as char).collect();
    let mut env = setup();
    eval_str(&src, &mut env).unwrap();
    eval_str("(entmake '((0 . \"TEXT\") (10 0.0 0.0 0.0) (40 . 2.5) (1 . \"12.5\")))", &mut env).unwrap();
    let r = eval_str(&format!("({cmd})"), &mut env);
    if let Err(e) = &r {
        panic!("command failed: {e}\n{:?}", lisp_core::error::get_last_error_diagnostic());
    }
}
