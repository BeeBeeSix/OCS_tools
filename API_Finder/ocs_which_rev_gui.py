#!/usr/bin/env python3
"""OCS build/rev finder (GUI).

Finds which Open CAD Studio build is running (via its MCP server, `--mcp`) or
resolves a rev you type in, then shows the Cargo.toml line to pin a plugin to.
Standard library only (tkinter). Settings are remembered in ~/.ocs_which_rev.json
"""
import queue
import threading
import tkinter as tk
from tkinter import ttk
from pathlib import Path
import json
import re
import subprocess
import urllib.request

META = {
    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
    "io.modelcontextprotocol/clientInfo": {"name": "ocs-which-rev", "version": "1"},
    "io.modelcontextprotocol/clientCapabilities": {},
}

REPO_PROFILES = {
    "HakanSeven12/OpenCADStudio": "C:/Program Files/Open CAD Studio/OpenCADStudio.exe",
    "BeeBeeSix/MyOpenCADStudio": "U:/GITHUB/MyOpenCADStudio/target/release/OpenCADStudio.exe",
}


class Mcp:
    """Minimal newline-delimited JSON-RPC client for `OpenCADStudio --mcp`."""

    def __init__(self, exe):
        self.p = subprocess.Popen(
            [exe, "--mcp"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        self.n = 0

    def rpc(self, method, params):
        self.n += 1
        self.p.stdin.write(
            json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}) + "\n"
        )
        self.p.stdin.flush()
        line = self.p.stdout.readline()
        if not line:
            raise RuntimeError("MCP server closed: " + (self.p.stderr.read() or "no stderr"))
        msg = json.loads(line)
        if "error" in msg:
            raise RuntimeError(msg["error"])
        return msg["result"]

    def tool(self, name, args):
        r = self.rpc("tools/call", {"name": name, "arguments": args, "_meta": META})
        s = r.get("structuredContent")
        if s is None:
            raise RuntimeError(r)
        return s

    def close(self):
        try:
            self.p.stdin.close()
            self.p.wait(timeout=5)
        except Exception:
            self.p.kill()


def find_bridges(obj, out):
    """Collect every `bridge` identity dict anywhere in a payload."""
    if isinstance(obj, dict):
        b = obj.get("bridge")
        if isinstance(b, dict) and "build_rev" in b:
            out.append(b)
        for v in obj.values():
            find_bridges(v, out)
    elif isinstance(obj, list):
        for v in obj:
            find_bridges(v, out)


def get(url):
    req = urllib.request.Request(url, headers={"User-Agent": "ocs-which-rev"})
    with urllib.request.urlopen(req, timeout=20) as r:
        return r.read().decode("utf-8", errors="replace")


