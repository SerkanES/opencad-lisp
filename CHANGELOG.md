# Changelog

## 1.2.0

Support for classic routines that use dialogs and the object model.

- **DCL dialogs**: `load_dialog`, `unload_dialog`, `new_dialog`, `start_dialog`, `done_dialog`, `term_dialog`, `action_tile`, `set_tile`, `get_tile`, `get_attr`, `mode_tile`, `client_data_tile`, `start_list` / `add_list` / `end_list`, `start_image` / `vector_image` / `fill_image` / `end_image`, `dimx_tile` / `dimy_tile`. DCL files (including user prototypes and `ok_cancel`, `errtile`, ...) are shown as native dialogs; action expressions run with `$key`, `$value`, `$reason`, `$data`.
- **RegExp object**: `(vlax-create-object "VBScript.RegExp")` with `Pattern`, `Global`, `IgnoreCase`, `MultiLine` and `Replace`, `Test`, `Execute`; `vlax-release-object`, `vlax-object-released-p`.
- **Document objects**: `ModelSpace` / `PaperSpace` with `vla-AddLine`, `vla-AddCircle`, `vla-AddArc`, `vla-AddPoint`, `vla-AddText`, `vla-AddMText`, `vla-AddLightWeightPolyline` (also through `vlax-invoke`).
- `vlax-3d-point`, `trans`, `tblobjname`, `vl-filename-mktemp`, `vla-get-MTextAttribute`; constants `:vlax-true`, `:vlax-false`, `actrue`, `acfalse`; `getvar` reports `UNDOCTL`, `CVPORT`, `ERRNO`, `TILEMODE`.
- `function` special form.
- Dialogs opened after a point or object pick in the same command (e.g. `nentsel` then `start_dialog`) are shown: the running command is re-attached through the internal `LSPDLG` command, because the host only shows a plugin dialog when a command starts.
- **Dynamic scoping**: a called function sees the local variables of its caller (the dialect's semantics), so helpers that `set` a caller's variable, like many published routines do, work.

## 1.1.2

- `getpoint` honours `initget` keywords: at a prompt such as `Pick point or [Prefix/Suffix]:` the user can type a keyword (or its abbreviation) and `getpoint` returns it as a string; typed coordinates (`10,20`) are still points. Invalid keywords are reported and the prompt repeats.
- `scripts/PICKAREA.lsp`: label prefix and suffix set from the point prompt (`Prefix` / `Suffix`), kept for the session; the label is `<prefix>: <area> <suffix>`, or just the number.

## 1.1.1

- `oc-highlight`, `grdraw` and `grvecs` show their geometry immediately; previously it appeared only after the mouse moved.
- `scripts/PICKAREA.lsp`: after each interior pick it asks for a label position (Enter skips the label, Esc ends the command) and writes an MTEXT label with the area (optionally the perimeter); no running total. New PASET options for length units and the perimeter line.
- Release workflow uses the Node.js 24 versions of its actions.

## 1.1.0

- New `(oc-highlight pt [aci] [ss])`: finds the closed area around `pt`, shows its boundary (outer ring and islands, arcs drawn exactly) as temporary highlight geometry while the command waits for the next input, and returns `(net-area perimeter)`. `(oc-highlight nil)` clears it.
- New standard temporary-graphics functions `grdraw`, `grvecs` and `redraw` (shown during interactive commands).
- Boundary results now carry the exact perimeter (true curve lengths of the outer ring and islands).
- `scripts/PICKAREA.lsp` highlights the measured boundary and prints area and perimeter.

## 1.0.0

First release as **OpenCAD LISP** (plugin id `opencad.lisp`), continuing opencad-lisp-and-ide 0.5.0 with the LISP engine included in this repository.

### Entities
- `entget` covers every entity type. Common types (LINE, POINT, CIRCLE, ARC, ELLIPSE, LWPOLYLINE, POLYLINE, SPLINE, TEXT, MTEXT, INSERT, SOLID, TRACE, 3DFACE, RAY, XLINE, DIMENSION) are converted directly; all others through the codec's DXF writer. Lists start with `(-1 . <Entity name>)` and carry the subclass markers (`100`).
- `entmake`/`entmakex`: added ELLIPSE, SPLINE (control points, knots, weights or fit points), RAY, XLINE, 3DFACE, TRACE, TEXT justification, MTEXT width/attachment/rotation, INSERT arrays, linetype and visibility; every other entity type through the codec's DXF reader.
- Fixed: LWPOLYLINE bulges (42) and widths (40/41) were assigned to the following vertex.
- `entmod` rebuilds the entity from a full list, keeping its handle, owner and extended data; partial lists still update the given codes.
- `entnext` walks the drawing (it always returned nil).
- **Breaking:** angle groups (50–58) are radians in `entget`, `entmake` and `entmod`, as in standard entity lists (they were degrees before).
- Entity-name group codes (-1, -2, 330–369) are returned and accepted as enames.

### Geometry
- New exact curve engine (`crates/lisp-cad/src/geom.rs`) for lines, arcs, circles, ellipses, bulged polylines, 3D polylines, rational B-splines, rays and xlines.
- All `vlax-curve-*` functions rewritten on it; added `getArea`, `getDistAtPoint`, `getParamAtPoint`, `getSecondDeriv`, `getClosestPointToProjection`, `isPeriodic`, `isPlanar`. Parameters follow the standard conventions; out-of-range queries return nil.
- New `bpoly`, `oc-boundary` and `oc-area-at`: hatch-style boundary search with islands and exact areas.
- `vlax-get-property` returns geometric, text and block properties; new `vla-get-<Property>` / `vla-put-<Property>` functions.

### Language
- `foreach` binds its loop variable locally.
- `=` and `/=` compare any values and accept more than two arguments.

### Packaging
- Single self-contained repository; `ocs_plugin_api` is a git dependency pinned to the OpenCAD Studio release tag.
- Release assets: `opencad.lisp-<platform>.zip` and `plugin.toml`.
