//! The prices the client returns, with helpers to analyse a series of them.

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};

/// The price of one slot: a quarter-hour or hour of electricity, or a gas day.
///
/// The slot runs from [`start`](Self::start) up to, but not including, [`end`](Self::end).
/// Prices are in euro per kWh for electricity and euro per m³ for gas.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Price {
    /// When the slot starts (the PHP package's `readingDate`).
    #[doc(alias = "readingDate")]
    #[doc(alias = "datetime")]
    pub start: Timestamp,
    /// When the slot ends: the next slot's start.
    pub end: Timestamp,
    /// The price, in euro per unit of energy.
    pub price: f64,
}

impl Price {
    /// Creates the price of the slot from `start` up to `end`.
    #[must_use]
    pub const fn new(start: Timestamp, end: Timestamp, price: f64) -> Self {
        Self { start, end, price }
    }

    /// Whether the slot covers `instant`: from its start up to, but not including, its end.
    #[must_use]
    pub fn contains(&self, instant: Timestamp) -> bool {
        self.start <= instant && instant < self.end
    }

    /// When the slot starts, in the given time zone.
    ///
    /// ```
    /// use energyzero::Price;
    /// use energyzero::jiff::Timestamp;
    /// use energyzero::jiff::tz::TimeZone;
    ///
    /// let price = Price::new(
    ///     "2026-12-02T13:00:00Z".parse::<Timestamp>()?,
    ///     "2026-12-02T14:00:00Z".parse::<Timestamp>()?,
    ///     0.29,
    /// );
    /// let amsterdam = TimeZone::get("Europe/Amsterdam")?;
    ///
    /// assert_eq!(price.start_in(&amsterdam).hour(), 14);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn start_in(&self, time_zone: &TimeZone) -> ZonedDateTime {
        self.start.to_zoned_datetime(time_zone.clone())
    }

    /// When the slot ends, in the given time zone.
    #[must_use]
    pub fn end_in(&self, time_zone: &TimeZone) -> ZonedDateTime {
        self.end.to_zoned_datetime(time_zone.clone())
    }
}

/// The prices of a period, in chronological order.
///
/// Besides the prices, `EnergyPrices` offers the helpers the PHP package exposes as separate
/// requests, so one response can answer several questions:
///
/// ```
/// use energyzero::{EnergyPrices, Price};
/// use energyzero::jiff::{SignedDuration, Timestamp};
///
/// let start: Timestamp = "2026-12-01T23:00:00Z".parse()?;
/// let prices = EnergyPrices::new(
///     [0.21, 0.32, 0.25]
///         .into_iter()
///         .zip(0..)
///         .map(|(price, hour)| {
///             let start = start + SignedDuration::from_hours(hour);
///             Price::new(start, start + SignedDuration::from_hours(1), price)
///         })
///         .collect(),
/// );
///
/// assert_eq!(prices.lowest().map(|price| price.price), Some(0.21));
/// assert_eq!(prices.highest().map(|price| price.price), Some(0.32));
/// assert_eq!(prices.above(0.24).len(), 2);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// It serializes as `{"prices": [{"start": ..., "end": ..., "price": ...}]}`, so you can cache a
/// response and read it back later. Deserializing sorts the prices, like [`new`](Self::new).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(from = "UnsortedPrices")]
#[non_exhaustive]
pub struct EnergyPrices {
    /// The prices in chronological order (the PHP package's `Prices`).
    pub prices: Vec<Price>,
}

/// The serialized form of [`EnergyPrices`], before its prices are sorted.
#[derive(Deserialize)]
struct UnsortedPrices {
    prices: Vec<Price>,
}

impl From<UnsortedPrices> for EnergyPrices {
    fn from(unsorted: UnsortedPrices) -> Self {
        Self::new(unsorted.prices)
    }
}

impl EnergyPrices {
    /// Creates a series from prices, sorted by their start.
    #[must_use]
    pub fn new(mut prices: Vec<Price>) -> Self {
        prices.sort_by_key(|price| price.start);

        Self { prices }
    }

    /// The number of prices in the series.
    #[must_use]
    pub fn len(&self) -> usize {
        self.prices.len()
    }

