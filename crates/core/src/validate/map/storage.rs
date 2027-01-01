//! A point strictly inside a storage area, including outlines with holes.
use super::{Got, Job};

type Point = [f64; 2];

#[derive(Clone, Copy)]
struct Edge {
    a: Point,
    b: Point,
    from: usize,
    to: usize,
}

impl Edge {
    fn left(self) -> f64 {
        self.a[0].min(self.b[0])
    }

    fn side(self, p: Point) -> f64 {
        let [x, y] = self.a;
        (self.b[0] - x) * (p[1] - y) - (self.b[1] - y) * (p[0] - x)
    }

    fn crosses(self, other: Self) -> bool {
        // Only neighbours can share a vertex, and they cannot double back.
        if self.to == other.from || other.to == self.from {
            let (first, last) = if self.to == other.from {
                (self, other)
            } else {
                (other, self)
            };
            return first.side(last.b) == 0.
                && (0..2).any(|i| (first.b[i] - first.a[i]) * (last.b[i] - last.a[i]) < 0.);
        }
        let apart = |a: Self, b: Self| {
            let (x, y) = (a.side(b.a), a.side(b.b));
            x > 0. && y > 0. || x < 0. && y < 0. || a.a[1].max(a.b[1]) < b.a[1].min(b.b[1])
        };
        !apart(self, other) && !apart(other, self)
    }

    fn crossing(self, y: f64) -> Option<f64> {
        let ([x1, y1], [x2, y2]) = (self.a, self.b);
        ((y1 > y) != (y2 > y)).then(|| x1 + (y - y1) / (y2 - y1) * (x2 - x1))
    }
}

fn contains(edges: &[Edge], p: Point) -> bool {
    let mut inside = false;
    for &e in edges {
        if e.side(p) == 0.
            && (0..2).all(|i| p[i] >= e.a[i].min(e.b[i]) && p[i] <= e.a[i].max(e.b[i]))
        {
            return false;
        }
        if e.crossing(p[1]).is_some_and(|x| x > p[0]) {
            inside = !inside;
        }
    }
    inside
}

pub(super) fn inside(lines: &[Vec<f64>], job: &Job) -> Got<Option<Point>> {
    if lines.is_empty() {
        return Ok(None);
    }
    let mut edges = Vec::new();
    let mut rings = Vec::new();
    for line in lines {
        let mut ring = line.as_chunks::<2>().0;
        if ring.first() == ring.last() && !ring.is_empty() {
            ring = &ring[..ring.len() - 1];
        }
        if ring.len() < 3 {
            return Ok(None);
        }
        let start = edges.len();
        for (i, &a) in ring.iter().enumerate() {
            let j = (i + 1) % ring.len();
            let b = ring[j];
            if a == b {
                return Ok(None);
            }
            edges.push(Edge {
                a,
                b,
                from: start + i,
                to: start + j,
            });
        }
        rings.push(start..edges.len());
    }

    // Reject crossings and touching rings before relying on the order of intersections.
    let mut order: Vec<_> = edges.iter().collect();
    order.sort_unstable_by(|a, b| a.left().total_cmp(&b.left()));
    for (i, &&e) in order.iter().enumerate() {
        if i % 256 == 0 {
            job.go_on()?;
        }
        for &&other in &order[i + 1..] {
            if other.left() > e.a[0].max(e.b[0]) {
                break;
            }
            if e.crosses(other) {
                return Ok(None);
            }
        }
    }

    // Signed triangle areas about a nearby origin keep projected coordinates precise.
    // Nesting determines which rings subtract, regardless of their direction.
    let origin = edges[0].a;
    let mut total = 0.;
    let mut moment = [0.; 2];
    for ring in &rings {
        job.go_on()?;
        let first = edges[ring.start].a;
        let depth = rings
            .iter()
            .filter(|r| r.start != ring.start && contains(&edges[(*r).clone()], first))
            .count();
        let mut area = 0.;
        let mut sum = [0.; 2];
        for &e in &edges[ring.clone()] {
            let weight = e.side(origin);
            area += weight;
            for i in 0..2 {
                sum[i] += weight * ((e.a[i] - origin[i]) + (e.b[i] - origin[i]));
            }
        }
        if !area.is_finite() || area == 0. {
            return Ok(None);
        }
        let sign = if depth % 2 == 0 {
            area.signum()
        } else {
            -area.signum()
        };
        total += sign * area;
        for i in 0..2 {
            moment[i] += sign * sum[i];
        }
    }
    if total <= 0. || !total.is_finite() {
        return Ok(None);
    }
    let centre = [0, 1].map(|i| origin[i] + moment[i] / (3. * total));
    if centre.into_iter().all(f64::is_finite) && contains(&edges, centre) {
        return Ok(Some(centre));
    }

    // Cross the first ring between vertex heights, so the line never follows an edge.
    let first = &edges[rings[0].clone()];
    let low = first.iter().map(|e| e.a[1]).fold(f64::INFINITY, f64::min);
    let high = first
        .iter()
        .map(|e| e.a[1])
        .fold(f64::NEG_INFINITY, f64::max);
    let mut heights: Vec<_> = edges
        .iter()
        .map(|e| e.a[1])
        .filter(|y| (low..=high).contains(y))
        .collect();
    heights.sort_unstable_by(f64::total_cmp);
    let width = |p: &[f64]| p[1] - p[0];
    let band = heights
        .windows(2)
        .max_by(|a, b| width(a).total_cmp(&width(b)))
        .unwrap();
    let y = band[0].midpoint(band[1]);
    let mut xs: Vec<_> = edges.iter().filter_map(|e| e.crossing(y)).collect();
    xs.sort_unstable_by(f64::total_cmp);
    let (spans, rest) = xs.as_chunks::<2>();
    if !rest.is_empty() {
        return Ok(None);
    }
    let widest = spans.iter().max_by(|a, b| width(*a).total_cmp(&width(*b)));
    Ok(widest
        .map(|[a, b]| [a.midpoint(*b), y])
        .filter(|p| contains(&edges, *p)))
}
