//! Paper-model unfolding of a triangle/polygon mesh. Pure std, no CAD types.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::PI;

pub type P3 = [f64; 3];
pub type P2 = [f64; 2];
type Key = (usize, usize);
type Item = (usize, Key); // (face, edge)

pub struct Settings { pub tab_width: f64, pub flat_deg: f64, pub tabs: bool, pub labels: bool }
pub struct Fold { pub a: P2, pub b: P2, pub mountain: bool }
pub struct Label { pub number: usize, pub at: P2, pub height: f64, pub angle: f64 }
#[derive(Default)]
pub struct Pattern { pub cuts: Vec<Vec<P2>>, pub folds: Vec<Fold>, pub labels: Vec<Label>, pub islands: usize, pub faces: usize, pub missing_tabs: usize, pub open_edges: usize }

fn sub(a: P3, b: P3) -> P3 { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn dot(a: P3, b: P3) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: P3, b: P3) -> P3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn len(a: P3) -> f64 { dot(a, a).sqrt() }
fn norm(a: P3) -> P3 { let l = len(a); if l > 1e-12 { [a[0] / l, a[1] / l, a[2] / l] } else { [0.0, 0.0, 1.0] } }
fn dist2(a: P2, b: P2) -> f64 { (b[0] - a[0]).hypot(b[1] - a[1]) }
fn key(a: usize, b: usize) -> Key { if a < b { (a, b) } else { (b, a) } }
fn ring_edges(r: &[usize]) -> impl Iterator<Item = (usize, usize)> + '_ { (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()])) }

fn newell(v: &[P3], p: &[usize]) -> P3 {
    ring_edges(p).fold([0.0; 3], |n, (a, b)| { let c = cross(sub(v[a], v[p[0]]), sub(v[b], v[p[0]])); [n[0] + c[0], n[1] + c[1], n[2] + c[2]] })
}
fn normal(v: &[P3], p: &[usize]) -> P3 { norm(newell(v, p)) }
fn area(v: &[P3], p: &[usize]) -> f64 { 0.5 * len(newell(v, p)) }

fn weld(verts: &[P3], faces: &[Vec<usize>], tol: f64) -> (Vec<P3>, Vec<Vec<usize>>) {
    let cell = |p: P3| [(p[0] / tol).round() as i64, (p[1] / tol).round() as i64, (p[2] / tol).round() as i64];
    let mut grid: HashMap<[i64; 3], usize> = HashMap::new();
    let (mut out, mut map) = (Vec::new(), Vec::new());
    for &p in verts {
        let c = cell(p);
        let mut hit = None;
        'find: for x in -1..=1 { for y in -1..=1 { for z in -1..=1 {
            if let Some(&i) = grid.get(&[c[0] + x, c[1] + y, c[2] + z]) {
                let q: P3 = out[i];
                if (0..3).all(|k| (q[k] - p[k]).abs() <= tol) { hit = Some(i); break 'find; }
            }
        }}}
        let i = hit.unwrap_or_else(|| { grid.insert(c, out.len()); out.push(p); out.len() - 1 });
        map.push(i);
    }
    let faces = faces.iter().filter_map(|f| {
        let mut r: Vec<usize> = f.iter().map(|&i| map[i]).collect();
        r.dedup();
        if r.len() > 1 && r.first() == r.last() { r.pop(); }
        (r.len() >= 3).then_some(r)
    }).collect();
    (out, faces)
}

