use rospeek_app::series::SeriesList;

/// Time and value.
pub type Point = (f64, f64);

/// Plots of numeric fields, where values are fitted to the visible range of time.
#[derive(Default)]
pub struct PlotView {
    pub series: SeriesList<Point>,
    /// Index of the selected series.
    pub index: usize,
    /// Visible range of time, or `None` to show all.
    range: Option<[f64; 2]>,
}

impl PlotView {
    pub fn step(&mut self, amount: isize) {
        self.index = self
            .index
            .saturating_add_signed(amount)
            .min(self.series.0.len().saturating_sub(1));
    }

    /// Removes the selected series.
    pub fn remove(&mut self) {
        if self.index < self.series.0.len() {
            self.series.0.remove(self.index);
            self.step(0);
            if let Some([start, end]) = self.range {
                self.set_range(start, end - start);
            }
        }
    }

    /// Shows the whole range of time.
    pub fn fit(&mut self) {
        self.range = None;
    }

    /// Moves the range by the ratio to its width, within the data.
    pub fn pan(&mut self, ratio: f64) {
        let [start, end] = self.range();
        let width = end - start;
        self.set_range(start + width * ratio, width);
    }

    /// Changes the width of the range by the factor, keeping the center if possible.
    pub fn zoom(&mut self, factor: f64) {
        let [start, end] = self.range();
        // messages are rarely more frequent than this
        let width = ((end - start) * factor).max(1e-3);
        self.set_range((start + end - width) / 2.0, width);
    }

    /// Sets the range, which is moved into the data. All data is shown if it is wider than them.
    fn set_range(&mut self, start: f64, width: f64) {
        self.range = self
            .full_range()
            .filter(|[full_start, full_end]| width < full_end - full_start)
            .map(|[full_start, full_end]| {
                // unlike `clamp`, this does not panic with rounding errors
                let start = start.min(full_end - width).max(full_start);
                [start, start + width]
            });
    }

    /// Returns the visible range of time.
    pub fn range(&self) -> [f64; 2] {
        self.range
            .or_else(|| self.full_range())
            .unwrap_or([0.0, 1.0])
    }

    /// Returns the range of time including all series, or `None` if there are no values.
    fn full_range(&self) -> Option<[f64; 2]> {
        let points = || {
            self.series
                .0
                .iter()
                .filter_map(|series| series.points.as_ref()?.as_ref().ok())
        };
        let start = points()
            .filter_map(|points| points.first())
            .map(|point| point.0)
            .reduce(f64::min);
        let end = points()
            .filter_map(|points| points.last())
            .map(|point| point.0)
            .reduce(f64::max);
        let (start, end) = (start?, end?);
        Some(if start < end {
            [start, end]
        } else {
            [start - 0.5, start + 0.5]
        })
    }
}

/// Returns points to draw the range of time, which are sorted by time.
///
/// The minimum and the maximum of each of `buckets` divisions are taken, so that peaks are kept
/// while drawing is fast for any number of points. The points next to the range are included to
/// draw lines to the edges.
pub fn sample(points: &[Point], [start, end]: [f64; 2], buckets: usize) -> Vec<Point> {
    let first = points
        .partition_point(|point| point.0 < start)
        .saturating_sub(1);
    let last = (points.partition_point(|point| point.0 <= end) + 1).min(points.len());
    let points = &points[first..last.max(first)];
    if points.len() <= buckets * 2 {
        return points.to_vec();
    }

    let width = (end - start) / buckets as f64;
    let to_bucket = |point: &Point| ((point.0 - start) / width).floor();
    points
        .chunk_by(|a, b| to_bucket(a) == to_bucket(b))
        .flat_map(|chunk| {
            let compare = |a: &&Point, b: &&Point| a.1.total_cmp(&b.1);
            let min = chunk.iter().min_by(compare).copied();
            let max = chunk.iter().max_by(compare).copied();
            let ordered = if min.map(|point| point.0) <= max.map(|point| point.0) {
                [min, max]
            } else {
                [max, min]
            };
            ordered.into_iter().flatten()
        })
        .collect()
}

/// Returns the range of values of lines in the range of time with margins.
pub fn value_bounds(samples: &[Vec<Point>], [start, end]: [f64; 2]) -> [f64; 2] {
    let values = || {
        let inside = samples
            .iter()
            .flatten()
            .filter(|point| (start..=end).contains(&point.0))
            .map(|point| point.1);
        // lines can cross the edges, even if there are no points in the range
        let edges = samples
            .iter()
            .flat_map(|points| [start, end].map(|time| interpolate(points, time)))
            .flatten();
        inside.chain(edges)
    };
    let (Some(min), Some(max)) = (values().reduce(f64::min), values().reduce(f64::max)) else {
        return [0.0, 1.0];
    };
    let margin = if min < max {
        (max - min) * 0.05
    } else {
        // enough for the precision of large values
        (min.abs() * 0.05).max(0.5)
    };
    [min - margin, max + margin]
}

/// Returns the value of the line at the time, or `None` if it is out of the line.
fn interpolate(points: &[Point], time: f64) -> Option<f64> {
    let next = points.partition_point(|point| point.0 < time);
    let after = points.get(next)?;
    if after.0 == time {
        return Some(after.1);
    }
    let before = points.get(next.checked_sub(1)?)?;
    Some(before.1 + (after.1 - before.1) * (time - before.0) / (after.0 - before.0))
}

/// Returns the latest value at the time.
pub fn value_at(points: &[Point], time: f64) -> Option<f64> {
    let next = points.partition_point(|point| point.0 <= time);
    Some(points[next.checked_sub(1)?].1)
}

