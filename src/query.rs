//! Typed options for the `prices` endpoint.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use crate::error::{Error, Result};
use crate::types::{EnergyType, Interval, PriceType};

/// Which prices to read, overriding the client's defaults where set.
///
/// Every [`PriceQuery`] carries these options, and
/// [`EnergyZero::current_price`](crate::EnergyZero::current_price) takes them on their own.
/// Electricity is available per [`Interval::Quarter`] or [`Interval::Hour`] and gas only per
/// [`Interval::Day`]; gas without an interval uses `Day`, whatever the client's default
/// interval. Any other combination fails with [`Error::UnsupportedInterval`] before a request
/// is sent.
///
/// ```
/// use energyzero::{EnergyType, PriceOptions, PriceType};
///
/// let gas = PriceOptions::new()
///     .energy_type(EnergyType::Gas)
///     .price_type(PriceType::AllInWithVat);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[must_use]
pub struct PriceOptions {
    interval: Option<Interval>,
    energy_type: Option<EnergyType>,
    price_type: Option<PriceType>,
}

impl PriceOptions {
    /// No overrides: the client's defaults apply.
    pub const fn new() -> Self {
        Self {
            interval: None,
            energy_type: None,
            price_type: None,
        }
    }

    /// Reads prices at this interval instead of the client's default.
    pub const fn interval(mut self, interval: Interval) -> Self {
        self.interval = Some(interval);
        self
    }

    /// Reads prices for this energy type instead of the client's default.
    pub const fn energy_type(mut self, energy_type: EnergyType) -> Self {
        self.energy_type = Some(energy_type);
        self
    }

    /// Reads this price type instead of the client's default.
    pub const fn price_type(mut self, price_type: PriceType) -> Self {
        self.price_type = Some(price_type);
        self
    }

    /// Fills in the client's defaults and checks that the API offers the combination.
    pub(crate) fn resolve(self, defaults: Defaults) -> Result<ResolvedOptions> {
        let energy_type = self.energy_type.unwrap_or(defaults.energy_type);

        let interval = match energy_type {
            // Gas only has daily prices, so the default interval (meant for electricity)
            // doesn't apply.
            EnergyType::Gas => match self.interval {
                None | Some(Interval::Day) => Interval::Day,
                Some(interval) => return Err(Error::unsupported(interval, energy_type)),
            },
            EnergyType::Electricity => match self.interval.unwrap_or(defaults.interval) {
                Interval::Day => return Err(Error::unsupported(Interval::Day, energy_type)),
                interval => interval,
            },
        };

        Ok(ResolvedOptions {
            interval,
            energy_type,
            price_type: self.price_type.unwrap_or(defaults.price_type),
        })
    }
}

/// Which prices to fetch: a period of whole days, plus optional [`PriceOptions`].
///
/// The days are calendar days in the client's time zone (`Europe/Amsterdam` unless configured
/// otherwise), from midnight on the start date up to midnight after the end date. The result
/// holds the slots that start in that period. The API serves Dutch days, so the client requests
/// every Dutch day the period touches, as the PHP package does.
///
/// ```
/// use energyzero::jiff::civil::date;
/// use energyzero::{EnergyType, Interval, PriceQuery, PriceType};
///
/// // Today's prices, with the client's defaults.
/// let today = PriceQuery::today();
///
/// // Quarter-hour market prices without VAT for two days.
/// let range = PriceQuery::new(date(2026, 11, 12), date(2026, 11, 13))
///     .interval(Interval::Quarter)
///     .price_type(PriceType::Market);
///
/// // All-in gas prices for a day.
/// let gas = PriceQuery::day(date(2026, 11, 13))
///     .energy_type(EnergyType::Gas)
///     .price_type(PriceType::AllInWithVat);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct PriceQuery {
    period: Period,
    options: PriceOptions,
}

/// The days a query covers. `Today` and `Tomorrow` resolve when the request is sent, in the
/// client's time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Period {
    Today,
    Tomorrow,
    Dates { start: Date, end: Date },
}

impl PriceQuery {
    const fn with_period(period: Period) -> Self {
        Self {
            period,
            options: PriceOptions::new(),
        }
    }

