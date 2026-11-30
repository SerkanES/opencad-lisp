# OpenCAD LISP

> [!WARNING]
> **Status: early release.** Test your routines on copies of your drawings before using them on production files. Built and tested on Windows; Linux and macOS builds are produced by CI but have not been tested by hand.

**OpenCAD LISP** is a LISP runtime, script runner and editor (OCIDE) plugin for **[OpenCAD Studio](https://github.com/HakanSeven12/OpenCADStudio)**. It is a continuation of [yztink/opencad-lisp-and-ide](https://github.com/yztink/opencad-lisp-and-ide) and its LISP engine, extended with complete entity access and exact geometry so that real-world drawing routines work.

## Install

In OpenCAD Studio open **Plugin Manager → Add from GitHub** and paste:

```
SerkanES/opencad-lisp
```

The Plugin Manager downloads the release built for your platform. Then load scripts with `APPLOAD`, or put `.lsp` files in

- Windows: `%APPDATA%\OpenCADStudio\scripts\`
- Linux: `~/.config/OpenCADStudio/scripts/`
- macOS: `~/Library/Application Support/OpenCADStudio/scripts/`

and load them with `LSP name.lsp`.

> If the original *OpenCAD LISP & IDE* plugin is installed, remove it first: both plugins register the same commands (`LSP`, `APPLOAD`, `OCIDE`, ...).

## Features

**Entity access for every entity type**
- `entget` returns standard entity lists for all entity types — ELLIPSE, SPLINE, POLYLINE, RAY, XLINE, 3DFACE, HATCH, MLINE, LEADER, IMAGE, REGION and the rest — beginning with `(-1 . <Entity name>)`. Nothing comes back as `UNKNOWN` any more.
- `entmake` / `entmakex` create any entity type from its DXF group codes (ELLIPSE, SPLINE, RAY, XLINE, 3DFACE, TRACE ... directly, every other type through the codec's DXF reader).
- `entmod` rebuilds the entity from the full list, so every property can be changed (polyline bulges and widths are no longer lost).
- `entnext` walks the drawing database.
- Angle groups (50/51 ...) are **radians**, as in standard entity lists.
- Group codes that hold entity names (-1, -2, 330–369) are enames.

**Exact curve geometry** — `vlax-curve-*` now works on lines, arcs, circles, ellipses, polylines with arc segments (LWPOLYLINE and POLYLINE), splines (rational B-splines), rays and xlines:
`getStartPoint getEndPoint getStartParam getEndParam getPointAtParam getPointAtDist getDistAtParam getParamAtDist getDistAtPoint getParamAtPoint getFirstDeriv getSecondDeriv getClosestPointTo getClosestPointToProjection getArea isClosed isPeriodic isPlanar`.
Parameters follow the usual conventions (LINE = distance, ARC/CIRCLE = angle, ELLIPSE = parametric angle, polylines = vertex index, SPLINE = knot value).

**Boundaries and areas (hatch-style)**
- `(bpoly pt [ss])` — creates closed polylines around the region containing `pt` (outer boundary and islands) and returns the outer one.
- `(oc-boundary pt [ss])` — the same search without creating entities: `(net-area (outer ring) (island ring) ...)`, rings as `(x y bulge)` lists.
- `(oc-area-at pt [ss])` — the net area of the region around `pt` (outer minus islands).
- `(oc-highlight pt [color])` — highlights that region's boundary on screen while the command waits for input and returns `(area perimeter)`; `(oc-highlight nil)` or `(redraw)` clears it. `grdraw` / `grvecs` / `redraw` draw temporary vectors the same way.

Any mix of lines, arcs, circles, ellipses, polylines and splines that meet or cross forms a boundary. Areas of circular and elliptical boundaries are exact.

**Object properties** — `vlax-get-property` and new `vla-get-<Property>` / `vla-put-<Property>` shortcuts for Area, Length, Center, Radius, Diameter, StartPoint, EndPoint, StartAngle, EndAngle, MajorAxis, MinorAxis, RadiusRatio, Coordinates, Closed, Normal, TextString, InsertionPoint, Height, Rotation, Name, Layer, Color, Linetype, ObjectName and more.

**Dialogs and object model** — DCL dialogs (`load_dialog`, `new_dialog`, `start_dialog`, `action_tile`, `set_tile`, `get_tile`, lists, image tiles) are shown as native dialogs; `VBScript.RegExp` objects, ModelSpace/PaperSpace `Add*` methods, `vlax-3d-point`, `trans`, `tblobjname`, `vl-filename-mktemp` and the `:vlax-true` / `actrue` constants are available, so many classic routines run unchanged.

**Language fixes**
- `foreach` keeps its loop variable local (an outer variable of the same name is no longer overwritten).
- `=` and `/=` accept any values (`(/= T nil)`, strings, enames) and any number of arguments.

See [CHANGELOG.md](CHANGELOG.md) for the full list.

## Example: area by clicking inside

```lisp
(defun c:PICKAREA (/ pt a total)
  (setq total 0.0)
  (while (setq pt (getpoint "\nClick inside a closed area <Enter to finish>: "))
    (if (setq a (oc-area-at pt))
      (progn
        (setq total (+ total a))
        (princ (strcat "\n  Area = " (rtos a 2 2) "   Total = " (rtos total 2 2))))
      (princ "\n  No closed area found there.")))
  (princ))
```

## Known limitations

- Inside an interactive command (one that uses `getpoint`, `entsel` ...), `(command ...)` calls run when the LISP function returns, not immediately. Use `entmake`, `entmod`, `bpoly` and the other functions above for work whose result you need straight away.
- Block references (INSERT) are not looked into by the boundary search; explode blocks first if their geometry should form boundaries.
- POLYLINE vertices are not separate entities for `entnext`; their geometry is available through the `vlax-curve-*` functions and the `Coordinates` property.

## Building from source

Requires Rust (stable). The host API crate is fetched from the OpenCAD Studio release tag named in `Cargo.toml`; the LISP engine lives in `crates/`.

```bash
cargo build --release --lib                                       # plugin library
cargo build --release --bin opencad_lisp_ide --features ide-gui   # OCIDE editor
cargo test --workspace --features ide-gui                         # all tests
```

Manual install: copy `plugin.toml`, the library renamed to `opencad.lisp.dll` (`.so` / `.dylib`) and `opencad_lisp_ide(.exe)` into `%APPDATA%\OpenCADStudio\plugins\opencad.lisp\` (see [INSTALL.txt](INSTALL.txt)).

Releases: push a tag `vX.Y.Z`; the workflow in `.github/workflows/release.yml` builds all platforms and attaches `opencad.lisp-<platform>.zip` and `plugin.toml` to the GitHub release, which is what the Plugin Manager installs.

When OpenCAD Studio moves to a new release, update the `tag` of `ocs_plugin_api` in `Cargo.toml` (and `api_version` in `plugin.toml` if the host API version changed), rebuild and publish a new release.

## Repository layout

- `crates/lisp-core` — the LISP interpreter (reader, evaluator, standard library).
- `crates/lisp-cad` — CAD builtins: entities, selection sets, prompts, object model, `geom.rs` (curves and boundary search).
- `src/rust_lisp.rs` — the bridge to OpenCAD Studio; `src/dxf_codec.rs` — entity ⇄ group-code conversion.
- `src/ide/` — the OCIDE editor and debugger.

## License

GPL-3.0-only (see [LICENSE](LICENSE)). Based on *opencad-lisp-and-ide* and *opencad-lisp-engine* by their authors.