/// Formats a value with enough digits to read.
pub fn format_value(value: f64) -> String {
    if value != 0.0 && !(1e-4..1e9).contains(&value.abs()) {
        return format!("{value:.4e}");
    }
    let text = format!("{value:.6}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Formats a value on an axis, with digits enough to distinguish values in the width.
pub fn format_tick(value: f64, width: f64) -> String {
    let digits = (2.0 - width.log10().floor()).clamp(0.0, 9.0) as usize;
    format!("{value:.digits$}")
}

#[cfg(test)]
mod tests {
    use rospeek_app::worker::{SeriesKey, SeriesSource};

    use super::*;

    fn add(view: &mut PlotView, path: &str, times: impl Iterator<Item = u64>) {
        let key = SeriesKey {
            topic: "/foo".to_string(),
            source: SeriesSource::Field(path.to_string()),
        };
        view.series.add(key.clone()).unwrap();
        let values = times.map(|time| (time, 0.0)).collect();
        view.series
            .set_values(&key, Ok(values), 0, |time, value| (time, value));
    }

    fn view() -> PlotView {
        let mut view = PlotView::default();
        add(&mut view, "x", (0..=10).map(|i| i * 1_000_000_000));
        view
    }

    #[test]
    fn test_range_with_rounding_errors() {
        for start in [1, 334_567_891, 7_123_456_789] {
            let mut view = PlotView::default();
            add(&mut view, "x", [start, start + 71_130_000_007].into_iter());
            for factor in [2.0, 0.5, 0.3, 2.0, 0.7, 0.1, 3.0, 100.0] {
                view.zoom(factor);
                view.pan(-10.0);
                view.pan(10.0);
                view.pan(0.1);
                let ([start, end], [full_start, full_end]) =
                    (view.range(), view.full_range().unwrap());
                assert!(full_start <= start && start < end && end <= full_end + 1e-9);
            }
        }
    }

    #[test]
    fn test_remove_long_series() {
        let mut view = view();
        add(&mut view, "y", (0..=3).map(|i| i * 1_000_000_000));
        view.zoom(0.5);
        assert_eq!(view.range(), [2.5, 7.5]);
        view.remove();
        assert_eq!(view.range(), [0.0, 3.0]);
        view.pan(0.5);
        assert_eq!(view.range(), [0.0, 3.0]);
    }

    #[test]
    fn test_pan_and_zoom() {
        let mut view = view();
        assert_eq!(view.range(), [0.0, 10.0]);
        view.pan(0.5);
        assert_eq!(view.range(), [0.0, 10.0]);

        view.zoom(0.5);
        assert_eq!(view.range(), [2.5, 7.5]);
        view.pan(-1.0);
        assert_eq!(view.range(), [0.0, 5.0]);
        view.pan(0.5);
        assert_eq!(view.range(), [2.5, 7.5]);

        view.zoom(100.0);
        assert_eq!(view.range(), [0.0, 10.0]);
        for _ in 0..100 {
            view.zoom(0.5);
        }
        let [start, end] = view.range();
        assert!(start < end);
    }

    #[test]
    fn test_zoom_while_loading() {
        let mut view = PlotView::default();
        view.zoom(0.5);
        view.pan(0.5);
        assert_eq!(view.range, None);
    }

    #[test]
    fn test_sample() {
        let points: Vec<_> = (0..1000)
            .map(|i| (i as f64, if i == 500 { 9.0 } else { 0.0 }))
            .collect();

        let sampled = sample(&points, [0.0, 999.0], 10);
        assert!(sampled.len() <= 22);
        assert!(sampled.contains(&(500.0, 9.0)));
        assert!(sampled.is_sorted_by(|a, b| a.0 <= b.0));

        // neighbors are included
        assert_eq!(
            sample(&points, [10.5, 11.5], 10),
            [(10.0, 0.0), (11.0, 0.0), (12.0, 0.0)]
        );
        assert_eq!(sample(&[], [0.0, 1.0], 10), []);
    }

    #[test]
    fn test_value_bounds() {
        let samples = [vec![(0.0, 100.0), (1.0, 0.0), (2.0, 10.0)]];
        assert_eq!(value_bounds(&samples, [1.0, 2.0]), [-0.5, 10.5]);
        assert_eq!(value_bounds(&samples, [0.5, 1.0]), [-2.5, 52.5]);
        // there are no points in the range, but the line crosses it
        assert_eq!(
            value_bounds(&samples, [1.0 + 0.25, 1.0 + 0.75]),
            [2.25, 7.75]
        );
        assert_eq!(value_bounds(&samples, [3.0, 4.0]), [0.0, 1.0]);
        assert_eq!(value_bounds(&[], [0.0, 1.0]), [0.0, 1.0]);
    }

    #[test]
    fn test_format_value() {
        assert_eq!(format_value(100.0), "100");
        assert_eq!(format_value(-0.25), "-0.25");
        assert_eq!(format_value(0.00001), "1.0000e-5");
        assert_eq!(format_value(0.0), "0");
    }

    #[test]
    fn test_value_at() {
        let points = [(1.0, 10.0), (2.0, 20.0)];
        assert_eq!(value_at(&points, 0.5), None);
        assert_eq!(value_at(&points, 1.5), Some(10.0));
        assert_eq!(value_at(&points, 2.0), Some(20.0));
    }

    #[test]
    fn test_format_tick() {
        assert_eq!(format_tick(12.3456, 70.0), "12.3");
        assert_eq!(format_tick(12.3456, 0.05), "12.3456");
        assert_eq!(format_tick(12345.6, 1000.0), "12346");
    }
}