    /// Whether the series holds no prices.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.prices.is_empty()
    }

    /// Iterates over the prices in order.
    pub fn iter(&self) -> std::slice::Iter<'_, Price> {
        self.prices.iter()
    }

    /// The mean of the prices, unrounded (the PHP package's `average`), or `None` without
    /// prices.
    #[doc(alias = "mean")]
    #[must_use]
    pub fn average(&self) -> Option<f64> {
        if self.prices.is_empty() {
            return None;
        }

        let sum: f64 = self.iter().map(|price| price.price).sum();

        Some(sum / self.prices.len() as f64)
    }

    /// The lowest price. When several prices tie, the earliest one wins.
    #[doc(alias = "getLowestPriceForPeriod")]
    #[must_use]
    pub fn lowest(&self) -> Option<Price> {
        self.iter()
            .copied()
            .min_by(|a, b| a.price.total_cmp(&b.price))
    }

    /// The highest price. When several prices tie, the earliest one wins.
    #[doc(alias = "getHighestPriceForPeriod")]
    #[must_use]
    pub fn highest(&self) -> Option<Price> {
        // `min_by` with a reversed ordering keeps the first of equal maximums.
        self.iter()
            .copied()
            .min_by(|a, b| b.price.total_cmp(&a.price))
    }

    /// The prices strictly above `threshold`, in order.
    #[doc(alias = "getPricesAboveThreshold")]
    #[must_use]
    pub fn above(&self, threshold: f64) -> Vec<Price> {
        self.iter()
            .filter(|price| price.price > threshold)
            .copied()
            .collect()
    }

    /// The prices strictly below `threshold`, in order.
    #[doc(alias = "getPricesBelowThreshold")]
    #[must_use]
    pub fn below(&self, threshold: f64) -> Vec<Price> {
        self.iter()
            .filter(|price| price.price < threshold)
            .copied()
            .collect()
    }

    /// The `count` most expensive prices, most expensive first. Equal prices keep their order.
    #[doc(alias = "getPeakHours")]
    #[must_use]
    pub fn peak(&self, count: usize) -> Vec<Price> {
        let mut prices = self.prices.clone();
        prices.sort_by(|a, b| b.price.total_cmp(&a.price));
        prices.truncate(count);
        prices
    }

    /// The `count` cheapest prices, cheapest first. Equal prices keep their order, so
    /// `valley(1)` is the earliest cheapest slot.
    #[doc(alias = "getValleyHours")]
    #[doc(alias = "cheapest")]
    #[must_use]
    pub fn valley(&self, count: usize) -> Vec<Price> {
        let mut prices = self.prices.clone();
        prices.sort_by(|a, b| a.price.total_cmp(&b.price));
        prices.truncate(count);
        prices
    }

    /// The prices whose slot starts in one of `hours` (0 to 23) in `time_zone`, in order.
    ///
    /// On the day the clocks go back, an hour occurs twice, so it matches two slots.
    ///
    /// ```
    /// use energyzero::{EnergyPrices, Price};
    /// use energyzero::jiff::tz::TimeZone;
    ///
    /// let prices = EnergyPrices::new(vec![
    ///     Price::new("2026-07-15T06:00:00Z".parse()?, "2026-07-15T07:00:00Z".parse()?, 0.10),
    ///     Price::new("2026-07-15T07:00:00Z".parse()?, "2026-07-15T08:00:00Z".parse()?, 0.12),
    /// ]);
    /// let amsterdam = TimeZone::get("Europe/Amsterdam")?;
    ///
    /// // 06:00 UTC is 08:00 in Amsterdam during summer time.
    /// assert_eq!(prices.at_hours(&[8], &amsterdam)[0].price, 0.10);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[doc(alias = "getPricesForHours")]
    #[must_use]
    pub fn at_hours(&self, hours: &[i8], time_zone: &TimeZone) -> Vec<Price> {
        self.iter()
            .filter(|price| hours.contains(&time_zone.to_datetime(price.start).hour()))
            .copied()
            .collect()
    }

    /// The price whose slot covers `instant` (from its start up to, but not including, its
    /// end), or `None` when no slot does, such as a moment whose prices aren't published yet.
    #[must_use]
    pub fn price_at(&self, instant: Timestamp) -> Option<Price> {
        self.iter().find(|price| price.contains(instant)).copied()
    }

    /// The price whose slot covers the current moment of the system clock, as
    /// [`price_at`](Self::price_at) finds it.
    #[must_use]
    pub fn current(&self) -> Option<Price> {
        self.price_at(Timestamp::now())
    }
}

