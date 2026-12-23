# Paper Model Unfolder (Open CAD Studio plugin)
- License - GNU General Public License v3.0

Built for Open CAD Studio v2026.52. For another release, change both `tag = "..."` lines in
Cargo.toml, set the `document` rev to the one in that release's Cargo.toml, set `api_version`
in plugin.toml and src to match, and delete Cargo.lock.

## Build (Windows)
1. Install Git and Rust (https://rustup.rs, which also offers the Visual C++ build tools).
2. In this folder: `cargo build --release` (the first build is long and memory hungry).

## Install
Copy `target\release\unfold_plugin.dll` and `plugin.toml` into
`%APPDATA%\OpenCADStudio\plugins\my.unfold\`, then restart Open CAD Studio.
(macOS: `libunfold_plugin.dylib`, Linux: `libunfold_plugin.so`, in the matching config folder.)

## Use
Select one or more 3D solids, then run `UNF_UNFOLD` (ribbon tab "Unfold").
`UNF_UNFOLD 5` uses a finer facet angle (1 to 45 degrees, default 10).
Scale, tab width, flat angle, tabs and labels come from the UNFOLDDLG dialog if it was saved.

## Status
Type-checks cleanly. The unfolder matches the Python version on 12 generated meshes.
Not yet run: meshing real solids, linking the plugin library, loading it in Open CAD Studio.
`cargo test --release -- --nocapture` runs box, cylinder and cone checks on real solids.
