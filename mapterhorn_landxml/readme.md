UPDATES:
24.12.2026 20:20  - Add custom Maps from a json file:

<img width="666" height="285" alt="image" src="https://github.com/user-attachments/assets/ad460155-084b-4cc0-bcf9-33e194ee3813" />

24.12.2026 18:00  - Add ElevationShade, Contours, Custom XYZ/resolution,  3 options BaseMaps (osm/topo/aerial), prefs.settings, MapInfo

<img width="1463" height="421" alt="image" src="https://github.com/user-attachments/assets/ff3955f9-6f8e-4d37-b39c-b6ee5479598a" />

<img width="651" height="390" alt="image" src="https://github.com/user-attachments/assets/eca85af5-88ce-4eb2-85ab-55f04ec714b9" />

24.12.2026 14:00  - Add Hillshade Output (GeoTiff):

<img width="651" height="387" alt="image" src="https://github.com/user-attachments/assets/9770b2d2-cf1e-4582-bd72-60a8a2e5bc9d" />

24.12.2026 12:00  - Add low Level Extents:

<img width="750" height="420" alt="image" src="https://github.com/user-attachments/assets/67fe2fd1-e393-49de-bea7-196da1442857" />

24.12.2026 12:00  - adds a name_Attribution.txt notes  file as per https://mapterhorn.com/attribution/

<img width="1466" height="385" alt="image" src="https://github.com/user-attachments/assets/f449901b-6322-4803-8663-78583ee8d239" />


# Mapterhorn Civil CAD & GIS Exporter

A standalone Windows desktop tool that downloads high-resolution Digital Elevation Model (DEM) terrain and custom aerial ortho imagery directly from **Mapterhorn** and XYZ tile services (such as Koordinates / LINZ) and exports georeferenced **LandXML 1.2 TIN surfaces**, **Hillshade & Color-Relief GeoTIFFs**, **3D DXF Contours**, and **Attribution reports** ready for **Open CAD Studio**, **AutoCAD / Civil 3D**, **BricsCAD**, and **QGIS**.

No Python, GDAL, or external runtime libraries are required—everything compiles into a single self-contained `.exe`.

---

## 1. Quick Start (First-Time Users)

### Step 1: Launch the Application
Double-click **`mapterhorn_landxml.exe`**.  
*(Your settings and file paths are saved automatically in `mapterhorn_prefs.json` next to the `.exe` whenever you export.)*

### Step 2: Find Your Site on the Map
* **Search Bar:** Type a town, address, or landmark (e.g., `Kerikeri`, `Queenstown`, `Auckland`) in the top **Search** bar and press **Enter** or click **Go**.
* **Pan & Zoom:**
  * **Left-click + drag** to pan around the map.
  * **Mouse scroll wheel** to zoom in and out.
  * Switch the background map at the top-left between **OSM** (street map), **Topo** (topographic contours), and **Aerial** (satellite imagery).
* **Check High-Res DEM from LiDAR Coverage:** Zoom out (`zoom <= 11`) with **Show High-Res Coverage** checked to see blue outlines showing where high-resolution (1 m) DEM from LiDAR data is available. Type a country/dataset code like `nz` into **Source Filter** to highlight specific datasets.

### Step 3: Select Your Export Area
* Hold **Right-click + drag** (or **Shift + Left-click + drag**) on the map to draw a red selection box around your project site.
* Live **Easting / Northing** coordinates (e.g., NZTM2000 `EPSG:2193`) and **Latitude / Longitude** under your mouse cursor update in real time at the top right.
* If your area is larger than the maximum single-tile size (e.g., larger than `5 km × 5 km` at 1 m resolution), light-red grid lines appear inside your box showing how the export will automatically split into numbered tiles (`_R01-C01`, `_R01-C02`, etc.).

### Step 4: Configure Coordinate & Terrain Settings
* **Auto EPSG (NZTM 2193 / UTM):** Leave checked to automatically select **EPSG:2193 (NZTM2000)** anywhere in New Zealand, or the appropriate **WGS84 UTM** zone anywhere else in the world. Uncheck to type a custom EPSG code manually.
* **DEM Zoom / Step:**
  * **Zoom `17`** (~1.0 m pixel spacing) matches native LINZ 1 m LiDAR resolution. Use `15`–`16` for larger regional areas.
  * **Step `1`** uses every pixel. Increase to `2` or `4` to thin the grid (recommended if exporting large **LandXML** TIN surfaces so CAD stays fast).