/// Merge coplanar neighbours, comparing each with the seed plane so curves never drift flat.
/// Each result is a list of rings: the outline first, then holes.
fn merge(v: &[P3], faces: &[Vec<usize>], tol_rad: f64, size: f64) -> Vec<Vec<Vec<usize>>> {
    let normals: Vec<P3> = faces.iter().map(|f| normal(v, f)).collect();
    let mut edges: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
    for (i, f) in faces.iter().enumerate() { for (a, b) in ring_edges(f) { edges.entry(key(a, b)).or_default().push(i); } }
    let mut adj = vec![Vec::new(); faces.len()];
    for e in edges.values() { if e.len() == 2 { adj[e[0]].push(e[1]); adj[e[1]].push(e[0]); } }
    let mut order: Vec<usize> = (0..faces.len()).collect();
    let areas: Vec<f64> = faces.iter().map(|f| area(v, f)).collect();
    order.sort_by(|&a, &b| areas[b].total_cmp(&areas[a]));
    let mut seen = vec![false; faces.len()];
    let mut out = Vec::new();
    for seed in order {
        if seen[seed] { continue; }
        seen[seed] = true;
        let (n, o) = (normals[seed], v[faces[seed][0]]);
        let (mut cluster, mut stack) = (vec![seed], vec![seed]);
        while let Some(c) = stack.pop() {
            for &m in &adj[c] {
                if !seen[m] && dot(n, normals[m]) >= tol_rad.cos() && faces[m].iter().all(|&i| dot(sub(v[i], o), n).abs() <= size * 1e-5) {
                    seen[m] = true; cluster.push(m); stack.push(m);
                }
            }
        }
        if cluster.len() == 1 { out.push(vec![faces[seed].clone()]); continue; }
        let directed: HashSet<Key> = cluster.iter().flat_map(|&f| ring_edges(&faces[f])).collect();
        let mut next: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &f in &cluster { for (a, b) in ring_edges(&faces[f]) { if !directed.contains(&(b, a)) { next.entry(a).or_default().push(b); } } }
        let mut rings = Vec::new();
        while let Some(&start) = next.keys().next() {
            let (mut cur, mut ring) = (start, vec![start]);
            while let Some(list) = next.get_mut(&cur) {
                let n = list.remove(0);
                if list.is_empty() { next.remove(&cur); }
                if n == start { break; }
                ring.push(n); cur = n;
            }
            if ring.len() >= 3 { rings.push(ring); }
        }
        rings.sort_by(|a, b| area(v, b).total_cmp(&area(v, a)));
        if !rings.is_empty() { out.push(rings); }
    }
    out
}

fn place(v: &[P3], rings: &[Vec<usize>], va: usize, vb: usize, pa: P2, pb: P2) -> Option<Vec<Vec<P2>>> {
    let ex = norm(sub(v[vb], v[va]));
    let ey = cross(normal(v, &rings[0]), ex);
    let l = dist2(pa, pb);
    if l <= 1e-12 { return None; }
    let (ux, uy) = ((pb[0] - pa[0]) / l, (pb[1] - pa[1]) / l);
    Some(rings.iter().map(|r| r.iter().map(|&i| {
        let d = sub(v[i], v[va]);
        let (x, y) = (dot(d, ex), dot(d, ey));
        [pa[0] + x * ux - y * uy, pa[1] + x * uy + y * ux]
    }).collect()).collect())
}

struct Shape { rings: Vec<Vec<P2>>, lo: P2, hi: P2 }
impl Shape {
    fn new(rings: Vec<Vec<P2>>) -> Self {
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in &rings[0] { for k in 0..2 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
        Shape { rings, lo, hi }
    }
}
fn side(o: P2, a: P2, b: P2) -> f64 { (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]) }
fn crosses(a: P2, b: P2, c: P2, d: P2, e: f64) -> bool {
    let (l, m) = (dist2(a, b), dist2(c, d));
    if l <= e || m <= e { return false; }
    let (p, q, r, s) = (side(a, b, c) / l, side(a, b, d) / l, side(c, d, a) / m, side(c, d, b) / m);
    ((p > e && q < -e) || (p < -e && q > e)) && ((r > e && s < -e) || (r < -e && s > e))
}
fn inside(p: P2, r: &[P2]) -> bool {
    let mut j = r.len() - 1;
    let mut hit = false;
    for i in 0..r.len() {
        let (a, b) = (r[j], r[i]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] { hit = !hit; }
        j = i;
    }
    hit
}
fn edges2(r: &[P2]) -> impl Iterator<Item = (P2, P2)> + '_ { (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()])) }
fn overlap(a: &Shape, b: &Shape, e: f64) -> bool {
    if (0..2).any(|k| a.hi[k] <= b.lo[k] + e || b.hi[k] <= a.lo[k] + e) { return false; }
    for p in &a.rings { for q in &b.rings { for (s, t) in edges2(p) {
        // skip edges of a that cannot reach b
        if (0..2).any(|k| s[k].max(t[k]) < b.lo[k] || s[k].min(t[k]) > b.hi[k]) { continue; }
        if edges2(q).any(|(u, w)| crosses(s, t, u, w, e)) { return true; }
    }}}
    for (s, d) in [(a, b), (b, a)] {
        let r = &s.rings[0];
        let ccw: f64 = edges2(r).map(|(p, q)| side(r[0], p, q)).sum();
        let sign = if ccw > 0.0 { 1.0 } else { -1.0 };
        for (p, q) in edges2(r) {
            let l = dist2(p, q);
            if l <= e { continue; }
            let k = sign * e * 20.0 / l;
            let m = [(p[0] + q[0]) * 0.5 - (q[1] - p[1]) * k, (p[1] + q[1]) * 0.5 + (q[0] - p[0]) * k];
            if inside(m, &d.rings[0]) && !d.rings[1..].iter().any(|h| inside(m, h)) { return true; }
        }
    }
    false
}

