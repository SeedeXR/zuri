//! Booleans of outlines (union, difference, intersection, either but not both), by i_overlay:
//! of polygons, so curves are flattened first, and what comes out is straight lines.

use i_overlay::core::fill_rule::FillRule;
pub use i_overlay::core::overlay_rule::OverlayRule as Op;
use i_overlay::float::single::SingleFloatOverlay;
use zuri_core::geom::{self, Mat};

/// Polygons: each a closed run of points.
pub type Polygons = Vec<Vec<[f64; 2]>>;

/// The polygons of `path` placed by `m`, its curves flattened to within `tol` (in the units it
/// is placed in).
pub fn polygons(path: &[geom::El], m: &Mat, tol: f32) -> Polygons {
    let mut contours = Vec::new();
    geom::flatten(path, m, tol, &mut contours);
    contours.into_iter().filter(|c| c.pts.len() > 2).map(|c| c.pts.iter().map(|p| [f64::from(p.x), f64::from(p.y)]).collect()).collect()
}

/// `subject` `op` `clip`, each filled by the nonzero rule.
pub fn apply(subject: &Polygons, clip: &Polygons, op: Op) -> Polygons {
    subject.overlay(clip, op, FillRule::NonZero).into_iter().flatten().collect()
}

/// `polygons` as path data: outlines one way round, holes the other, so that they fill by
/// either rule. Places to a thousandth.
pub fn path_data(polygons: &Polygons) -> String {
    let n = |v: f64| ((v * 1000.0).round() / 1000.0 + 0.0).to_string();
    let mut d = String::new();
    for polygon in polygons {
        for (k, [x, y]) in polygon.iter().enumerate() {
            d += &format!("{}{} {} ", if k == 0 { 'M' } else { 'L' }, n(*x), n(*y));
        }
        d += "Z ";
    }
    d.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The area inside polygons with holes the other way round.
    fn area(polygons: &Polygons) -> f64 {
        let twice: f32 = polygons.iter().map(|p| geom::area(&p.iter().map(|&[x, y]| geom::pt(x as f32, y as f32)).collect::<Vec<_>>())).sum();
        f64::from(twice.abs() / 2.0)
    }

    #[test]
    fn two_squares_overlapping_by_a_quarter() {
        let read = |d: &str| polygons(&geom::parse_svg_path(d).unwrap(), &Mat::IDENTITY, 0.01);
        let (a, b) = (read("M0 0 L10 0 L10 10 L0 10 Z"), read("M5 5 L15 5 L15 15 L5 15 Z"));
        let of = |op| area(&apply(&a, &b, op));
        assert_eq!([of(Op::Union), of(Op::Difference), of(Op::Intersect), of(Op::Xor)], [175.0, 75.0, 25.0, 150.0]);
        // (A circle's curves are flattened: within its tolerance of pi r squared.)
        let circle = read("M10 0 C10 5.523 5.523 10 0 10 C-5.523 10 -10 5.523 -10 0 C-10 -5.523 -5.523 -10 0 -10 C5.523 -10 10 -5.523 10 0 Z");
        assert!((area(&circle) - std::f64::consts::PI * 100.0).abs() < 1.0, "{}", area(&circle));
        // (Written back, it reads as it was.)
        let d = path_data(&apply(&a, &b, Op::Intersect));
        assert_eq!(area(&read(&d)), 25.0, "{d}");
    }
}
