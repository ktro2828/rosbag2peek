use crate::worker::SeriesKey;

/// Maximum number of series, which is the number of distinguishable colors.
pub const MAX_SERIES: usize = 8;

/// Values to plot.
pub struct Series<P> {
    pub key: SeriesKey,
    /// Index of the color, which is kept when other series are removed.
    pub slot: usize,
    /// `None` while loading.
    pub points: Option<Result<Vec<P>, String>>,
}

impl<P> Series<P> {
    pub fn name(&self) -> String {
        format!("{} {}", self.key.topic, self.key.source)
    }
}

/// Series to plot, whose time is relative to the start of the bag.
///
/// `P` is the type of points, which depends on the library to draw them.
pub struct SeriesList<P>(pub Vec<Series<P>>);

impl<P> Default for SeriesList<P> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<P> SeriesList<P> {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Adds a series, and returns whether its values must be loaded.
    pub fn add(&mut self, key: SeriesKey) -> Result<bool, String> {
        if self.0.iter().any(|series| series.key == key) {
            return Ok(false);
        }
        let slot = (0..MAX_SERIES)
            .find(|slot| self.0.iter().all(|series| series.slot != *slot))
            .ok_or_else(|| format!("Up to {MAX_SERIES} series can be plotted"))?;
        self.0.push(Series {
            key,
            slot,
            points: None,
        });
        Ok(true)
    }

    /// Sets loaded values, and returns whether they are used. They are ignored if the series has
    /// been removed.
    ///
    /// # Arguments
    /// * `key` - Source of the values.
    /// * `values` - Pairs of the timestamp and the value.
    /// * `start_ns` - Start of the bag.
    /// * `to_point` - Function to make a point from the time in seconds and the value.
    pub fn set_values(
        &mut self,
        key: &SeriesKey,
        values: Result<Vec<(u64, f64)>, String>,
        start_ns: u64,
        to_point: impl Fn(f64, f64) -> P,
    ) -> bool {
        if let Some(series) = self.0.iter_mut().find(|series| series.key == *key) {
            series.points = Some(values.map(|values| {
                values
                    .into_iter()
                    .map(|(ns, value)| to_point(to_relative_sec(ns, start_ns), value))
                    .collect()
            }));
            return true;
        }
        false
    }
}

/// Converts the timestamp to seconds from the start, which can be negative.
pub fn to_relative_sec(ns: u64, start_ns: u64) -> f64 {
    // subtract as integers, since the precision of f64 is not enough for timestamps
    (i128::from(ns) - i128::from(start_ns)) as f64 / 1e9
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::SeriesSource;

    fn key(index: usize) -> SeriesKey {
        SeriesKey {
            topic: "/foo".to_string(),
            source: SeriesSource::Field(index.to_string()),
        }
    }

    #[test]
    fn test_slots() {
        let mut list = SeriesList::<()>::default();
        for i in 0..MAX_SERIES {
            assert_eq!(list.add(key(i)), Ok(true));
        }
        assert_eq!(list.add(key(0)), Ok(false));
        assert!(list.add(key(MAX_SERIES)).is_err());

        // the color of the removed series is reused, and the others are kept
        list.0.remove(2);
        assert_eq!(list.add(key(MAX_SERIES)), Ok(true));
        assert_eq!(list.0[2].slot, 3);
        assert_eq!(list.0.last().unwrap().slot, 2);
    }

    #[test]
    fn test_to_relative_sec() {
        let start = 1_700_000_000_000_000_000;
        assert_eq!(to_relative_sec(start + 1_500_000_000, start), 1.5);
        assert_eq!(to_relative_sec(start - 1_000_000, start), -0.001);
    }
}
