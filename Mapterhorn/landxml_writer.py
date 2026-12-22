from datetime import datetime
import numpy as np


def write_landxml_surface(
    out_path: str,
    surf_name: str,
    epsg: int,
    rows: int,
    cols: int,
    northings: np.ndarray,
    eastings: np.ndarray,
    elevations: np.ndarray,
):
    """Write a LandXML 1.2 TIN file with Northing Easting Elevation vertex order."""
    now = datetime.now()
    date_str = now.strftime("%Y-%m-%d")
    time_str = now.strftime("%H:%M:%S")

    with open(out_path, "w", encoding="utf-8") as f:
        f.write('<?xml version="1.0" encoding="UTF-8"?>\n')
        f.write(
            '<LandXML xmlns="http://landxml.org" '
            'xmlns:xsi="http://w3.org" '
            'xsi:schemaLocation="http://landxml.org '
            'http://landxml.org" '
            f'version="1.2" date="{date_str}" time="{time_str}">\n'
        )
        f.write("  <Units>\n")
        f.write(
            '    <Metric areaUnit="squareMeter" linearUnit="meter" volumeUnit="cubicMeter" '
            'temperatureUnit="celsius" pressureUnit="milliBars" angularUnit="decimal degrees" '
            'directionUnit="decimal degrees"/>\n'
        )
        f.write("  </Units>\n")
        f.write(f'  <CoordinateSystem epsgCode="{epsg}" horizontalCoordinateSystemName="EPSG:{epsg}"/>\n')
        f.write("  <Surfaces>\n")
        f.write(f'    <Surface name="{surf_name}">\n')
        f.write('      <Definition surfType="TIN">\n')
        f.write("        <Pnts>\n")

        # Write 1-based vertices in Northing Easting Elevation order
        for idx in range(len(elevations)):
            f.write(
                f'          <P id="{idx + 1}">'
                f"{northings[idx]:.4f} {eastings[idx]:.4f} {elevations[idx]:.4f}</P>\n"
            )

        f.write("        </Pnts>\n")
        f.write("        <Faces>\n")

        # Triangulate grid cells into counter-clockwise TIN triangles
        for r in range(rows - 1):
            row_start = r * cols + 1
            next_row_start = (r + 1) * cols + 1
            for c in range(cols - 1):
                p1 = row_start + c
                p2 = row_start + c + 1
                p3 = next_row_start + c
                p4 = next_row_start + c + 1
                f.write(f"          <F>{p1} {p3} {p4}</F>\n")
                f.write(f"          <F>{p1} {p4} {p2}</F>\n")

        f.write("        </Faces>\n")
        f.write("      </Definition>\n")
        f.write("    </Surface>\n")
        f.write("  </Surfaces>\n")
        f.write("</LandXML>\n")