    /// The prices from the start of `start` through the end of `end`, both included.
    ///
    /// Sending a query whose `start` comes after its `end` fails with
    /// [`Error::InvalidDateRange`].
    pub const fn new(start: Date, end: Date) -> Self {
        Self::with_period(Period::Dates { start, end })
    }

    /// The prices for a single day.
    pub const fn day(date: Date) -> Self {
        Self::new(date, date)
    }

    /// The prices for the current day in the client's time zone, determined when the request is
    /// sent.
    pub const fn today() -> Self {
        Self::with_period(Period::Today)
    }

    /// The prices for the next day in the client's time zone, determined when the request is
    /// sent.
    ///
    /// The API publishes the next day's electricity prices around 14:00 UTC. A gas day's price
    /// is published around 05:00 UTC, when that gas day starts. Before that, the request fails
    /// with [`Error::NoPrices`].
    pub const fn tomorrow() -> Self {
        Self::with_period(Period::Tomorrow)
    }

    /// Fetches prices at this interval instead of the client's default.
    pub const fn interval(mut self, interval: Interval) -> Self {
        self.options = self.options.interval(interval);
        self
    }

    /// Fetches prices for this energy type instead of the client's default.
    pub const fn energy_type(mut self, energy_type: EnergyType) -> Self {
        self.options = self.options.energy_type(energy_type);
        self
    }

    /// Reads this price type instead of the client's default.
    pub const fn price_type(mut self, price_type: PriceType) -> Self {
        self.options = self.options.price_type(price_type);
        self
    }

    /// The query's interval, energy type and price type overrides.
    pub const fn options(self) -> PriceOptions {
        self.options
    }

    /// Resolves the query into the period's instants and the options, relative to `now` in
    /// `time_zone`.
    pub(crate) fn resolve(
        self,
        now: Timestamp,
        time_zone: &TimeZone,
        defaults: Defaults,
    ) -> Result<ResolvedQuery> {
        // Like the PHP package: the options first, then the dates.
        let options = self.options.resolve(defaults)?;

        let (start, end) = match self.period {
            Period::Today => {
                let today = time_zone.to_datetime(now).date();
                (today, today)
            }
            Period::Tomorrow => {
                let tomorrow = time_zone.to_datetime(now).date().tomorrow()?;
                (tomorrow, tomorrow)
            }
            Period::Dates { start, end } => (start, end),
        };

        if start > end {
            return Err(Error::InvalidDateRange { start, end });
        }

        Ok(ResolvedQuery {
            from: time_zone.to_timestamp(start.at(0, 0, 0, 0))?,
            till: time_zone.to_timestamp(end.tomorrow()?.at(0, 0, 0, 0))?,
            options,
        })
    }
}

/// The client's defaults, which fill in what a query leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Defaults {
    pub(crate) interval: Interval,
    pub(crate) energy_type: EnergyType,
    pub(crate) price_type: PriceType,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            interval: Interval::Hour,
            energy_type: EnergyType::Electricity,
            price_type: PriceType::MarketWithVat,
        }
    }
}

/// Options with the defaults filled in and the combination checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResolvedOptions {
    pub(crate) interval: Interval,
    pub(crate) energy_type: EnergyType,
    pub(crate) price_type: PriceType,
}

impl ResolvedOptions {
    /// The query parameters for one Dutch day, in the order the PHP package sends them.
    pub(crate) fn params(self, date: Date) -> [(&'static str, String); 3] {
        [
            ("energyType", self.energy_type.api_value().to_owned()),
            ("date", date.strftime("%d-%m-%Y").to_string()),
            ("interval", self.interval.api_value().to_owned()),
        ]
    }
}

/// A query resolved into the period `[from, till)` and its options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResolvedQuery {
    pub(crate) from: Timestamp,
    pub(crate) till: Timestamp,
    pub(crate) options: ResolvedOptions,
}

impl ResolvedQuery {
    /// Whether a slot that starts at `start` belongs to the period.
    pub(crate) fn contains(&self, start: Timestamp) -> bool {
        self.from <= start && start < self.till
    }

