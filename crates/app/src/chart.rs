//! Lines for the charts, as SVG path commands.

use std::fmt::Write;

/// Draws `points` (0 to 100, below 0 for a gap) from left to right. With more
/// points than pixels, each pixel shows the highest one, so no peak is lost.
pub fn line(points: &[f32], width: f32, height: f32) -> String {
    let mut path = String::new();
    if points.len() < 2 || width < 2.0 || height < 2.0 {
        return path;
    }
    let columns = points.len().min(width as usize);
    let mut pen_down = false;
    for column in 0..columns {
        let (from, to) = (column * points.len() / columns, (column + 1) * points.len() / columns);
        let value = points[from..to].iter().copied().fold(-1.0, f32::max);
        if value < 0.0 {
            pen_down = false;
            continue;
        }
        let x = column as f32 / (columns - 1) as f32 * width;
        // One pixel of room above and below keeps the stroke inside.
        let y = 1.0 + (1.0 - value.min(100.0) / 100.0) * (height - 2.0);
        let _ = write!(path, "{} {x:.1} {y:.1} ", if pen_down { 'L' } else { 'M' });
        pen_down = true;
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_the_width_and_keeps_peaks_and_gaps() {
        assert_eq!(line(&[0.0, 100.0], 10.0, 12.0), "M 0.0 11.0 L 10.0 1.0 ");
        assert_eq!(line(&[5.0], 10.0, 10.0), "");
        assert_eq!(line(&[0.0, -1.0, 0.0], 10.0, 12.0).matches('M').count(), 2);
        let mut many = vec![0.0; 1000];
        many[503] = 100.0;
        assert!(line(&many, 100.0, 12.0).contains(" 1.0 "));
    }
}