fn path_len(p: &[P2]) -> f64 { p.windows(2).map(|w| dist2(w[0], w[1])).sum() }
/// Trapezoid tab outside a counter-clockwise face, along a straight or gently curved path.
fn tooth(path: &[P2], width: f64) -> Vec<P2> {
    let total = path_len(path);
    let tw = width.min(total * 0.35);
    let bevel = (tw * 0.7).min(total * 0.25);
    let offset = |s: f64| {
        let mut done = 0.0;
        let mut i = 0;
        while i + 2 < path.len() && s > done + dist2(path[i], path[i + 1]) { done += dist2(path[i], path[i + 1]); i += 1; }
        let (p, q) = (path[i], path[i + 1]);
        let l = dist2(p, q);
        let (ux, uy) = ((q[0] - p[0]) / l, (q[1] - p[1]) / l);
        [p[0] + ux * (s - done) + uy * tw, p[1] + uy * (s - done) - ux * tw]
    };
    let mut out = vec![path[0], offset(bevel)];
    let mut done = 0.0;
    for w in path.windows(2).take(path.len() - 2) {
        done += dist2(w[0], w[1]);
        if bevel + tw * 0.25 < done && done < total - bevel - tw * 0.25 { out.push(offset(done)); }
    }
    out.push(offset(total - bevel));
    out.push(path[path.len() - 1]);
    out
}
fn split(path: &[P2], count: usize) -> Vec<Vec<P2>> {
    let step = path_len(path) / count as f64;
    let (mut pieces, mut cur, mut room) = (Vec::new(), vec![path[0]], step);
    for w in path.windows(2) {
        let (p, q, l) = (w[0], w[1], dist2(w[0], w[1]));
        let mut used = 0.0;
        while l - used > room + 1e-9 && pieces.len() + 1 < count {
            used += room;
            let m = [p[0] + (q[0] - p[0]) * used / l, p[1] + (q[1] - p[1]) * used / l];
            cur.push(m);
            pieces.push(std::mem::replace(&mut cur, vec![m]));
            room = step;
        }
        room -= l - used;
        cur.push(q);
    }
    pieces.push(cur);
    pieces
}

fn root(p: &mut [usize], mut i: usize) -> usize { while p[i] != i { p[i] = p[p[i]]; i = p[i]; } i }