impl<'a> IntoIterator for &'a EnergyPrices {
    type Item = &'a Price;
    type IntoIter = std::slice::Iter<'a, Price>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl IntoIterator for EnergyPrices {
    type Item = Price;
    type IntoIter = std::vec::IntoIter<Price>;

    fn into_iter(self) -> Self::IntoIter {
        self.prices.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;

    use super::*;

    fn ts(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    /// Hourly prices from `first`, one per value.
    fn hourly(first: &str, values: &[f64]) -> EnergyPrices {
        let first = ts(first);

        EnergyPrices::new(
            (0..)
                .zip(values)
                .map(|(hour, &price)| {
                    let start = first + SignedDuration::from_hours(hour);
                    Price::new(start, start + SignedDuration::from_hours(1), price)
                })
                .collect(),
        )
    }

    fn amsterdam() -> TimeZone {
        TimeZone::get("Europe/Amsterdam").unwrap()
    }

    #[test]
    fn the_average_is_the_unrounded_mean() {
        let prices = hourly("2026-11-12T23:00:00Z", &[0.1, 0.2, 0.25]);

        assert_eq!(prices.average(), Some((0.1 + 0.2 + 0.25) / 3.0));
        assert_eq!(EnergyPrices::default().average(), None);
    }

    #[test]
    fn lowest_and_highest_keep_the_first_of_equal_prices() {
        let prices = hourly("2026-11-12T23:00:00Z", &[0.25, 0.75, 0.5, 0.25, 0.75]);

        assert_eq!(prices.lowest().unwrap().start, ts("2026-11-12T23:00:00Z"));
        assert_eq!(prices.highest().unwrap().start, ts("2026-11-13T00:00:00Z"));
        assert_eq!(EnergyPrices::default().lowest(), None);
    }

    #[test]
    fn thresholds_are_strict() {
        let prices = hourly("2026-11-12T23:00:00Z", &[0.25, 0.75, 0.5, 0.25]);

        let above: Vec<_> = prices.above(0.5).iter().map(|price| price.price).collect();
        let below: Vec<_> = prices.below(0.25).iter().map(|price| price.price).collect();

        assert_eq!(above, [0.75]);
        assert!(below.is_empty());
        assert_eq!(prices.below(0.3).len(), 2);
    }

    #[test]
    fn peaks_and_valleys_are_ordered_and_stable() {
        let prices = hourly("2026-11-12T23:00:00Z", &[0.25, 0.75, 0.5, 0.25]);

        let peak: Vec<_> = prices.peak(2).iter().map(|price| price.price).collect();
        let valley: Vec<_> = prices.valley(2).iter().map(|price| price.start).collect();

        assert_eq!(peak, [0.75, 0.5]);
        assert_eq!(
            valley,
            [ts("2026-11-12T23:00:00Z"), ts("2026-11-13T02:00:00Z")]
        );
        assert_eq!(prices.peak(10).len(), 4);
        assert!(prices.valley(0).is_empty());
    }

    #[test]
    fn new_sorts_by_start() {
        let mut prices = hourly("2026-11-12T23:00:00Z", &[0.1, 0.2, 0.3]).prices;
        prices.reverse();

        let starts: Vec<_> = EnergyPrices::new(prices).iter().map(|p| p.start).collect();

        assert!(starts.is_sorted());
    }

    #[test]
    fn price_at_uses_the_slot_from_start_to_end() {
        let prices = hourly("2026-11-12T23:00:00Z", &[0.1, 0.2]);

        assert_eq!(
            prices.price_at(ts("2026-11-12T23:00:00Z")).unwrap().price,
            0.1
        );
        assert_eq!(
            prices.price_at(ts("2026-11-12T23:59:59Z")).unwrap().price,
            0.1
        );
        assert_eq!(
            prices.price_at(ts("2026-11-13T00:00:00Z")).unwrap().price,
            0.2
        );
        assert_eq!(prices.price_at(ts("2026-11-13T01:00:00Z")), None);
        assert_eq!(prices.price_at(ts("2026-11-12T22:59:59Z")), None);
    }

    #[test]
    fn price_at_returns_none_in_gaps() {
        let mut prices = hourly("2026-11-12T23:00:00Z", &[0.1, 0.2, 0.3]).prices;
        prices.remove(1);
        let prices = EnergyPrices::new(prices);

        assert_eq!(prices.price_at(ts("2026-11-13T00:30:00Z")), None);
        assert_eq!(
            prices.price_at(ts("2026-11-13T01:30:00Z")).unwrap().price,
            0.3
        );
    }

    #[test]
    fn a_gas_day_runs_from_six_to_six() {
        let prices = EnergyPrices::new(vec![
            Price::new(ts("2026-12-01T05:00:00Z"), ts("2026-12-02T05:00:00Z"), 1.01),
            Price::new(ts("2026-12-02T05:00:00Z"), ts("2026-12-03T05:00:00Z"), 0.99),
        ]);

        // 03:00 in Amsterdam on 2 December still belongs to the gas day of 1 December.
        assert_eq!(
            prices.price_at(ts("2026-12-02T02:00:00Z")).unwrap().price,
            1.01
        );
        assert_eq!(
            prices.price_at(ts("2026-12-02T05:00:00Z")).unwrap().price,
            0.99
        );
    }

    #[test]
    fn at_hours_uses_the_time_zone() {
        let prices = hourly("2026-11-12T23:00:00Z", &[0.1; 24]);

        let starts: Vec<_> = prices
            .at_hours(&[0, 8, 23], &amsterdam())
            .iter()
            .map(|price| price.start)
            .collect();

        assert_eq!(
            starts,
            [
                ts("2026-11-12T23:00:00Z"),
                ts("2026-11-13T07:00:00Z"),
                ts("2026-11-13T22:00:00Z"),
            ]
        );
        assert_eq!(
            prices.at_hours(&[8], &TimeZone::UTC)[0].start,
            ts("2026-11-13T08:00:00Z")
        );
    }

    #[test]
    fn at_hours_matches_the_repeated_hour_twice() {
        // 25 October 2026: the clocks go back from 03:00 to 02:00 in Amsterdam.
        let prices = hourly("2026-10-24T22:00:00Z", &[0.1; 25]);

        let starts: Vec<_> = prices
            .at_hours(&[2, 3], &amsterdam())
            .iter()
            .map(|price| price.start)
            .collect();

        assert_eq!(
            starts,
            [
                ts("2026-10-25T00:00:00Z"),
                ts("2026-10-25T01:00:00Z"),
                ts("2026-10-25T02:00:00Z"),
            ]
        );
    }

    #[test]
    fn local_start_and_end() {
        let price = Price::new(ts("2026-12-01T05:00:00Z"), ts("2026-12-02T05:00:00Z"), 1.0);

        assert_eq!(price.start_in(&amsterdam()).hour(), 6);
        assert_eq!(price.end_in(&amsterdam()).day(), 2);
    }

    #[test]
    fn serializes_for_caching() {
        let prices = hourly("2026-12-01T23:00:00Z", &[0.2118]);

        let json = serde_json::to_string(&prices).unwrap();

        assert_eq!(
            json,
            r#"{"prices":[{"start":"2026-12-01T23:00:00Z","end":"2026-12-02T00:00:00Z","price":0.2118}]}"#
        );
        assert_eq!(serde_json::from_str::<EnergyPrices>(&json).unwrap(), prices);
    }

    #[test]
    fn deserializing_sorts_the_prices() {
        let json = r#"{"prices":[
            {"start":"2026-12-02T00:00:00Z","end":"2026-12-02T01:00:00Z","price":0.2},
            {"start":"2026-12-01T23:00:00Z","end":"2026-12-02T00:00:00Z","price":0.1}
        ]}"#;

        let prices: EnergyPrices = serde_json::from_str(json).unwrap();

        assert_eq!(prices, hourly("2026-12-01T23:00:00Z", &[0.1, 0.2]));
        assert_eq!(
            prices
                .price_at("2026-12-01T23:30:00Z".parse().unwrap())
                .map(|price| price.price),
            Some(0.1)
        );
    }

    #[test]
    fn iterates_by_reference_and_by_value() {
        let prices = hourly("2026-12-01T23:00:00Z", &[0.1, 0.2]);

        assert_eq!((&prices).into_iter().count(), 2);
        assert_eq!(
            prices.into_iter().map(|price| price.price).sum::<f64>(),
            0.1 + 0.2
        );
    }
}
