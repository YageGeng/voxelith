//! Add up what several sources give at every speed.

/// All sources of a network as a single line with bends: the torque that they give together
/// falls with the speed, and each of them only takes part below its own free speed.
///
/// A balance asks for many loads in a row, so the sums for each stretch are worked out once.
#[derive(Clone, Debug, Default)]
pub(super) struct Curve(Vec<Stretch>);

/// The line below the free speed of one source, down to that of the next slower one.
#[derive(Clone, Copy, Debug)]
struct Stretch {
    /// The torque at a standstill if only the sources so far would count.
    stall: f64,
    /// How much of that goes with every turn more.
    slope: f64,
    /// The torque at the upper end.
    least: f64,
}

impl FromIterator<(f64, f64)> for Curve {
    /// Combine sources, each with its torque at a standstill and its free speed.
    fn from_iter<T: IntoIterator<Item = (f64, f64)>>(sources: T) -> Self {
        let mut sources = Vec::from_iter(sources);
        // The fastest one gives something at speeds at which nobody else does.
        sources.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
        let (mut stall, mut slope) = (0., 0.);
        let stretches = sources.into_iter().map(|(torque, free)| {
            let least = stall - slope * free;
            stall += torque;
            slope += torque / free;
            Stretch {
                stall,
                slope,
                least,
            }
        });
        Self(stretches.collect())
    }
}

impl Curve {
    /// Find the speed at which the sources give just this torque. Whoever would have to turn
    /// faster than its wind only turns along.
    pub(super) fn speed(&self, pull: f64) -> f64 {
        let end = self.0.partition_point(|it| it.least < pull);
        let stretch = self.0.get(end.max(1) - 1);
        stretch.map_or(0., |it| ((it.stall - pull) / it.slope).max(0.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Leave the sources out one after the other that are too slow, as the rule says.
    fn slowly(mut sources: Vec<(f64, f64)>, pull: f64) -> f64 {
        loop {
            let stall: f64 = sources.iter().map(|it| it.0).sum();
            let slope: f64 = sources.iter().map(|it| it.0 / it.1).sum();
            let speed = ((stall - pull) / slope).max(0.);
            let before = sources.len();
            sources.retain(|it| it.1 > speed);
            if sources.len() == before || sources.is_empty() {
                return speed;
            }
        }
    }

    /// The bends change nothing about the result for any number of sources and any load.
    #[test]
    fn bends_match_the_rule() {
        let all: Vec<_> = (1..40)
            .map(|n: u32| {
                let mixed = f64::from(n * 7919 % 101);
                (50. + mixed * 30., 4. + f64::from(n * 31 % 17))
            })
            .collect();
        for count in [1, 2, 3, 10, 39] {
            let sources = &all[..count];
            let curve: Curve = sources.iter().copied().collect();
            let most: f64 = sources.iter().map(|it| it.0).sum();
            for step in 0..=60 {
                let pull = most * f64::from(step) / 50.;
                let [new, old] =
                    [curve.speed(pull), slowly(sources.to_vec(), pull)];
                assert!(
                    (new - old).abs() < 1e-9,
                    "{count} {pull}: {new} {old}"
                );
            }
        }
        assert_eq!(Curve::default().speed(0.), 0.);
        assert_eq!(Curve::default().speed(5.), 0.);
    }
}