* **Minimum RL (m):** Any terrain below this elevation (default `0.0 m`) is omitted from the LandXML TIN/contours and made transparent in the GeoTIFFs.
* **Mask Flat Water (< 1.5 m & slope < 0.2°):** Recommended **ON** for coastal, harbour, and river sites. Automatically removes flat hydro-flattened water and offshore 30 m sea tiles so estuaries and coastlines export cleanly with transparent water.

### Step 5: Choose Your Output Formats & Export
Check one or more output formats and click **`...`** to choose where each file is saved:

| Output Option | File Type | Best Used For |
| :--- | :--- | :--- |
| **Output LandXML (.xml)** | LandXML 1.2 TIN | Importing a 3D triangulated ground surface directly into **Open CAD Studio**, Civil 3D, BricsCAD, or 12d. |
| **Output Hillshade GeoTIFF (.tif)** | 32-bit Georeferenced RGBA TIFF | Shaded grayscale terrain relief with transparent water (`alpha = 0`), ready to drop into QGIS or CAD. |
| **Output Color-Relief GeoTIFF (.tif)** | 32-bit Georeferenced RGBA TIFF | Hypsometric elevation-colored shaded relief (green valleys → tan ridges → white peaks). |
| **Contours DXF (.dxf)** | AutoCAD DXF (`LWPOLYLINE`) | Lightweight 3D contour lines on `CONTOUR_MINOR` and `CONTOUR_MAJOR` layers at your chosen interval (e.g., `1.0 m`). |
| **Custom Ortho GeoTIFF (.tif)** | Georeferenced RGB TIFF | Downloading high-res aerial imagery (e.g., `0.30 m` Koordinates / LINZ XYZ tiles) aligned to your exact EPSG and bounding box. |

Click **Fetch & Export Selected** and watch the progress bar and status log at the bottom-left.

### Step 6: Open Directly in Open CAD Studio (Optional)
* Click **Open LandXML in Open CAD Studio** to launch Open CAD Studio with an automated `LANDXMLIMPORT` script (and copy the import command to your clipboard).
* Every DEM export also automatically creates a **`<FileName>_Attribution.txt`** file crediting **© Mapterhorn** and the exact underlying data owner (e.g., *Toitū Te Whenua Land Information New Zealand*).

---

## 2. Automatic Tile Splitting (`_R01-C01`)

To prevent huge memory usage, 4 GB TIFF overflows, or CAD GPU texture limits, large selections are automatically divided into a **Row (North → South) / Column (West → East)** grid capped at **5,000 × 5,000 pixels per tile**:

* **1.0 m resolution (`z17, step 1`):** Max **5 km × 5 km** per tile
* **2.0 m resolution (`z16, step 1` or `z17, step 2`):** Max **10 km × 10 km** per tile
* **4.0 m resolution (`z15, step 1` or `z17, step 4`):** Max **20 km × 20 km** per tile
* **0.3 m Custom Ortho (`Px: 0.30m`):** Max **1.5 km × 1.5 km** per tile

*(If your selection fits inside a single tile, no `_R01-C01` suffix is added.)*

---

## 3. Building the `.exe` from Source (Developers)

1. Install **Rust** on Windows via [rustup.rs](https://rustup.rs) (with the MSVC C++ build tools).
2. *(Optional)* Place a Windows icon file named **`app.ico`** in the project root folder to embed it into the `.exe`.
3. Open a terminal in the project folder and run:
   ```bash
   cargo build --release
   ```
4. Your standalone executable will be built at:
   ```text
   target\release\mapterhorn_landxml.exe
   ```

---

## 4. Data Credits & Licensing

* **Elevation Tiles & Coverage Metadata:** Provided by [Mapterhorn](https://mapterhorn.com) (aggregating national open LiDAR datasets such as Toitū Te Whenua LINZ 1 m LiDAR under CC BY 4.0 and Copernicus GLO-30).
* **Base Maps & Geocoding:** Map tiles © OpenStreetMap contributors, OpenTopoMap, and Esri; location search via Nominatim.