struct Tabber<'a> { seg: &'a HashMap<Item, (P2, P2)>, shapes: &'a [Shape], islands: &'a [Vec<usize>], island_of: &'a [usize], placed: Vec<Vec<Shape>>, paths: HashMap<Item, Option<Vec<P2>>>, width: f64, eps: f64 }
impl Tabber<'_> {
    /// Put tabs along a connected run of edges. False when not a single tab fits.
    fn run(&mut self, run: &[Item], mountain: bool, folds: &mut Vec<Fold>) -> bool {
        let mut path = vec![self.seg[&run[0]].0];
        path.extend(run.iter().map(|i| self.seg[i].1));
        let mut slim = vec![path[0]];
        for i in 1..path.len() - 1 {
            let (a, b, c) = (*slim.last().unwrap(), path[i], path[i + 1]);
            if side(a, b, c).abs() > self.eps * dist2(a, c) { slim.push(b); }
        }
        slim.push(path[path.len() - 1]);
        let count = if run.len() > 1 { ((path_len(&slim) / (self.width * 3.0)).round() as usize).max(1) } else { 1 };
        let n = self.island_of[run[0].0];
        let mut queue = std::collections::VecDeque::from(split(&slim, count));
        let (mut points, mut made) = (vec![slim[0]], false);
        while let Some(piece) = queue.pop_front() {
            let fit = [1.0, 0.5, 0.25].iter().find_map(|k| {
                let outer = tooth(&piece, self.width * k);
                let mut ring = outer.clone();
                ring.extend(piece[1..piece.len() - 1].iter().rev());
                let shape = Shape::new(vec![ring]);
                let hit = self.islands[n].iter().any(|&f| overlap(&shape, &self.shapes[f], self.eps))
                    || self.placed[n].iter().any(|s| overlap(&shape, s, self.eps));
                (!hit).then_some((outer, shape))
            });
            if let Some((outer, shape)) = fit {
                self.placed[n].push(shape);
                points.extend_from_slice(&outer[1..]);
                folds.extend(piece.windows(2).map(|w| Fold { a: w[0], b: w[1], mountain }));
                made = true;
            } else if path_len(&piece) > self.width * 3.0 {
                for p in split(&piece, 2).into_iter().rev() { queue.push_front(p); }
            } else {
                points.extend_from_slice(&piece[1..]);
            }
        }
        if made {
            for (i, &item) in run.iter().enumerate() { self.paths.insert(item, (i == 0).then(|| points.clone())); }
        }
        made
    }
}