def ls_remote_tags(repo):
    """{tag: commit sha} from `git ls-remote --tags` (peeled commits win)."""
    out = subprocess.run(
        ["git", "ls-remote", "--tags", f"https://github.com/{repo}"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=60,
        check=True,
    ).stdout
    tags = {}
    for line in out.splitlines():
        sha, ref = line.split("\t")
        name = ref[len("refs/tags/"):]
        if name.endswith("^{}"):
            tags[name[:-3]] = sha
        else:
            tags.setdefault(name, sha)
    return tags


LOCAL_REPO_DIR = Path("U:/GITHUB/MyOpenCADStudio")


def find_api_version_in_text(text):
    m = re.search(r"API_VERSION\s*(?::\s*u32)?\s*=\s*(\d+)", text)
    return int(m.group(1)) if m else None
def resolve(rev, repo):
    """short rev -> (full sha, [tags], api_version or None)."""
    short = rev.split("-")[0]
    if not re.fullmatch(r"[0-9a-f]{7,40}", short):
        return None, [], None
    full, tags = None, []

    # 1. Resolve full SHA & tags from GitHub
    try:
        host = "api." + "github.com"
        full = json.loads(get(f"https://{host}/repos/{repo}/commits/{short}"))["sha"]
    except Exception:
        pass
    try:
        allt = ls_remote_tags(repo)
        hit = [(t, s) for t, s in allt.items() if s.startswith(short)]
        if hit:
            full = full or hit[0][1]
            tags = [t for t, s in hit]
    except Exception:
        pass

    ref = full or short
    api = None

    # 2. Try local git repo first (works even for unpushed local commits)
    if LOCAL_REPO_DIR.exists():
        try:
            ls = subprocess.run(
                ["git", "-C", str(LOCAL_REPO_DIR), "ls-tree", "-r", "--name-only", ref, "crates/ocs_plugin_api/src"],
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=10,
                check=True,
            ).stdout.splitlines()
            for fpath in ls:
                if fpath.endswith(".rs"):
                    content = subprocess.run(
                        ["git", "-C", str(LOCAL_REPO_DIR), "show", f"{ref}:{fpath}"],
                        capture_output=True,
                        text=True,
                        encoding="utf-8",
                        errors="replace",
                        timeout=10,
                        check=True,
                    ).stdout
                    api = find_api_version_in_text(content)
                    if api is not None:
                        break
        except Exception:
            pass

    # 3. Fallback to GitHub raw files across known candidate paths
    if api is None:
        raw_host = "raw." + "githubusercontent.com"
        candidates = (
            "crates/ocs_plugin_api/src/manifest.rs",
            "crates/ocs_plugin_api/src/lib.rs",
            "crates/ocs_plugin_api/src/version_info.rs",
            "crates/ocs_plugin_api/src/version.rs",
        )
        for path in candidates:
            try:
                api = find_api_version_in_text(get(f"https://{raw_host}/{repo}/{ref}/{path}"))
                if api is not None:
                    break
            except Exception:
                continue

    return full or short, tags, api


def report(rev, repo, version=None, out=print):
    out(f"  OCS version : {version or '?'}")
    out(f"  build_rev   : {rev}")
    if rev.endswith("-dirty"):
        out("  WARNING     : dirty local build - uncommitted changes, no release pin matches exactly.")
    try:
        full, tags, api = resolve(rev, repo)
    except Exception as e:
        out(f"  (could not resolve on GitHub: {e})")
        return
    if not full:
        out("  (build_rev is not a commit hash - cannot resolve)")
        return
    out(f"  full commit : {full}" + ("" if len(full) == 40 else "   (short - GitHub API unreachable; Cargo accepts it)"))
    out(f"  release tag : {', '.join(tags) if tags else '(none - not a tagged release in this repo)'}")
    out(f"  API_VERSION : {api if api is not None else '?'}")
    label = tags[0] if tags else f"commit {full[:12]}"
    out("")
    out(f"  # {label} (Plugin API {api})")
    out(f'  ocs_plugin_api = {{ git = "https://github.com/{repo}", rev = "{full}", features = ["host"] }}')
    out(f"  # plugin.toml: api_version = {api}")


def query_session(exe, out=print):
    """Ask the running editor via MCP; returns [(version, build_rev, profile)]."""
    c = Mcp(exe)
    try:
        found = []
        try:
            find_bridges(c.rpc("server/discover", {"_meta": META}), found)
        except Exception:
            pass
        sessions = c.tool("ocs_sessions", {"launch_if_none": False})
        find_bridges(sessions, found)
        if not found:
            out("No `bridge` identity in the reply. Raw ocs_sessions reply:")
            out(json.dumps(sessions, indent=2)[:3000])
        seen, res = set(), []
        for b in found:
            k = (b.get("version"), b["build_rev"])
            if k not in seen:
                seen.add(k)
                res.append((b.get("version"), b["build_rev"], b.get("build_profile", "?")))
        return res
    finally:
        c.close()


SETTINGS = Path.home() / ".ocs_which_rev.json"
DEFAULT_REPO = "HakanSeven12/OpenCADStudio"
DEFAULTS = {
    "repo": DEFAULT_REPO,
    "exe": REPO_PROFILES[DEFAULT_REPO],
    "skip_mcp": False,
    "rev": "",
}


def load_settings():
    try:
        data = {**DEFAULTS, **json.loads(SETTINGS.read_text(encoding="utf-8"))}
        if not data.get("exe") and data.get("repo") in REPO_PROFILES:
            data["exe"] = REPO_PROFILES[data["repo"]]
        return data
    except Exception:
        return dict(DEFAULTS)
class App(tk.Tk):
    def __init__(self):
        super().__init__()
        self.title("OCS build / rev finder")
        self.geometry("820x520")
        s = load_settings()
        self.repo = tk.StringVar(value=s["repo"])
        self.exe = tk.StringVar(value=s["exe"])
        self.skip = tk.BooleanVar(value=s["skip_mcp"])
        self.rev = tk.StringVar(value=s["rev"])

        f = ttk.Frame(self, padding=10)
        f.pack(fill="x")
        f.columnconfigure(1, weight=1)

        ttk.Label(f, text="GitHub repo (owner/name)").grid(row=0, column=0, sticky="w")
        self.repo_cb = ttk.Combobox(
            f, textvariable=self.repo, values=list(REPO_PROFILES.keys())
        )
        self.repo_cb.grid(row=0, column=1, sticky="ew", padx=6, pady=2)
        self.repo_cb.bind("<<ComboboxSelected>>", self.on_repo_selected)

        ttk.Checkbutton(
            f,
            text="Skip MCP (type the build rev myself)",
            variable=self.skip,
            command=self.refresh,
        ).grid(row=1, column=0, columnspan=2, sticky="w", pady=4)

        ttk.Label(f, text="OpenCADStudio executable").grid(row=2, column=0, sticky="w")
        self.exe_cb = ttk.Combobox(
            f, textvariable=self.exe, values=list(REPO_PROFILES.values())
        )
        self.exe_cb.grid(row=2, column=1, sticky="ew", padx=6, pady=2)

        ttk.Label(f, text="Build rev / commit / tag-commit").grid(row=3, column=0, sticky="w")
        self.rev_e = ttk.Entry(f, textvariable=self.rev)
        self.rev_e.grid(row=3, column=1, sticky="ew", padx=6, pady=2)

        bar = ttk.Frame(self, padding=(10, 0))
        bar.pack(fill="x")
        self.go = ttk.Button(bar, text="Find rev", command=self.run)
        self.go.pack(side="left")
        ttk.Button(bar, text="Copy Cargo.toml line", command=self.copy_line).pack(side="left", padx=6)
        ttk.Label(bar, text="(OCS must be running unless MCP is skipped)").pack(side="left")

        self.text = tk.Text(self, wrap="none", font=("Consolas", 10))
        self.text.pack(fill="both", expand=True, padx=10, pady=10)
        self.q = queue.Queue()
        self.refresh()
        self.after(100, self.poll)
        self.protocol("WM_DELETE_WINDOW", self.close)

    def on_repo_selected(self, _event=None):
        selected = self.repo.get().strip()
        if selected in REPO_PROFILES:
            self.exe.set(REPO_PROFILES[selected])

    def refresh(self):
        st = "disabled" if self.skip.get() else "normal"
        self.exe_cb.config(state=st)
        self.rev_e.config(state="normal" if self.skip.get() else "disabled")

    def log(self, msg):  # thread-safe: worker threads only touch the queue
        self.q.put(("log", msg))

    def poll(self):
        try:
            while True:
                kind, val = self.q.get_nowait()
                if kind == "log":
                    self.text.insert("end", val + "\n")
                    self.text.see("end")
                else:
                    self.go.config(state="normal")
        except queue.Empty:
            pass
        self.after(100, self.poll)

    def run(self):
        self.text.delete("1.0", "end")
        repo = self.repo.get().strip().strip("/")
        if not re.fullmatch(r"[\w.-]+/[\w.-]+", repo):
            return self.log("Repo must look like owner/name.")
        self.go.config(state="disabled")
        args = (repo, self.skip.get(), self.exe.get().strip(), self.rev.get().strip())
        threading.Thread(target=self.work, args=args, daemon=True).start()

    def work(self, repo, skip, exe, rev):
        try:
            if skip:
                if not rev:
                    return self.log("Type a build rev (e.g. 8e5f39f6ee04).")
                self.log(f"Repo {repo}")
                report(rev, repo, out=self.log)
            else:
                if not exe:
                    return self.log("Pick the OpenCADStudio executable, or tick Skip MCP.")
                self.log("Asking the running editor via MCP…")
                builds = query_session(exe, self.log)
                if not builds:
                    self.log("No running OCS session found - start Open CAD Studio first.")
                for version, brev, profile in builds:
                    self.log(f"\nSession build ({profile}) - repo {repo}:")
                    report(brev, repo, version, out=self.log)
        except Exception as e:
            self.log(f"ERROR: {e}")
        finally:
            self.q.put(("done", None))

    def copy_line(self):
        lines = self.text.get("1.0", "end").splitlines()
        for i, line in enumerate(lines):
            if line.strip().startswith("ocs_plugin_api ="):
                start = max(0, i - 1)
                end = min(len(lines), i + 2)
                block = "\n".join(l.strip() for l in lines[start:end])
                self.clipboard_clear()
                self.clipboard_append(block)
                return

    def close(self):
        try:
            SETTINGS.write_text(
                json.dumps(
                    {
                        "repo": self.repo.get(),
                        "exe": self.exe.get(),
                        "skip_mcp": self.skip.get(),
                        "rev": self.rev.get(),
                    }
                ),
                encoding="utf-8",
            )
        except Exception:
            pass
        self.destroy()


if __name__ == "__main__":
    App().mainloop()
