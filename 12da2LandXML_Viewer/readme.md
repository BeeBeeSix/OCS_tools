# 12da & LandXML TIN Surface Viewer

A fast, GPU-accelerated civil engineering and survey TIN surface viewer built in **Rust** using **`eframe` / `egui`** and **`wgpu`**. Designed for inspecting 12d Model (`.12da`) and LandXML (`.xml`) Triangulated Irregular Networks (TINs), comparing design vs. existing surfaces, cutting interactive multi-surface cross-sections, and exporting clipped surfaces and contours.
<img width="1200" height="900" alt="image" src="https://github.com/user-attachments/assets/d77c5f9a-676c-4cf0-b65d-d200cd99340d" />

---

## Features

### 1. Multi-Format TIN Import & Multi-Surface Comparison
* **Native File Support**:
  * **12d Model ASCII (`.12da`)**: Parses `tin` blocks (`points` & `triangles`, skipping null faces) and `super` / `string` boundary polygons.
  * **LandXML (`.xml`)**: Parses `<Surface>` TIN definitions (`Northing Easting RL`, skipping `i="1"` invisible faces) along with `<Boundary>`, `<PlanFeature>`, and `<Breakline>` strings.
* **Multi-Surface Merging**: Load multiple surfaces from a single file or click **`+ Add Surface File`** to append additional `.12da` / `.xml` files into a shared local coordinate origin (preventing `f32` GPU precision jitter on large survey coordinates).

### 2. GPU Surface Shading & Engineering Overlays (`wgpu` / WGSL)
* **5 Real-Time Color Ramps**:
  1. **Elevation (Continuous)**: Hypsometric color ramp with directional hillshading.
  2. **Cut / Fill Isopach**: Compares Active Surface vs. Reference Surface (`Red` = Cut, `Grey` = On Grade, `Blue` = Fill), automatically clipping outside the overlapping TIN footprint.
  3. **Slope Angle (`0°–45°+`)**: Highlights terrain steepness from flat green to steep red.
  4. **Aspect Direction**: 360° compass orientation color wheel.
  5. **Elevation Bands**: Discrete stepped elevation terraces.
* **Screen-Space Contours & Isopachs**: Anti-aliased major and minor contour lines rendered analytically in the fragment shader (`fwidth`), switching automatically to Cut/Fill isopachs when comparing two surfaces.
* **Barycentric TIN Wireframe**: Crisp, Z-fighting-free triangle edge overlay with adjustable opacity.

### 3. Plan-View & 3D Clipping Tools
* **Polygon Clipping**: GPU storage-buffer ray-casting (`point_in_poly`) supporting imported 12da boundary strings or custom interactive **Draw Clip Poly** boundaries.
* **XY Bounding Box Clip**: Real-time Easting (`Min E` / `Max E`) and Northing (`Min N` / `Max N`) sliders.
* **Section Plane Slice**: Arbitrary azimuth and offset half-plane clipping.

### 4. Interactive Cross-Section Profile Viewer
* **Multi-Surface Plotting**: Displays 1 or all loaded surfaces simultaneously along an editable section line (`A → B`).
* **Interactive Section Line**: Click **`Edit Line (Click A -> B)`** or drag endpoints **A** and **B** directly in the viewport.
* **Profile Navigation & Reference Sync**:
  * **Vertical Exaggeration (`V.Exag`)**: Adjustable vertical scale multiplier (`0.5x` to `50x`).
  * **Zoom & Pan**: Mouse wheel zooms around cursor, **`Shift + Left-Drag`** draws a zoom rectangle, and **`Left-Drag`** pans.
  * **Live Plan Reference Marker**: Hovering on the profile graph projects a live green chainage marker onto the section line in the main viewport.

### 5. Live Engineering Readouts & Volume Calculations
* **Cursor HUD**: Real-time **Easting**, **Northing**, interpolated **RL**, and steepest triangle **Slope (`%`, `°`, `1 in XX`)**—or signed **`ΔZ` (`CUT` / `FILL` / `ON GRADE`)** when a reference surface is active.
* **Clipped Volume Summary**: Computes **Cut (m³)**, **Fill (m³)**, **Net (m³)**, and **Plan Area (m²)** strictly inside the active clip box, section plane, and polygon boundary.

### 6. CAD & Survey Export
Export either the **Full Surface** or **Clipped Surface** to:
* **AutoCAD DXF (`.dxf`)**: `3DFACE` TIN triangles (`TIN_3DFACE`), optional major/minor elevation contours (`CONTOUR_MAJOR`, `CONTOUR_MINOR`), and optional Cut/Fill isopachs (`ISOPACH_CUT`, `ISOPACH_FILL`, `ISOPACH_ZERO`).
* **12d Model ASCII (`.12da`)**: Standard v15 `tin` block format.
* **LandXML (`.xml`)**: Standard `<LandXML>` TIN surface schema.

---

## Project Structure

```text
12da2LandXML_Viewer/
├── Cargo.toml           # Dependencies (eframe, egui, wgpu, glam, quick-xml, rfd, bytemuck)
├── README.md
└── src/
    ├── main.rs          # Application entry point & native window options
    ├── app.rs           # UI layout, camera controls, tools, and viewport overlays
    ├── gpu.rs           # WGPU uniform buffers, storage buffers, and paint callback
    ├── shader.wgsl      # WGSL vertex/fragment shaders (clipping, ramps, contours, wireframe)
    ├── profile.rs       # Bottom cross-section profile panel, zoom/pan, and V.Exag rendering
    ├── landxml.rs       # LandXML parser, 2D spatial grid index, section sampler & volume engine
    ├── parser_12da.rs   # 12d Model ASCII (.12da) TIN & string parser
    └── export.rs        # DXF (3DFACE + isolines), .12da, and LandXML exporters
```

---

## Building & Running

### Prerequisites
* [Rust toolchain](https://rustup.rs) (1.75 or newer recommended)
* A GPU supporting Vulkan, DirectX 12, Metal, or WebGPU (`wgpu`)

### Run in Release Mode
For smooth performance on large survey TINs, always build with `--release`:

```bash
cargo run --release
```

---

## Controls Quick Reference

| Action | Input |
| :--- | :--- |
| **Pan (Plan View) / Orbit (3D View)** | `Left-Drag` in main viewport |
| **Zoom In / Out** | `Mouse Wheel` |
| **Zoom Box (Main Viewport)** | Select **Zoom Box**, then `Left-Drag` rectangle |
| **Move Cross-Section Endpoints** | Drag **`A`** or **`B`** handles in viewport (or click **Edit Line**) |
| **Zoom Cross-Section Profile** | `Mouse Wheel` or `Shift + Left-Drag` zoom box inside profile panel |
| **Pan Cross-Section Profile** | `Left-Drag` inside profile panel |
