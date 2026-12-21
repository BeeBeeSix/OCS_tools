# Civil 3D Style Browser & Applier

A dockable panel plugin for [OpenCADStudio](https://github.com/BeeBeeSix/MyOpenCADStudio) that lists the Civil 3D styles in the active drawing and lets you apply, copy and edit surface styles without leaving the program.

<img width="607" height="443" alt="image" src="https://github.com/user-attachments/assets/80c47ca6-ac59-40d7-b845-318ae9975644" />


## Features

- **Browse styles.** Every Civil 3D style found in the drawing is listed in one sortable table (name, category, info, handle). Filter the list with the **Style Category** drop-down.
- **Apply a surface style.** Select a surface style row and click **Apply Style to Surface**, or double-click the row.
- **Edit contour intervals.** Set the minor and major contour interval of a surface style and click **Set Contours**. Every surface that uses the style follows.
- **Toggle plan display components.** Show or hide points, triangles, border, major/minor/user contours, gridded, directions, elevations, slopes, slope arrows and watersheds, then click **Apply Display**. Colours, layers and linetypes are left alone.
- **Duplicate a style under your own name.** Select a style, type a name in **New style name**, and click **Duplicate Selected Style**. The copy is selected automatically, so you can edit it without touching the original.
- **Undo.** Each change is a single undo step in the host.

## Commands

| Command | What it does |
| --- | --- |
| `CIVILSTYLES` | Opens the Civil 3D Styles panel |
| `LISTSURFSTYLES` / `LSS` | Lists the drawing's styles on the command line |
| `APPLY_SURFACE_STYLE` | Applies the selected style to a surface |
| `SET_CONTOUR_INTERVALS` | Writes the Minor/Major values from the panel to the selected style |
| `SET_SURFACE_COMPONENTS` | Writes the plan component checkboxes to the selected style |
| `REFRESH_STYLES` | Reloads the style list from the drawing |

## Usage

1. Run `CIVILSTYLES` to open the panel.
2. Click a row to select a style. The Minor/Major boxes and the component checkboxes load that style's current values.
3. **Changing contours:** edit Minor and Major, then click **Set Contours**.
4. **Making a variant:** type a name, click **Duplicate Selected Style**, then edit the copy.
5. **Using it:** with the style selected, click **Apply Style to Surface**.

### Notes

- **Shared styles.** Editing a style changes every surface that uses it. Duplicate first if you only want to change one surface.
- **Major interval rule.** As in Civil 3D, the major interval must be a whole multiple of the minor interval. If it isn't, the plugin rounds it to the nearest multiple and tells you.
- **Duplicating.** Works on alignment, profile, profile view, section view, band set, code set, surface, corridor and assembly styles. Names must be unique within the style collection, ignoring case. If the name box is empty, the copy is called `<original> - Copy`.

## Requirements

- OpenCADStudio with plugin API **81** or newer (duplicating needs v80+).
- Rust (stable) to build from source.

## Build

```sh
cargo build --release
```

The plugin is built as a `cdylib`. `Cargo.toml` pins `ocs_plugin_api` to a specific commit of the host repository; update the `rev` and the `api_version` in `plugin.toml` together when you move to a newer host.

## Install

Copy `plugin.toml` and the built library from `target/release/` into your OpenCADStudio plugins folder, then restart the program. See the OpenCADStudio plugin documentation for the folder location on your platform.

## Limitations

- Styles can't be renamed or deleted afterwards: the host API has no operations for that yet. Use Civil 3D's own `PURGE` to remove unwanted copies.
- Contour intervals and plan components apply to surface styles only.
- Parcel, point and label styles can be listed but not duplicated.

## License

GPL-3.0-only. Copyright BeeBeeSix.
