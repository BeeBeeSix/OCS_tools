import os, subprocess, threading, tkinter as tk
from tkinter import filedialog, messagebox, ttk
import tkintermapview
from dem_engine import fetch_and_reproject_dem, get_wgs84_utm_epsg
from landxml_writer import write_landxml_surface

OCS_EXE = r"C:\Program Files\Open CAD Studio\OpenCADStudio.exe"

class MapterhornApp:
    def __init__(self, root: tk.Tk):
        self.root = root
        self.root.title("Mapterhorn OSM -> LandXML (Open CAD Studio)")
        self.root.geometry("1080x720")

        self.drag_start = None
        self.selection_poly = None
        self.bbox = (173.9400, -35.2320, 173.9550, -35.2200)

        self.search_var = tk.StringVar()
        self.auto_utm_var = tk.BooleanVar(value=True)
        self.epsg_var = tk.StringVar(value="32760")
        self.zoom_var = tk.IntVar(value=15)
        self.step_var = tk.IntVar(value=2)
        self.surf_var = tk.StringVar(value="Mapterhorn_EG")
        self.bbox_lbl_var = tk.StringVar()
        self.out_var = tk.StringVar(value=os.path.join(os.path.expanduser("~"), "Desktop", "Mapterhorn_Surface.xml"))

        self._build_layout()
        self._draw_selection_box()

    def _build_layout(self):
        ctrl = ttk.Frame(self.root, width=340, padding=10)
        ctrl.pack(side="left", fill="y")
        ctrl.pack_propagate(False)

        ttk.Label(ctrl, text="Map Controls", font=("Segoe UI", 10, "bold")).pack(anchor="w")
        ttk.Label(ctrl, text="• Left-drag: Pan | Scroll: Zoom\n• Right-drag (or Shift+Left): Select area", foreground="#444").pack(anchor="w", pady=(2, 6))
        ttk.Label(ctrl, textvariable=self.bbox_lbl_var, font=("Consolas", 8)).pack(anchor="w", pady=(0, 8))

        form = ttk.LabelFrame(ctrl, text="Coordinate & DEM Settings", padding=8)
        form.pack(fill="x", pady=4)

        ttk.Checkbutton(form, text="Auto WGS84 UTM EPSG", variable=self.auto_utm_var, command=self._update_auto_epsg).grid(row=0, column=0, columnspan=2, sticky="w", pady=2)
        ttk.Label(form, text="Output EPSG Code:").grid(row=1, column=0, sticky="w", pady=4)
        self.epsg_entry = ttk.Entry(form, textvariable=self.epsg_var, width=14, state="disabled")
        self.epsg_entry.grid(row=1, column=1, sticky="e", pady=4)

        ttk.Label(form, text="Max Zoom (auto-fallback):").grid(row=2, column=0, sticky="w", pady=4)
        ttk.Spinbox(form, from_=10, to=18, textvariable=self.zoom_var, width=12).grid(row=2, column=1, sticky="e", pady=4)

        ttk.Label(form, text="Grid Step (px):").grid(row=3, column=0, sticky="w", pady=4)
        ttk.Spinbox(form, from_=1, to=16, textvariable=self.step_var, width=12).grid(row=3, column=1, sticky="e", pady=4)

        ttk.Label(form, text="Surface Name:").grid(row=4, column=0, sticky="w", pady=4)
        ttk.Entry(form, textvariable=self.surf_var, width=14).grid(row=4, column=1, sticky="e", pady=4)

        out_frm = ttk.LabelFrame(ctrl, text="Output LandXML File", padding=8)
        out_frm.pack(fill="x", pady=6)
        ttk.Entry(out_frm, textvariable=self.out_var).pack(fill="x", pady=(0, 4))
        ttk.Button(out_frm, text="Browse...", command=self._browse_out).pack(anchor="e")

        self.export_btn = ttk.Button(ctrl, text="Fetch DEM & Export LandXML", command=self._start_export)
        self.export_btn.pack(fill="x", pady=4)
        ttk.Button(ctrl, text="Open File in Open CAD Studio", command=self._launch_ocs).pack(fill="x", pady=(0, 6))

        self.progress = ttk.Progressbar(ctrl, mode="determinate")
        self.progress.pack(fill="x", pady=(0, 6))
        self.log_box = tk.Text(ctrl, height=9, state="disabled", font=("Consolas", 8))
        self.log_box.pack(fill="both", expand=True)

        # Right panel: Search bar + OpenStreetMap Widget
        right_panel = ttk.Frame(self.root)
        right_panel.pack(side="right", fill="both", expand=True)

        search_bar = ttk.Frame(right_panel, padding=(6, 6))
        search_bar.pack(side="top", fill="x")
        ttk.Label(search_bar, text="Search Location:").pack(side="left", padx=(0, 6))
        search_entry = ttk.Entry(search_bar, textvariable=self.search_var)
        search_entry.pack(side="left", fill="x", expand=True, padx=(0, 6))
        search_entry.bind("<Return>", lambda _e: self._search_location())
        ttk.Button(search_bar, text="Go", command=self._search_location).pack(side="right")

        self.map_widget = tkintermapview.TkinterMapView(right_panel, corner_radius=0)
        self.map_widget.pack(fill="both", expand=True)
        self.map_widget.set_position(-35.2260, 173.9475)
        self.map_widget.set_zoom(14)

        for seq_start, seq_drag in [("<ButtonPress-3>", "<B3-Motion>"), ("<Shift-ButtonPress-1>", "<Shift-B1-Motion>")]:
            self.map_widget.canvas.bind(seq_start, self._on_rect_start)
            self.map_widget.canvas.bind(seq_drag, self._on_rect_drag)

    def _search_location(self):
        query = self.search_var.get().strip()
        if not query:
            return
        self._log(f"Searching: {query}...")
        marker = self.map_widget.set_address(query, marker=False)
        if marker:
            self.map_widget.set_zoom(13)
            lat, lon = self.map_widget.get_position()
            self.bbox = (lon - 0.008, lat - 0.006, lon + 0.008, lat + 0.006)
            self._draw_selection_box()
            self._log(f"Moved to {lat:.4f}, {lon:.4f} (UTM {self.epsg_var.get()})")
        else:
            self._log("Location not found.")

    def _update_auto_epsg(self):
        if self.auto_utm_var.get():
            self.epsg_entry.configure(state="disabled")
            c_lon, c_lat = (self.bbox[0] + self.bbox[2]) / 2.0, (self.bbox[1] + self.bbox[3]) / 2.0
            self.epsg_var.set(str(get_wgs84_utm_epsg(c_lon, c_lat)))
        else:
            self.epsg_entry.configure(state="normal")

    def _on_rect_start(self, event):
        self.drag_start = self.map_widget.convert_canvas_coords_to_decimal_coords(event.x, event.y)

    def _on_rect_drag(self, event):
        if self.drag_start:
            lat2, lon2 = self.map_widget.convert_canvas_coords_to_decimal_coords(event.x, event.y)
            lat1, lon1 = self.drag_start
            self.bbox = (min(lon1, lon2), min(lat1, lat2), max(lon1, lon2), max(lat1, lat2))
            self._draw_selection_box()

    def _draw_selection_box(self):
        min_lon, min_lat, max_lon, max_lat = self.bbox
        self._update_auto_epsg()
        self.bbox_lbl_var.set(f"W: {min_lon:.5f}, S: {min_lat:.5f}\nE: {max_lon:.5f}, N: {max_lat:.5f} (UTM {self.epsg_var.get()})")
        if self.selection_poly:
            self.selection_poly.delete()
        corners = [(max_lat, min_lon), (max_lat, max_lon), (min_lat, max_lon), (min_lat, min_lon)]
        self.selection_poly = self.map_widget.set_polygon(corners, outline_color="#e63946", fill_color="", border_width=2)

    def _browse_out(self):
        path = filedialog.asksaveasfilename(defaultextension=".xml", filetypes=[("LandXML Files", "*.xml")])
        if path:
            self.out_var.set(path)

    def _log(self, msg: str):
        self.root.after(0, lambda m=msg: (self.log_box.configure(state="normal"), self.log_box.insert("end", m + "\n"), self.log_box.see("end"), self.log_box.configure(state="disabled")))

    def _launch_ocs(self):
        out_path = os.path.abspath(self.out_var.get().strip())
        if not os.path.exists(out_path):
            messagebox.showwarning("Missing File", "Export the LandXML file first.")
            return

        # Copy command to clipboard for instant paste if OCS is already running
        cmd_str = f'LANDXMLIMPORT "{out_path}"'
        self.root.clipboard_clear()
        self.root.clipboard_append(cmd_str)

        # Write a temporary .scr startup script for Open CAD Studio
        scr_path = os.path.join(os.path.dirname(out_path), "_ocs_import_landxml.scr")
        with open(scr_path, "w", encoding="utf-8") as f:
            f.write(f'{cmd_str}\n')

        if os.path.exists(OCS_EXE):
            subprocess.Popen([OCS_EXE, "/b", scr_path])
            self._log(f"Launched OCS with script: {cmd_str}")
        else:
            self._log(f"Copied to clipboard: {cmd_str}")
            os.startfile(os.path.dirname(out_path))


    def _start_export(self):
        try:
            epsg, zoom, step = int(self.epsg_var.get().strip()), int(self.zoom_var.get()), int(self.step_var.get())
            surf, out_path = self.surf_var.get().strip() or "Mapterhorn_EG", self.out_var.get().strip()
            if not out_path:
                raise ValueError("Choose an output file path.")
        except Exception as e:
            messagebox.showerror("Input Error", str(e))
            return
        self.export_btn.configure(state="disabled")
        self.progress.configure(value=0)
        threading.Thread(target=self._worker, args=(self.bbox, zoom, step, epsg, surf, out_path), daemon=True).start()

    def _worker(self, bbox, zoom, step, epsg, surf, out_path):
        try:
            rows, cols, northings, eastings, elevs = fetch_and_reproject_dem(
                bbox, zoom, step, epsg,
                progress_cb=lambda v: self.root.after(0, lambda val=v: self.progress.configure(value=val)),
                log_cb=self._log,
            )
            self._log(f"Writing LandXML TIN ({rows * cols:,} pts)...")
            write_landxml_surface(out_path, surf, epsg, rows, cols, northings, eastings, elevs)
            self.root.after(0, lambda: self.progress.configure(value=100))
            self._log("Export complete!")
            self.root.after(0, lambda: messagebox.showinfo("Success", f"Saved LandXML (EPSG:{epsg}):\n{out_path}"))
        except Exception as e:
            err_msg = str(e)
            self._log(f"ERROR: {err_msg}")
            self.root.after(0, lambda msg=err_msg: messagebox.showerror("Error", msg))
        finally:
            self.root.after(0, lambda: self.export_btn.configure(state="normal"))

if __name__ == "__main__":
    root = tk.Tk()
    MapterhornApp(root)
    root.mainloop()
