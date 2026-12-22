import os
import threading
import tkinter as tk
from tkinter import filedialog, messagebox, ttk
import tkintermapview

from dem_engine import fetch_and_reproject_dem
from landxml_writer import write_landxml_surface


class MapterhornApp:
    def __init__(self, root: tk.Tk):
        self.root = root
        self.root.title("Mapterhorn OSM Selector -> LandXML Surface")
        self.root.geometry("1040x680")

        self.drag_start = None
        self.selection_poly = None
        self.bbox = (173.9400, -35.2320, 173.9550, -35.2200)  # Default: Kerikeri

        self.epsg_var = tk.StringVar(value="2193")  # NZTM2000 default
        self.zoom_var = tk.IntVar(value=15)
        self.step_var = tk.IntVar(value=2)
        self.surf_var = tk.StringVar(value="Mapterhorn_EG")
        self.bbox_lbl_var = tk.StringVar()
        self.out_var = tk.StringVar(
            value=os.path.join(os.path.expanduser("~"), "Desktop", "Mapterhorn_Surface.xml")
        )

        self._build_layout()
        self._draw_selection_box()

    def _build_layout(self):
        # Left panel: Controls
        ctrl = ttk.Frame(self.root, width=330, padding=10)
        ctrl.pack(side="left", fill="y")
        ctrl.pack_propagate(False)

        ttk.Label(ctrl, text="Map Controls", font=("Segoe UI", 10, "bold")).pack(anchor="w")
        ttk.Label(
            ctrl,
            text="• Left-drag: Pan map\n• Scroll wheel: Zoom\n• Right-drag (or Shift+Left-drag): Draw box",
            foreground="#444",
        ).pack(anchor="w", pady=(2, 8))

        ttk.Label(ctrl, textvariable=self.bbox_lbl_var, font=("Consolas", 8)).pack(anchor="w", pady=(0, 10))

        # Parameters
        form = ttk.LabelFrame(ctrl, text="Export Parameters", padding=8)
        form.pack(fill="x", pady=4)

        ttk.Label(form, text="Output EPSG Code:").grid(row=0, column=0, sticky="w", pady=4)
        ttk.Entry(form, textvariable=self.epsg_var, width=14).grid(row=0, column=1, sticky="e", pady=4)

        ttk.Label(form, text="DEM Zoom (13-17):").grid(row=1, column=0, sticky="w", pady=4)
        ttk.Spinbox(form, from_=11, to=18, textvariable=self.zoom_var, width=12).grid(row=1, column=1, sticky="e", pady=4)

        ttk.Label(form, text="Grid Step (px):").grid(row=2, column=0, sticky="w", pady=4)
        ttk.Spinbox(form, from_=1, to=16, textvariable=self.step_var, width=12).grid(row=2, column=1, sticky="e", pady=4)

        ttk.Label(form, text="Surface Name:").grid(row=3, column=0, sticky="w", pady=4)
        ttk.Entry(form, textvariable=self.surf_var, width=14).grid(row=3, column=1, sticky="e", pady=4)

        # Output file
        out_frm = ttk.LabelFrame(ctrl, text="Output LandXML File", padding=8)
        out_frm.pack(fill="x", pady=8)
        ttk.Entry(out_frm, textvariable=self.out_var).pack(fill="x", pady=(0, 4))
        ttk.Button(out_frm, text="Browse...", command=self._browse_out).pack(anchor="e")

        self.export_btn = ttk.Button(ctrl, text="Fetch DEM & Export LandXML", command=self._start_export)
        self.export_btn.pack(fill="x", pady=6)

        self.progress = ttk.Progressbar(ctrl, mode="determinate")
        self.progress.pack(fill="x", pady=(0, 8))

        self.log_box = tk.Text(ctrl, height=10, state="disabled", font=("Consolas", 8))
        self.log_box.pack(fill="both", expand=True)

        # Right panel: OpenStreetMap Widget
        map_frame = ttk.Frame(self.root)
        map_frame.pack(side="right", fill="both", expand=True)

        self.map_widget = tkintermapview.TkinterMapView(map_frame, corner_radius=0)
        self.map_widget.pack(fill="both", expand=True)
        self.map_widget.set_position(-35.2260, 173.9475)  # Kerikeri, NZ
        self.map_widget.set_zoom(14)

        # Bind rectangle selection events on the underlying map canvas
        canvas = self.map_widget.canvas
        canvas.bind("<ButtonPress-3>", self._on_rect_start)
        canvas.bind("<B3-Motion>", self._on_rect_drag)
        canvas.bind("<Shift-ButtonPress-1>", self._on_rect_start)
        canvas.bind("<Shift-B1-Motion>", self._on_rect_drag)

    def _on_rect_start(self, event):
        self.drag_start = self.map_widget.convert_canvas_coords_to_decimal_coords(event.x, event.y)

    def _on_rect_drag(self, event):
        if not self.drag_start:
            return
        lat2, lon2 = self.map_widget.convert_canvas_coords_to_decimal_coords(event.x, event.y)
        lat1, lon1 = self.drag_start
        self.bbox = (min(lon1, lon2), min(lat1, lat2), max(lon1, lon2), max(lat1, lat2))
        self._draw_selection_box()

    def _draw_selection_box(self):
        min_lon, min_lat, max_lon, max_lat = self.bbox
        self.bbox_lbl_var.set(
            f"W: {min_lon:.5f}, S: {min_lat:.5f}\nE: {max_lon:.5f}, N: {max_lat:.5f}"
        )
        if self.selection_poly:
            self.selection_poly.delete()
        corners = [(max_lat, min_lon), (max_lat, max_lon), (min_lat, max_lon), (min_lat, min_lon)]
        self.selection_poly = self.map_widget.set_polygon(
            corners, outline_color="#e63946", fill_color="", border_width=2
        )

    def _browse_out(self):
        path = filedialog.asksaveasfilename(
            defaultextension=".xml", filetypes=[("LandXML Files", "*.xml")]
        )
        if path:
            self.out_var.set(path)

    def _log(self, msg: str):
        def _append():
            self.log_box.configure(state="normal")
            self.log_box.insert("end", msg + "\n")
            self.log_box.see("end")
            self.log_box.configure(state="disabled")
        self.root.after(0, _append)

    def _start_export(self):
        try:
            epsg = int(self.epsg_var.get().strip())
            zoom = int(self.zoom_var.get())
            step = int(self.step_var.get())
            surf = self.surf_var.get().strip() or "Mapterhorn_EG"
            out_path = self.out_var.get().strip()
            if not out_path:
                raise ValueError("Choose an output file path.")
        except Exception as e:
            messagebox.showerror("Input Error", str(e))
            return

        self.export_btn.configure(state="disabled")
        self.progress.configure(value=0)
        threading.Thread(
            target=self._worker, args=(self.bbox, zoom, step, epsg, surf, out_path), daemon=True
        ).start()

    def _worker(self, bbox, zoom, step, epsg, surf, out_path):
        try:
            rows, cols, northings, eastings, elevs = fetch_and_reproject_dem(
                bbox, zoom, step, epsg,
                progress_cb=lambda v: self.root.after(0, lambda: self.progress.configure(value=v)),
                log_cb=self._log,
            )
            self._log(f"Writing LandXML TIN ({rows * cols:,} pts)...")
            write_landxml_surface(out_path, surf, epsg, rows, cols, northings, eastings, elevs)
            self.root.after(0, lambda: self.progress.configure(value=100))
            self._log("Export complete!")
            self.root.after(0, lambda: messagebox.showinfo("Success", f"Saved:\n{out_path}"))
        except Exception as e:
            err_msg = str(e)
            self._log(f"ERROR: {err_msg}")
            self.root.after(0, lambda msg=err_msg: messagebox.showerror("Error", msg))

        finally:
            self.root.after(0, lambda: self.export_btn.configure(state="normal"))


if __name__ == "__main__":
    root = tk.Tk()
    app = MapterhornApp(root)
    root.mainloop()
