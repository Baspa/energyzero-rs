//! The clock the client reads the current time from.

use jiff::Timestamp;

/// A source of the current time, like the PSR-20 clock the PHP package accepts.
///
/// The client reads it to decide which day "today" is and which price applies right now, and
/// [`EnergyZero::now`](crate::EnergyZero::now) returns its time.
/// [`SystemClock`] is the default. A [`Timestamp`] is a clock that always reads that instant,
/// and so is any closure that returns a `Timestamp`, which makes the time easy to control in
/// tests:
///
/// ```
/// use energyzero::EnergyZero;
/// use energyzero::jiff::Timestamp;
///
/// let noon: Timestamp = "2026-12-02T11:00:00Z".parse()?;
/// let client = EnergyZero::builder().clock(noon).build()?;
///
/// let client = EnergyZero::builder()
///     .clock(|| Timestamp::now())
///     .build()?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub trait Clock: Send + Sync {
    /// The current time.
    fn now(&self) -> Timestamp;
}

/// The system's clock, which the client uses unless told otherwise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// A clock that is stopped at this instant.
impl Clock for Timestamp {
    fn now(&self) -> Timestamp {
        *self
    }
}

/// A closure that reads the current time.
impl<F> Clock for F
where
    F: Fn() -> Timestamp + Send + Sync,
{
    fn now(&self) -> Timestamp {
        self()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_clock_reads_the_current_time() {
        let before = Timestamp::now();
        let now = SystemClock.now();

        assert!(now >= before);
        assert!(now <= Timestamp::now());
    }

    #[test]
    fn a_timestamp_is_a_stopped_clock() {
        let instant: Timestamp = "2026-12-02T11:00:00Z".parse().unwrap();

        assert_eq!(instant.now(), instant);
        assert_eq!(instant.now(), instant);
    }

    #[test]
    fn closures_are_clocks() {
        let instant: Timestamp = "2026-12-02T11:00:00Z".parse().unwrap();
        let clock = move || instant;

        assert_eq!(Clock::now(&clock), instant);
    }
}
