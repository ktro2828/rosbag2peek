/// Position in a list of rows.
#[derive(Debug, Default)]
pub struct ListCursor {
    pub index: usize,
    /// Index of the row at the top of the screen.
    top: usize,
    /// Number of rows in the screen, which is known after drawing.
    height: usize,
}

impl ListCursor {
    /// Moves the cursor by the number of rows, which is negative to go up.
    pub fn step(&mut self, amount: isize, len: usize) {
        self.index = self
            .index
            .saturating_add_signed(amount)
            .min(len.saturating_sub(1));
    }

    /// Returns the number of rows to move by a page.
    pub fn page(&self) -> isize {
        self.height.max(1) as isize
    }

    /// Scrolls to show the cursor, and returns the range of rows to draw.
    pub fn visible(&mut self, height: usize, len: usize) -> std::ops::Range<usize> {
        self.height = height;
        self.index = self.index.min(len.saturating_sub(1));
        self.top = self
            .top
            .min(self.index)
            .max((self.index + 1).saturating_sub(height))
            // do not leave blank rows at the bottom
            .min(len.saturating_sub(height));
        self.top..(self.top + height).min(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scroll() {
        let mut cursor = ListCursor::default();
        assert_eq!(cursor.visible(3, 10), 0..3);

        cursor.step(3, 10);
        assert_eq!(cursor.visible(3, 10), 1..4);
        cursor.step(-1, 10);
        assert_eq!(cursor.visible(3, 10), 1..4);
        cursor.step(100, 10);
        assert_eq!(cursor.visible(3, 10), 7..10);

        // rows are removed
        assert_eq!(cursor.visible(3, 2), 0..2);
        assert_eq!(cursor.index, 1);
        assert_eq!(cursor.visible(3, 0), 0..0);
    }
}
