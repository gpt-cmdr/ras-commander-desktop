//! Pick a jump point using the even-odd fill of all the rings together.
type Point = [f64; 2];

pub(super) fn inside(lines: &[Vec<f64>]) -> Option<Point> {
    let mut edges = Vec::new();
    let mut centre = None;
    for line in lines {
        let ring = line.as_chunks::<2>().0;
        for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            if a != b {
                edges.push((a, b));
            }
        }
        if centre.is_none() && !edges.is_empty() {
            let n = edges.len() as f64;
            centre = Some([0, 1].map(|i| edges.iter().map(|e| e.0[i]).sum::<f64>() / n));
        }
    }
    let centre = centre?;
    let crossings = |y: f64| {
        edges
            .iter()
            .filter(move |(a, b)| (a[1] > y) != (b[1] > y))
            .map(move |&([x1, y1], [x2, y2])| x1 + (y - y1) / (y2 - y1) * (x2 - x1))
    };
    let [x, y] = centre;
    let on_edge = edges.iter().any(|&(a, b)| {
        (0..2).all(|i| (a[i].min(b[i])..=a[i].max(b[i])).contains(&centre[i]))
            && (x - a[0]) * (b[1] - a[1]) == (y - a[1]) * (b[0] - a[0])
    });
    if !on_edge && crossings(y).filter(|&v| v > x).count() % 2 == 1 {
        return Some(centre);
    }

    let mut heights: Vec<_> = edges.iter().map(|(a, _)| a[1]).collect();
    heights.sort_unstable_by(f64::total_cmp);
    let width = |p: &[f64; 2]| p[1] - p[0];
    let widest = |a: &&[f64; 2], b: &&[f64; 2]| width(a).total_cmp(&width(b));
    let gap = heights.array_windows().max_by(widest)?;
    let middle = gap[0].midpoint(gap[1]);
    // A figure eight can pinch shut exactly at the middle.
    for y in [middle, gap[0].midpoint(middle)] {
        let mut xs: Vec<_> = crossings(y).collect();
        xs.sort_unstable_by(f64::total_cmp);
        if let Some(span) = xs.as_chunks::<2>().0.iter().max_by(widest) {
            let x = span[0].midpoint(span[1]);
            if span[0] < x && x < span[1] {
                return Some([x, y]);
            }
        }
    }
    None
}