pub fn unfold(verts: &[P3], tris: &[Vec<usize>], cfg: &Settings) -> Pattern {
    let mut out = Pattern::default();
    let size = (0..3).map(|k| verts.iter().map(|p| p[k]).fold(f64::MIN, f64::max) - verts.iter().map(|p| p[k]).fold(f64::MAX, f64::min)).fold(0.0, f64::max);
    if !size.is_finite() || size <= 0.0 { return out; }
    let eps = (size * 1e-6).max(1e-9);
    let (v, mut faces) = weld(verts, tris, eps);
    faces.retain(|f| area(&v, f) > size * size * 1e-10);
    let rings = merge(&v, &faces, cfg.flat_deg.max(0.0).to_radians(), size);
    let n = rings.len();
    out.faces = n;
    if n == 0 { return out; }
    let normals: Vec<P3> = rings.iter().map(|r| normal(&v, &r[0])).collect();
    let areas: Vec<f64> = rings.iter().map(|r| area(&v, &r[0])).collect();

    let mut emap: BTreeMap<Key, Vec<(usize, usize, usize)>> = BTreeMap::new();
    for (f, rs) in rings.iter().enumerate() { for r in rs { for (a, b) in ring_edges(r) { emap.entry(key(a, b)).or_default().push((f, a, b)); } } }
    // angle and fold direction of every manifold edge
    let info: BTreeMap<Key, (f64, bool)> = emap.iter().filter(|(_, e)| e.len() == 2).map(|(&k, e)| {
        let (p, q) = (normals[e[0].0], normals[e[1].0]);
        let dir = norm(sub(v[e[0].2], v[e[0].1]));
        (k, (dot(p, q).clamp(-1.0, 1.0).acos(), dot(cross(p, q), dir) >= 0.0))
    }).collect();
    out.open_edges = emap.len() - info.len();

    // facets of one curved wall (8 sides or more) form a group
    let mut parent: Vec<usize> = (0..n).collect();
    for (k, &(angle, _)) in &info { if angle <= 50f64.to_radians() { let a = root(&mut parent, emap[k][0].0); let b = root(&mut parent, emap[k][1].0); parent[a] = b; } }
    let group: Vec<usize> = (0..n).map(|i| root(&mut parent, i)).collect();
    let mut gsize = vec![0usize; n];
    for &g in &group { gsize[g] += 1; }

    let mut placed: Vec<Shape> = (0..n).map(|_| Shape::new(vec![vec![[0.0; 2]]])).collect();
    let mut todo = vec![true; n];
    let mut hinges: HashSet<Key> = HashSet::new();
    let mut islands: Vec<Vec<usize>> = Vec::new();
    let mut seeds: Vec<usize> = (0..n).collect();
    seeds.sort_by(|&a, &b| (gsize[group[b]] > 2).cmp(&(gsize[group[a]] > 2)).then(areas[b].total_cmp(&areas[a])));
    for seed in seeds {
        if !todo[seed] { continue; }
        todo[seed] = false;
        let (a, b) = (rings[seed][0][0], rings[seed][0][1]);
        placed[seed] = Shape::new(place(&v, &rings[seed], a, b, [0.0, 0.0], [len(sub(v[b], v[a])), 0.0]).unwrap_or_default_rings(&rings[seed]));
        let mut island = vec![seed];
        // (same surface, length, face, ring, edge index, other face)
        let mut cand: Vec<(bool, f64, usize, usize, usize, usize)> = Vec::new();
        let mut cur = seed;
        loop {
            for (ri, r) in rings[cur].iter().enumerate() {
                for (i, (a, b)) in ring_edges(r).enumerate() {
                    let k = key(a, b);
                    if !info.contains_key(&k) { continue; }
                    for &(o, _, _) in &emap[&k] {
                        // a curved wall is only entered from itself, so it unrolls as one strip
                        if o != cur && todo[o] && (group[o] == group[cur] || gsize[group[o]] <= 2) {
                            cand.push((group[o] == group[cur], len(sub(v[b], v[a])), cur, ri, i, o));
                        }
                    }
                }
            }
            let mut found = None;
            while found.is_none() && !cand.is_empty() {
                let best = (1..cand.len()).fold(0, |m, i| if (cand[i].0, cand[i].1) > (cand[m].0, cand[m].1) { i } else { m });
                let (_, _, f, ri, i, o) = cand.remove(best);
                if !todo[o] { continue; }
                let r = &rings[f][ri];
                let (a, b, j) = (r[i], r[(i + 1) % r.len()], (i + 1) % r.len());
                let Some(pts) = place(&v, &rings[o], a, b, placed[f].rings[ri][i], placed[f].rings[ri][j]) else { continue };
                let shape = Shape::new(pts);
                if island.iter().any(|&q| overlap(&shape, &placed[q], eps)) { continue; }
                found = Some((f, key(a, b), o, shape));
            }
            let Some((f, k, o, shape)) = found else { break };
            todo[o] = false;
            hinges.insert(k);
            // join every other collinear edge the two faces share
            let mut here: HashMap<Key, (P2, P2)> = HashMap::new();
            for (ri, r) in rings[f].iter().enumerate() { for (i, (a, b)) in ring_edges(r).enumerate() { here.insert(key(a, b), (placed[f].rings[ri][i], placed[f].rings[ri][(i + 1) % r.len()])); } }
            for (ri, r) in rings[o].iter().enumerate() {
                for (i, (a, b)) in ring_edges(r).enumerate() {
                    if let Some(&(s, e)) = here.get(&key(a, b)) {
                        if dist2(shape.rings[ri][i], e) <= eps * 10.0 && dist2(shape.rings[ri][(i + 1) % r.len()], s) <= eps * 10.0 { hinges.insert(key(a, b)); }
                    }
                }
            }
            placed[o] = shape;
            island.push(o);
            cur = o;
        }
        islands.push(island);
    }
    out.islands = islands.len();

    // chain cut edges that follow one curve: one number per chain
    let cut: Vec<Key> = info.keys().copied().filter(|k| !hinges.contains(k)).collect();
    let index: HashMap<Key, usize> = cut.iter().enumerate().map(|(i, &k)| (k, i)).collect();
    let mut at: BTreeMap<(usize, Key), Vec<Key>> = BTreeMap::new();
    for &k in &cut {
        let s = key(group[emap[&k][0].0], group[emap[&k][1].0]);
        for vert in [k.0, k.1] { at.entry((vert, s)).or_default().push(k); }
    }
    let mut chains: Vec<usize> = (0..cut.len()).collect();
    for (&(x, _), ks) in &at {
        if ks.len() != 2 { continue; }
        let far = |k: Key| if k.0 == x { k.1 } else { k.0 };
        if dot(norm(sub(v[x], v[far(ks[0])])), norm(sub(v[far(ks[1])], v[x]))) > 0.64 {
            let a = root(&mut chains, index[&ks[0]]);
            let b = root(&mut chains, index[&ks[1]]);
            chains[a] = b;
        }
    }
    let chain: HashMap<Key, usize> = cut.iter().enumerate().map(|(i, &k)| (k, root(&mut chains, i))).collect();
    let mut numbers: HashMap<usize, usize> = HashMap::new();
    for k in &cut { let next = numbers.len() + 1; numbers.entry(chain[k]).or_insert(next); }

    // lay islands side by side
    let pad = (cfg.tab_width * 3.0).max(10.0);
    let mut x = 0.0;
    let mut island_of = vec![0; n];
    for (i, isl) in islands.iter().enumerate() {
        let lo: P2 = [0, 1].map(|k| isl.iter().map(|&f| placed[f].lo[k]).fold(f64::MAX, f64::min));
        let hi = isl.iter().map(|&f| placed[f].hi[0]).fold(f64::MIN, f64::max);
        for &f in isl {
            island_of[f] = i;
            let moved = placed[f].rings.iter().map(|r| r.iter().map(|p| [p[0] - lo[0] + x, p[1] - lo[1]]).collect()).collect();
            placed[f] = Shape::new(moved);
        }
        x += hi - lo[0] + pad;
    }
    let mut seg: HashMap<Item, (P2, P2)> = HashMap::new();
    for (f, rs) in rings.iter().enumerate() {
        for (ri, r) in rs.iter().enumerate() {
            for (i, (a, b)) in ring_edges(r).enumerate() { seg.insert((f, key(a, b)), (placed[f].rings[ri][i], placed[f].rings[ri][(i + 1) % r.len()])); }
        }
    }

    for &k in &hinges {
        if info[&k].0 > 35f64.to_radians() { let (a, b) = seg[&(emap[&k][0].0, k)]; out.folds.push(Fold { a, b, mountain: info[&k].1 }); }
    }

    let mut tab = Tabber { seg: &seg, shapes: &placed, islands: &islands, island_of: &island_of, placed: (0..islands.len()).map(|_| Vec::new()).collect(), paths: HashMap::new(), width: cfg.tab_width, eps };
    if cfg.tabs && cfg.tab_width > 0.0 {
        let mut sides: BTreeMap<(usize, usize), Vec<Item>> = BTreeMap::new();
        for &k in &cut {
            let (a, b) = (emap[&k][0].0, emap[&k][1].0);
            let f = if (gsize[group[b]], a) > (gsize[group[a]], b) { b } else { a };
            sides.entry((island_of[f], chain[&k])).or_default().push((f, k));
        }
        let spot = |p: P2| ((p[0] / (eps * 10.0)).round() as i64, (p[1] / (eps * 10.0)).round() as i64);
        for items in sides.values() {
            let starts: HashMap<_, Item> = items.iter().map(|&m| (spot(seg[&m].0), m)).collect();
            let mut next: HashMap<Item, Item> = HashMap::new();
            for &m in items {
                let (p, q) = seg[&m];
                let Some(&o) = starts.get(&spot(q)) else { continue };
                let r = seg[&o].1;
                let l = dist2(p, q) * dist2(q, r);
                if o != m && l > 0.0 && ((q[0] - p[0]) * (r[0] - q[0]) + (q[1] - p[1]) * (r[1] - q[1])) / l > 0.9 { next.insert(m, o); }
            }
            let followers: HashSet<Item> = next.values().copied().collect();
            for &m in items.iter().filter(|m| !followers.contains(m)) {
                let mut run = vec![m];
                while let Some(&o) = next.get(run.last().unwrap()) { if run.len() > items.len() { break; } run.push(o); }
                if tab.run(&run, info[&m.1].1, &mut out.folds) { continue; }
                for &(f, k) in &run {
                    let mountain = info[&k].1;
                    if tab.run(&[(f, k)], mountain, &mut out.folds) { continue; }
                    let other = emap[&k].iter().map(|e| e.0).find(|&o| o != f);
                    if !other.is_some_and(|o| tab.run(&[(o, k)], mountain, &mut out.folds)) { out.missing_tabs += 1; }
                }
            }
        }
    }

    // trace the cut outlines
    let tol = eps * 10.0;
    for isl in &islands {
        let mut grid: HashMap<(i64, i64), usize> = HashMap::new();
        let mut pts: Vec<P2> = Vec::new();
        let mut next: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut id = |p: P2, pts: &mut Vec<P2>| {
            let c = ((p[0] / tol).floor() as i64, (p[1] / tol).floor() as i64);
            for x in -1..=1 { for y in -1..=1 {
                if let Some(&i) = grid.get(&(c.0 + x, c.1 + y)) { if dist2(pts[i], p) <= tol * 1.5 { return i; } }
            }}
            grid.insert(c, pts.len()); pts.push(p); pts.len() - 1
        };
        for &f in isl {
            for r in &rings[f] {
                for (a, b) in ring_edges(r) {
                    let k = key(a, b);
                    if hinges.contains(&k) { continue; }
                    let path = match tab.paths.get(&(f, k)) {
                        Some(None) => continue,
                        Some(Some(p)) => p.clone(),
                        None => { let s = seg[&(f, k)]; vec![s.0, s.1] }
                    };
                    let ids: Vec<usize> = path.iter().map(|&p| id(p, &mut pts)).collect();
                    for w in ids.windows(2) { if w[0] != w[1] { next.entry(w[0]).or_default().push(w[1]); } }
                }
            }
        }
        while let Some(&start) = next.keys().next() {
            let (mut cur, mut prev, mut ring) = (start, None::<P2>, vec![pts[start]]);
            while let Some(list) = next.get_mut(&cur) {
                let mut best = 0;
                if let (Some(p), true) = (prev, list.len() > 1) {
                    let c = pts[cur];
                    let back = (p[1] - c[1]).atan2(p[0] - c[0]);
                    let turn = |i: usize| { let t = (back - (pts[i][1] - c[1]).atan2(pts[i][0] - c[0])).rem_euclid(2.0 * PI); if t == 0.0 { 2.0 * PI } else { t } };
                    best = (1..list.len()).fold(0, |m, i| if turn(list[i]) < turn(list[m]) { i } else { m });
                }
                let n = list.remove(best);
                if list.is_empty() { next.remove(&cur); }
                if n == start { break; }
                prev = Some(pts[cur]); cur = n; ring.push(pts[n]);
            }
            if ring.len() >= 3 { out.cuts.push(ring); }
        }
    }

    if cfg.labels {
        let mut sides: BTreeMap<(usize, bool, usize), Vec<Item>> = BTreeMap::new();
        for &k in &cut { for &(f, _, _) in &emap[&k] { sides.entry((chain[&k], f == emap[&k][0].0, island_of[f])).or_default().push((f, k)); } }
        for ((c, _, _), members) in sides {
            let (a, b) = seg[&members[members.len() / 2]];
            let l = dist2(a, b);
            if l <= eps { continue; }
            let total: f64 = members.iter().map(|m| dist2(seg[m].0, seg[m].1)).sum();
            let height = (cfg.tab_width * 0.45).min(total * 0.22).max(0.8);
            let off = height * 0.8 / l;
            let mut angle = (b[1] - a[1]).atan2(b[0] - a[0]);
            if angle.abs() > PI * 0.5 { angle += PI; }
            out.labels.push(Label { number: numbers[&c], at: [(a[0] + b[0]) * 0.5 - (b[1] - a[1]) * off, (a[1] + b[1]) * 0.5 + (b[0] - a[0]) * off], height, angle });
        }
    }
    out
}

trait OrRings { fn unwrap_or_default_rings(self, r: &[Vec<usize>]) -> Vec<Vec<P2>>; }
impl OrRings for Option<Vec<Vec<P2>>> {
    fn unwrap_or_default_rings(self, r: &[Vec<usize>]) -> Vec<Vec<P2>> { self.unwrap_or_else(|| r.iter().map(|x| vec![[0.0; 2]; x.len()]).collect()) }
}