    /// The Dutch days the period touches, newest first: a response for a day also holds the
    /// day before it, so the client can skip every other day.
    pub(crate) fn api_dates(&self, api_time_zone: &TimeZone) -> Result<Vec<Date>> {
        let first = api_time_zone.to_datetime(self.from).date();
        let last_instant = self.till.checked_sub(SignedDuration::from_nanos(1))?;
        let mut day = api_time_zone.to_datetime(last_instant).date();
        let mut dates = Vec::new();

        loop {
            dates.push(day);
            if day <= first {
                break;
            }
            day = day.yesterday()?;
        }

        Ok(dates)
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn amsterdam() -> TimeZone {
        TimeZone::get("Europe/Amsterdam").unwrap()
    }

    fn ts(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn now() -> Timestamp {
        ts("2026-11-13T09:35:00Z")
    }

    fn resolve(query: PriceQuery) -> ResolvedQuery {
        query
            .resolve(now(), &amsterdam(), Defaults::default())
            .unwrap()
    }

    fn api_dates(query: PriceQuery, time_zone: &TimeZone) -> Vec<String> {
        query
            .resolve(now(), time_zone, Defaults::default())
            .unwrap()
            .api_dates(&amsterdam())
            .unwrap()
            .into_iter()
            .map(|day| day.strftime("%d-%m-%Y").to_string())
            .collect()
    }

    #[test]
    fn a_dutch_winter_day_runs_from_23_00_to_23_00_utc() {
        let query = resolve(PriceQuery::day(date(2026, 11, 13)));

        assert_eq!(query.from, ts("2026-11-12T23:00:00Z"));
        assert_eq!(query.till, ts("2026-11-13T23:00:00Z"));
        assert!(query.contains(ts("2026-11-13T22:45:00Z")));
        assert!(!query.contains(ts("2026-11-13T23:00:00Z")));
    }

    #[test]
    fn a_dutch_summer_day_runs_from_22_00_to_22_00_utc() {
        let query = resolve(PriceQuery::day(date(2026, 7, 15)));

        assert_eq!(query.from, ts("2026-07-14T22:00:00Z"));
        assert_eq!(query.till, ts("2026-07-15T22:00:00Z"));
    }

    #[test]
    fn the_day_the_clocks_go_back_lasts_25_hours() {
        let query = resolve(PriceQuery::day(date(2026, 10, 25)));

        assert_eq!(
            query.till.duration_since(query.from),
            SignedDuration::from_hours(25)
        );
    }

    #[test]
    fn today_and_tomorrow_use_the_time_zone() {
        // 23:30 UTC on 13 November is already 14 November in Amsterdam.
        let late_evening = ts("2026-11-13T23:30:00Z");
        let resolve_at = |query: PriceQuery, time_zone: &TimeZone| {
            query
                .resolve(late_evening, time_zone, Defaults::default())
                .unwrap()
        };

        assert_eq!(
            resolve_at(PriceQuery::today(), &amsterdam()).from,
            ts("2026-11-13T23:00:00Z")
        );
        assert_eq!(
            resolve_at(PriceQuery::tomorrow(), &amsterdam()).from,
            ts("2026-11-14T23:00:00Z")
        );
        assert_eq!(
            resolve_at(PriceQuery::today(), &TimeZone::UTC).from,
            ts("2026-11-13T00:00:00Z")
        );
    }

    #[test]
    fn a_reversed_range_is_rejected() {
        let error = PriceQuery::new(date(2026, 11, 14), date(2026, 11, 13))
            .resolve(now(), &amsterdam(), Defaults::default())
            .unwrap_err();

        assert!(matches!(error, Error::InvalidDateRange { .. }));
        assert_eq!(
            error.to_string(),
            "the start date 2026-11-14 is after the end date 2026-11-13"
        );
    }

    #[test]
    fn the_defaults_fill_in_unset_options() {
        let options = resolve(PriceQuery::today()).options;

        assert_eq!(
            options,
            ResolvedOptions {
                interval: Interval::Hour,
                energy_type: EnergyType::Electricity,
                price_type: PriceType::MarketWithVat,
            }
        );

        let defaults = Defaults {
            interval: Interval::Quarter,
            energy_type: EnergyType::Electricity,
            price_type: PriceType::AllIn,
        };
        let options = PriceOptions::new().resolve(defaults).unwrap();
        assert_eq!(options.interval, Interval::Quarter);
        assert_eq!(options.price_type, PriceType::AllIn);

        let options = PriceOptions::new()
            .price_type(PriceType::Market)
            .resolve(defaults)
            .unwrap();
        assert_eq!(options.price_type, PriceType::Market);
    }

    #[test]
    fn gas_is_daily_whatever_the_default_interval() {
        let defaults = Defaults {
            interval: Interval::Quarter,
            energy_type: EnergyType::Gas,
            price_type: PriceType::MarketWithVat,
        };

        assert_eq!(
            PriceOptions::new().resolve(defaults).unwrap().interval,
            Interval::Day
        );
        assert_eq!(
            PriceOptions::new()
                .interval(Interval::Day)
                .resolve(defaults)
                .unwrap()
                .interval,
            Interval::Day
        );
    }

    #[test]
    fn gas_rejects_quarter_and_hour() {
        for interval in [Interval::Quarter, Interval::Hour] {
            let error = PriceOptions::new()
                .energy_type(EnergyType::Gas)
                .interval(interval)
                .resolve(Defaults::default())
                .unwrap_err();

            assert!(
                matches!(error, Error::UnsupportedInterval { interval: given, energy_type: EnergyType::Gas } if given == interval),
                "{error:?}"
            );
        }
    }

    #[test]
    fn electricity_rejects_day_also_as_the_default() {
        let error = PriceOptions::new()
            .interval(Interval::Day)
            .resolve(Defaults::default())
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "electricity prices aren't available per day; electricity has quarter-hour and \
             hourly prices, gas only daily prices"
        );

        let defaults = Defaults {
            interval: Interval::Day,
            ..Defaults::default()
        };
        assert!(matches!(
            PriceOptions::new().resolve(defaults),
            Err(Error::UnsupportedInterval {
                interval: Interval::Day,
                energy_type: EnergyType::Electricity,
            })
        ));
    }

    #[test]
    fn options_are_checked_before_dates() {
        let error = PriceQuery::new(date(2026, 11, 14), date(2026, 11, 13))
            .interval(Interval::Day)
            .resolve(now(), &amsterdam(), Defaults::default())
            .unwrap_err();

        assert!(matches!(error, Error::UnsupportedInterval { .. }));
    }

    #[test]
    fn params_match_the_php_package() {
        let options = resolve(PriceQuery::today().interval(Interval::Quarter)).options;

        assert_eq!(
            options.params(date(2026, 11, 13)),
            [
                ("energyType", "ENERGY_TYPE_ELECTRICITY".to_owned()),
                ("date", "13-11-2026".to_owned()),
                ("interval", "INTERVAL_QUARTER".to_owned()),
            ]
        );
    }

    #[test]
    fn api_dates_are_the_dutch_days_newest_first() {
        assert_eq!(
            api_dates(PriceQuery::day(date(2026, 11, 13)), &amsterdam()),
            ["13-11-2026"]
        );
        assert_eq!(
            api_dates(
                PriceQuery::new(date(2026, 11, 10), date(2026, 11, 13)),
                &amsterdam()
            ),
            ["13-11-2026", "12-11-2026", "11-11-2026", "10-11-2026"]
        );
    }

    #[test]
    fn api_dates_cover_a_day_in_another_time_zone() {
        // 13 November in UTC runs from 01:00 on the 13th to 01:00 on the 14th in Amsterdam.
        assert_eq!(
            api_dates(PriceQuery::day(date(2026, 11, 13)), &TimeZone::UTC),
            ["14-11-2026", "13-11-2026"]
        );

        // 15 July in London (BST) runs from 01:00 on the 15th to 01:00 on the 16th in Amsterdam.
        let london = TimeZone::get("Europe/London").unwrap();
        assert_eq!(
            api_dates(PriceQuery::day(date(2026, 7, 15)), &london),
            ["16-07-2026", "15-07-2026"]
        );
    }
}
