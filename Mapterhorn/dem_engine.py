import math
from io import BytesIO
import numpy as np
import requests
from PIL import Image
from pyproj import Transformer

EARTH_HALF_CIRCUMFERENCE = 20_037_508.342_789_244
TILE_HOST = "tiles." + "mapterhorn.com"
TILE_URL = f"https://{TILE_HOST}" + "/{z}/{x}/{y}.webp"

def get_wgs84_utm_epsg(lon: float, lat: float) -> int:
    """Compute the WGS84 UTM EPSG code (32601-32660 North, 32701-32760 South)."""
    zone = max(1, min(60, int(math.floor((lon + 180.0) / 6.0)) + 1))
    return (32600 + zone) if lat >= 0.0 else (32700 + zone)

def lon_lat_to_tile(lon: float, lat: float, z: int) -> tuple[int, int]:
    """Convert WGS84 (lon, lat) to XYZ tile indices at zoom z."""
    n = 1 << z
    x = int(math.floor((lon + 180.0) / 360.0 * n))
    lat_rad = math.radians(lat)
    y = int(
        math.floor(
            (1.0 - math.log(math.tan(lat_rad) + (1.0 / math.cos(lat_rad))) / math.pi)
            / 2.0
            * n
        )
    )
    return max(0, min(n - 1, x)), max(0, min(n - 1, y))

def tile_bounds_3857(z: int, x: int, y: int) -> tuple[float, float, float, float]:
    """Return [min_x, min_y, max_x, max_y] in EPSG:3857 meters for tile (z, x, y)."""
    n = 1 << z
    tile_span = (2.0 * EARTH_HALF_CIRCUMFERENCE) / n
    min_x = -EARTH_HALF_CIRCUMFERENCE + x * tile_span
    max_x = min_x + tile_span
    max_y = EARTH_HALF_CIRCUMFERENCE - y * tile_span
    min_y = max_y - tile_span
    return min_x, min_y, max_x, max_y

def decode_terrarium_webp(webp_bytes: bytes) -> np.ndarray:
    """Decode 512x512 Terrarium RGB WebP bytes into a 2D float32 elevation array."""
    img = Image.open(BytesIO(webp_bytes)).convert("RGB")
    arr = np.asarray(img, dtype=np.float32)
    return (arr[:, :, 0] * 256.0 + arr[:, :, 1] + (arr[:, :, 2] / 256.0)) - 32768.0

def _try_download_zoom(session, bbox, z, progress_cb=None):
    """Attempt to download and stitch all tiles for bbox at zoom z. Returns None on 404."""
    min_lon, min_lat, max_lon, max_lat = bbox
    x_min, y_max = lon_lat_to_tile(min_lon, min_lat, z)
    x_max, y_min = lon_lat_to_tile(max_lon, max_lat, z)
    nx_tiles, ny_tiles = x_max - x_min + 1, y_max - y_min + 1
    total_tiles = nx_tiles * ny_tiles

    tile_size = 512
    mosaic = np.zeros((ny_tiles * tile_size, nx_tiles * tile_size), dtype=np.float32)
    done = 0

    for ty in range(y_min, y_max + 1):
        for tx in range(x_min, x_max + 1):
            resp = session.get(TILE_URL.format(z=z, x=tx, y=ty), timeout=30)
            if resp.status_code == 404:
                return None
            resp.raise_for_status()
            r_off, c_off = (ty - y_min) * tile_size, (tx - x_min) * tile_size
            mosaic[r_off : r_off + tile_size, c_off : c_off + tile_size] = decode_terrarium_webp(resp.content)
            done += 1
            if progress_cb:
                progress_cb((done / total_tiles) * 60.0)

    return mosaic, x_min, y_min, x_max, y_max

def fetch_and_reproject_dem(bbox, zoom, step, target_epsg, progress_cb=None, log_cb=None):
    """Fetch Mapterhorn tiles with automatic zoom fallback on 404, clip, and reproject."""
    session = requests.Session()
    session.headers.update({"User-Agent": "Mapterhorn-LandXML-GUI/1.0"})

    result = None
    active_zoom = zoom
    for z_try in range(zoom, 9, -1):
        if log_cb:
            log_cb(f"Trying zoom {z_try}...")
        result = _try_download_zoom(session, bbox, z_try, progress_cb)
        if result is not None:
            active_zoom = z_try
            break
        if log_cb:
            log_cb(f"Zoom {z_try} returned 404 (no high-res coverage), stepping down...")

    if result is None:
        raise RuntimeError("No Mapterhorn tiles found for this bounding box down to zoom 10.")

    mosaic, x_min, y_min, x_max, y_max = result
    if log_cb and active_zoom != zoom:
        log_cb(f"Using fallback zoom {active_zoom}.")

    tl_min_x, _, _, tl_max_y = tile_bounds_3857(active_zoom, x_min, y_min)
    _, br_min_y, br_max_x, _ = tile_bounds_3857(active_zoom, x_max, y_max)

    total_rows, total_cols = mosaic.shape
    px_w = (br_max_x - tl_min_x) / total_cols
    px_h = (tl_max_y - br_min_y) / total_rows

    xs_3857 = tl_min_x + (np.arange(total_cols) + 0.5) * px_w
    ys_3857 = tl_max_y - (np.arange(total_rows) + 0.5) * px_h

    to_3857 = Transformer.from_crs("EPSG:4326", "EPSG:3857", always_xy=True)
    req_min_x, req_min_y = to_3857.transform(bbox[0], bbox[1])
    req_max_x, req_max_y = to_3857.transform(bbox[2], bbox[3])

    col_mask = (xs_3857 >= req_min_x) & (xs_3857 <= req_max_x)
    row_mask = (ys_3857 >= req_min_y) & (ys_3857 <= req_max_y)

    sub_elev = mosaic[np.ix_(row_mask, col_mask)][::step, ::step]
    sub_xs = xs_3857[col_mask][::step]
    sub_ys = ys_3857[row_mask][::step]

    rows, cols = sub_elev.shape
    if rows < 2 or cols < 2:
        raise ValueError("Selected rectangle is too small for the available zoom/step.")

    if log_cb:
        log_cb(f"Reprojecting {rows * cols:,} points to EPSG:{target_epsg}...")

    grid_x, grid_y = np.meshgrid(sub_xs, sub_ys)
    to_target = Transformer.from_crs("EPSG:3857", f"EPSG:{target_epsg}", always_xy=True)
    eastings, northings = to_target.transform(grid_x.ravel(), grid_y.ravel())

    return rows, cols, northings, eastings, sub_elev.ravel()
