//! Distances that the pointer or the wheel moves by.

/// Turns distances into whole steps and keeps what is left over for the next one. Rounding every
/// single one would lose slow movements or make them faster.
#[derive(Debug, Default)]
pub(crate) struct Rest(f64);

impl Rest {
    pub(crate) fn add(&mut self, distance: f64) -> i32 {
        if !distance.is_finite() {
            return 0;
        }
        let exact = self.0 + distance.clamp(-30_000.0, 30_000.0);
        let whole = exact.trunc();
        self.0 = exact - whole;
        whole as i32
    }
}

#[cfg(test)]
mod tests {
    use super::Rest;

    #[test]
    fn slow_movements_add_up() {
        let mut rest = Rest::default();
        let moved: i32 = (0..100).map(|_| rest.add(0.4)).sum();
        assert_eq!(moved, 40);
        let moved: i32 = (0..100).map(|_| rest.add(-1.5)).sum();
        assert_eq!(moved, -150);
        assert_eq!(rest.add(f64::NAN), 0);
        assert_eq!(rest.add(f64::NEG_INFINITY), 0);
        assert_eq!(rest.add(1e300), 30_000);
        assert_eq!(rest.add(7.0), 7);
    }
}
