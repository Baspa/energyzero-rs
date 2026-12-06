//! The async HTTP client and its builder.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ToSpan};
use reqwest::header::{ACCEPT, HeaderValue};
use reqwest::{StatusCode, Url};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::clock::{Clock, SystemClock};
use crate::error::{Error, Result};
use crate::model::{EnergyPrices, Price};
use crate::query::{Defaults, PriceOptions, PriceQuery, ResolvedOptions};
use crate::types::{EnergyType, Interval, PriceType};

/// The base URL of EnergyZero's public API.
pub const DEFAULT_BASE_URL: &str = "https://public.api.energyzero.nl/public/v1/";

/// How long a request may take before it fails, unless configured otherwise.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// The time zone in which a [`PriceQuery`]'s days and the hours of
/// [`EnergyZero::prices_for_hours`] are interpreted, unless configured otherwise.
pub const DEFAULT_TIME_ZONE: &str = "Europe/Amsterdam";

/// The `User-Agent` the client sends, unless configured otherwise.
pub const DEFAULT_USER_AGENT: &str = concat!(
    "energyzero-rs/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/Baspa/energyzero-rs)"
);

/// The time zone of the API's `date` parameter: prices are per Dutch day.
const API_TIME_ZONE: &str = "Europe/Amsterdam";

/// The `Accept` header the PHP package sends.
const ACCEPT_VALUE: &str = "application/json, text/plain";

/// The error code with which the API reports that it has no prices for a date (gRPC's
/// `NOT_FOUND`).
const NO_PRICES_CODE: i64 = 5;

/// An async client for EnergyZero's dynamic electricity and gas prices.
///
/// The client is cheap to clone: clones share one connection pool. Its defaults (hourly
/// electricity market prices with VAT, in `Europe/Amsterdam`) are set with
/// [`EnergyZero::builder`], and each [`PriceQuery`] may override them.
///
/// ```no_run
/// use energyzero::{EnergyZero, PriceOptions, PriceQuery};
///
/// # async fn run() -> energyzero::Result<()> {
/// let client = EnergyZero::new()?;
///
/// let now = client.current_price(PriceOptions::new()).await?;
/// println!("Now: €{:.4}/kWh", now.price);
///
/// let prices = client.energy_prices(PriceQuery::today()).await?;
/// let cheapest = prices.lowest().expect("the API returned prices");
/// println!("Cheapest at {}: €{:.4}/kWh", cheapest.start, cheapest.price);
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct EnergyZero {
    http: reqwest::Client,
    base_url: Url,
    timeout: Option<Duration>,
    time_zone: TimeZone,
    api_time_zone: TimeZone,
    defaults: Defaults,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for EnergyZero {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnergyZero")
            .field("base_url", &redact_url(self.base_url.as_str()))
            .field("timeout", &self.timeout)
            .field("time_zone", &self.time_zone)
            .field("defaults", &self.defaults)
            .finish_non_exhaustive()
    }
}

/// The prices of one response, and the Dutch days their slots start on.
struct DayPrices {
    prices: Vec<Price>,
    covered: Vec<Date>,
}

impl EnergyZero {
    /// Creates a client with the default settings.
    ///
    /// # Errors
    ///
    /// Fails when the HTTP client can't be initialised, or when the time zone database doesn't
    /// contain `Europe/Amsterdam` (enable the `bundled-tzdb` feature on systems without one).
    pub fn new() -> Result<Self> {
        Self::builder().build()
    }

    /// Starts configuring a client.
    pub fn builder() -> EnergyZeroBuilder {
        EnergyZeroBuilder::new()
    }

    /// The base URL that endpoints are resolved against. It always ends with a `/`.
    #[must_use]
    pub const fn base_url(&self) -> &Url {
        &self.base_url
    }

    /// The timeout applied to each request, or `None` when the client defers to the timeout of a
    /// custom [`reqwest::Client`].
    #[must_use]
    pub const fn timeout(&self) -> Option<Duration> {
        self.timeout
    }

    /// The time zone in which query days and hours are interpreted.
    #[must_use]
    pub const fn time_zone(&self) -> &TimeZone {
        &self.time_zone
    }

    /// The electricity interval used when a query doesn't set one. Gas is always daily.
    #[must_use]
    pub const fn default_interval(&self) -> Interval {
        self.defaults.interval
    }

    /// The energy type used when a query doesn't set one.
    #[must_use]
    pub const fn default_energy_type(&self) -> EnergyType {
        self.defaults.energy_type
    }

    /// The price type used when a query doesn't set one.
    #[must_use]
    pub const fn default_price_type(&self) -> PriceType {
        self.defaults.price_type
    }

    /// The current time according to the client's [`Clock`], for example to find the current
    /// slot in prices fetched earlier with [`EnergyPrices::price_at`].
    ///
    /// ```
    /// use energyzero::EnergyZero;
    /// use energyzero::jiff::Timestamp;
    ///
    /// let now: Timestamp = "2026-11-13T09:35:00Z".parse()?;
    /// let client = EnergyZero::builder().clock(now).build()?;
    ///
    /// assert_eq!(client.now(), now);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn now(&self) -> Timestamp {
        self.clock.now()
    }

    /// Sends a `GET` request to an endpoint relative to the base URL and decodes its JSON.
    ///
    /// This is the escape hatch for calls of your own. `query` is anything
    /// [`reqwest::RequestBuilder::query`] accepts, such as a slice of pairs or a struct deriving
    /// `Serialize`. Decode into [`serde_json::Value`] to inspect an unknown response.
    ///
    /// ```no_run
    /// use energyzero::EnergyZero;
    ///
    /// # async fn run() -> energyzero::Result<()> {
    /// let client = EnergyZero::new()?;
    /// let raw: serde_json::Value = client
    ///     .request(
    ///         "prices",
    ///         &[
    ///             ("energyType", "ENERGY_TYPE_ELECTRICITY"),
    ///             ("date", "02-12-2026"),
    ///             ("interval", "INTERVAL_QUARTER"),
    ///         ],
    ///     )
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Http`] when the request fails or times out, with
    /// [`Error::NotPublished`] when the API answers that it has no prices for the date, with
    /// [`Error::Status`] for any other unsuccessful status (with an empty body when the body
    /// can't be read), with [`Error::Decode`] when the body isn't the expected JSON, and with
    /// [`Error::InvalidUrl`] when `path` can't be joined to the base URL or could lead outside
    /// it: an absolute URL, or a path with `..` segments, percent-encoded `/` or `\`, or control
    /// characters such as tabs and line breaks.
    pub async fn request<T, Q>(&self, path: &str, query: &Q) -> Result<T>
    where
        T: DeserializeOwned,
        Q: Serialize + ?Sized,
    {
        let url = self.endpoint(path)?;

        let mut request = self.http.get(url).query(query).header(ACCEPT, ACCEPT_VALUE);
        if let Some(timeout) = self.timeout {
            request = request.timeout(timeout);
        }

        let response = request.send().await?;
        let status = response.status();

        if !status.is_success() {
            // The status is the error; a body that can't be read only loses the details.
            let body = response.text().await.unwrap_or_default();
            return Err(status_error(status, body));
        }

        let body = response.bytes().await?;
        serde_json::from_slice(&body).map_err(|source| Error::Decode {
            source,
            body: String::from_utf8_lossy(&body).into_owned(),
        })
    }

    /// Fetches the prices a query asks for, in chronological order.
    ///
    /// The API serves one Dutch day per request and includes the day before it, so the client
    /// requests every other Dutch day the period touches, newest first, and keeps the slots
    /// that start in the period. Days that aren't published yet have no prices: the result
    /// holds the published part of the period.
    ///
    /// ```no_run
    /// use energyzero::jiff::civil::date;
    /// use energyzero::{EnergyZero, Interval, PriceQuery, PriceType};
    ///
    /// # async fn run() -> energyzero::Result<()> {
    /// let client = EnergyZero::new()?;
    /// let query = PriceQuery::new(date(2026, 11, 12), date(2026, 11, 13))
    ///     .interval(Interval::Quarter)
    ///     .price_type(PriceType::AllInWithVat);
    ///
    /// for price in &client.energy_prices(query).await? {
    ///     println!("{}: €{:.4}", price.start, price.price);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails with [`Error::NoPrices`] when none of the days has prices, with
    /// [`Error::UnsupportedInterval`] for an interval the energy type doesn't offer, with
    /// [`Error::InvalidDateRange`] when the start date is after the end date (both before
    /// sending a request), with [`Error::UnexpectedResponse`] when a response isn't in the
    /// API's format, and like [`request`](Self::request) otherwise.
    #[doc(alias = "energyPrices")]
    pub async fn energy_prices(&self, query: PriceQuery) -> Result<EnergyPrices> {
        let query = query.resolve(self.clock.now(), &self.time_zone, self.defaults)?;
        let mut prices = BTreeMap::new();
        let mut covered = HashSet::new();

        for date in query.api_dates(&self.api_time_zone)? {
            if covered.contains(&date) {
                continue;
            }

            let day = self.prices_for_api_date(date, query.options).await?;
            covered.extend(day.covered);
            prices.extend(
                day.prices
                    .into_iter()
                    .filter(|price| query.contains(price.start))
                    .map(|price| (price.start, price)),
            );
        }

        if prices.is_empty() {
            return Err(Error::NoPrices);
        }

        Ok(EnergyPrices::new(prices.into_values().collect()))
    }

    /// Fetches gas prices: [`energy_prices`](Self::energy_prices) with the energy type set to
    /// [`EnergyType::Gas`].
    ///
    /// A gas price belongs to the day its gas day starts on: the price for 13 November runs
    /// from 06:00 on 13 November to 06:00 on 14 November, Dutch time.
    ///
    /// # Errors
    ///
    /// Fails like [`energy_prices`](Self::energy_prices).
    #[doc(alias = "gasPrices")]
    pub async fn gas_prices(&self, query: PriceQuery) -> Result<EnergyPrices> {
        self.energy_prices(query.energy_type(EnergyType::Gas)).await
    }

    /// The price of the slot that is running now: the current quarter-hour or hour for
    /// electricity, the current gas day for gas.
    ///
    /// The client asks for today's Dutch day, and for the day before when today's prices don't
    /// cover the current moment (before 06:00 Dutch time, the current gas day started the
    /// previous morning). It reads the time again after each response, so a slow response
    /// can't return a slot that has ended meanwhile, and it also asks for the new day when
    /// midnight passes while a request is underway.
    ///
    /// ```no_run
    /// use energyzero::{EnergyType, EnergyZero, PriceOptions};
    ///
    /// # async fn run() -> energyzero::Result<()> {
    /// let client = EnergyZero::new()?;
    ///
    /// let electricity = client.current_price(PriceOptions::new()).await?;
    /// let gas = client
    ///     .current_price(PriceOptions::new().energy_type(EnergyType::Gas))
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails with [`Error::PriceNotFound`] when no published price covers the current moment,
    /// with [`Error::UnsupportedInterval`] for an interval the energy type doesn't offer, and
    /// like [`request`](Self::request) otherwise.
    #[doc(alias = "getCurrentPrice")]
    pub async fn current_price(&self, options: PriceOptions) -> Result<Price> {
        let options = options.resolve(self.defaults)?;
        let mut now = self.clock.now();
        let today = self.api_date(now);
        let mut dates = vec![today, today.yesterday()?];
        let mut index = 0;

        while let Some(&date) = dates.get(index) {
            let day = self.prices_for_api_date(date, options).await?;
            now = self.clock.now();

            if let Some(price) = day.prices.into_iter().find(|price| price.contains(now)) {
                return Ok(price);
            }

            let current = self.api_date(now);
            if current > today && !dates.contains(&current) {
                dates.insert(index + 1, current);
            }
            index += 1;
        }

        Err(Error::PriceNotFound { at: now })
    }

    /// Fetches a query's hourly prices and keeps those starting in one of `hours` (0 to 23), in
    /// the client's time zone.
    ///
    /// The prices are always hourly, whatever interval the query or the client sets. On the day
    /// the clocks go back, an hour occurs twice, so it matches two slots.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::UnsupportedInterval`] for gas, which only has daily prices, before
    /// sending a request, and like [`energy_prices`](Self::energy_prices) otherwise.
    #[doc(alias = "getPricesForHours")]
    pub async fn prices_for_hours(&self, query: PriceQuery, hours: &[i8]) -> Result<Vec<Price>> {
        let prices = self.energy_prices(query.interval(Interval::Hour)).await?;

        Ok(prices.at_hours(hours, &self.time_zone))
    }

    /// Fetches a query's prices and returns their unrounded mean.
    ///
    /// # Errors
    ///
    /// Fails like [`energy_prices`](Self::energy_prices).
    #[doc(alias = "getAveragePriceForPeriod")]
    pub async fn average_price(&self, query: PriceQuery) -> Result<f64> {
        self.energy_prices(query)
            .await?
            .average()
            .ok_or(Error::NoPrices)
    }

    /// Fetches a query's prices and returns the lowest; the earliest one when several tie.
    ///
    /// # Errors
    ///
    /// Fails like [`energy_prices`](Self::energy_prices).
    #[doc(alias = "getLowestPriceForPeriod")]
    pub async fn lowest_price(&self, query: PriceQuery) -> Result<Price> {
        self.energy_prices(query)
            .await?
            .lowest()
            .ok_or(Error::NoPrices)
    }

    /// Fetches a query's prices and returns the highest; the earliest one when several tie.
    ///
    /// # Errors
    ///
    /// Fails like [`energy_prices`](Self::energy_prices).
    #[doc(alias = "getHighestPriceForPeriod")]
    pub async fn highest_price(&self, query: PriceQuery) -> Result<Price> {
        self.energy_prices(query)
            .await?
            .highest()
            .ok_or(Error::NoPrices)
    }

    /// Fetches a query's prices and keeps those strictly above `threshold`.
    ///
    /// # Errors
    ///
    /// Fails like [`energy_prices`](Self::energy_prices).
    #[doc(alias = "getPricesAboveThreshold")]
    pub async fn prices_above(&self, query: PriceQuery, threshold: f64) -> Result<Vec<Price>> {
        Ok(self.energy_prices(query).await?.above(threshold))
    }

    /// Fetches a query's prices and keeps those strictly below `threshold`.
    ///
    /// # Errors
    ///
    /// Fails like [`energy_prices`](Self::energy_prices).
    #[doc(alias = "getPricesBelowThreshold")]
    pub async fn prices_below(&self, query: PriceQuery, threshold: f64) -> Result<Vec<Price>> {
        Ok(self.energy_prices(query).await?.below(threshold))
    }

    /// Fetches a query's prices and returns the `count` most expensive, most expensive first.
    ///
    /// # Errors
    ///
    /// Fails like [`energy_prices`](Self::energy_prices).
    #[doc(alias = "getPeakHours")]
    pub async fn peak_prices(&self, query: PriceQuery, count: usize) -> Result<Vec<Price>> {
        Ok(self.energy_prices(query).await?.peak(count))
    }

    /// Fetches a query's prices and returns the `count` cheapest, cheapest first.
    ///
    /// # Errors
    ///
    /// Fails like [`energy_prices`](Self::energy_prices).
    #[doc(alias = "getValleyHours")]
    pub async fn valley_prices(&self, query: PriceQuery, count: usize) -> Result<Vec<Price>> {
        Ok(self.energy_prices(query).await?.valley(count))
    }

    /// Joins `path` onto the base URL, refusing any path that leads or could lead outside it.
    fn endpoint(&self, path: &str) -> Result<Url> {
        let invalid = |reason: String| Error::InvalidUrl {
            url: redact_url(path).into_owned(),
            reason,
        };
        let base_url = redact_url(self.base_url.as_str());

        // URL parsers drop tabs and line breaks, so `.\t.` would become `..` after the checks
        // below; refuse every control character rather than guess what a parser makes of it.
        if path.chars().any(|character| character.is_ascii_control()) {
            return Err(invalid(format!(
                "the path could lead outside the base URL {base_url}: it contains a control \
                 character"
            )));
        }

        // A server that decodes `%2f`, `%5c` or `%2e` before resolving the path would follow
        // segments that `join` keeps as they are.
        if may_escape(path) {
            return Err(invalid(format!(
                "the path could lead outside the base URL {base_url}: it has a `..` segment or \
                 an encoded `/` or `\\`"
            )));
        }

        let url = self
            .base_url
            .join(path.trim_start_matches('/'))
            .map_err(|error| invalid(error.to_string()))?;

        // Check what `join` made of the path, not just the input: it follows absolute URLs and
        // dot segments, and drops characters such as leading spaces.
        if !is_below(&self.base_url, &url) || may_escape(url.path()) {
            return Err(invalid(format!(
                "the path leads outside the base URL {base_url}"
            )));
        }

        Ok(url)
    }

    /// The Dutch day of an instant.
    fn api_date(&self, instant: Timestamp) -> Date {
        self.api_time_zone.to_datetime(instant).date()
    }

    /// Requests one Dutch day. A day the API has no prices for yet has no slots.
    async fn prices_for_api_date(&self, date: Date, options: ResolvedOptions) -> Result<DayPrices> {
        let response: Value = match self.request("prices", &options.params(date)).await {
            Ok(response) => response,
            Err(Error::NotPublished { .. }) => {
                return Ok(DayPrices {
                    prices: Vec::new(),
                    covered: vec![date],
                });
            }
            Err(error) => return Err(error),
        };

        let prices = self.parse_prices(&response, options)?;
        let mut covered = vec![date];
        for price in &prices {
            let day = self.api_date(price.start);
            if !covered.contains(&day) {
                covered.push(day);
            }
        }

        Ok(DayPrices { prices, covered })
    }

    /// Reads the list of the requested price type from a response.
    fn parse_prices(&self, response: &Value, options: ResolvedOptions) -> Result<Vec<Price>> {
        let key = options.price_type.key();
        let entries = response.get(key).and_then(Value::as_array).ok_or_else(|| {
            Error::UnexpectedResponse {
                reason: format!("no `{key}` prices"),
            }
        })?;

        entries
            .iter()
            .map(|entry| self.parse_price(entry, options.interval))
            .collect()
    }

    /// Reads one `{start, end, price: {value}}` entry. The value is a decimal string, but a
    /// JSON number is accepted too, and a missing end follows from the interval.
    fn parse_price(&self, entry: &Value, interval: Interval) -> Result<Price> {
        let unexpected = || Error::UnexpectedResponse {
            reason: format!("a price in an unexpected format: {entry}"),
        };
        let timestamp = |value: &Value| value.as_str()?.parse::<Timestamp>().ok();

        let start = entry
            .get("start")
            .and_then(timestamp)
            .ok_or_else(unexpected)?;

        let price = match entry.get("price").and_then(|price| price.get("value")) {
            Some(Value::String(text)) => text.trim().parse::<f64>().ok(),
            Some(Value::Number(number)) => number.as_f64(),
            _ => None,
        }
        .filter(|price| price.is_finite())
        .ok_or_else(unexpected)?;

        let end = match entry.get("end") {
            None | Some(Value::Null) => self.slot_end(start, interval)?,
            Some(end) => timestamp(end)
                .filter(|end| *end > start)
                .ok_or_else(unexpected)?,
        };

        Ok(Price::new(start, end, price))
    }

    /// When a slot of `interval` that starts at `start` ends; a gas day lasts 23 to 25 hours.
    fn slot_end(&self, start: Timestamp, interval: Interval) -> Result<Timestamp> {
        let end = match interval {
            Interval::Quarter => start.checked_add(SignedDuration::from_mins(15))?,
            Interval::Hour => start.checked_add(SignedDuration::from_hours(1))?,
            Interval::Day => {
                let local = self.api_time_zone.to_datetime(start).checked_add(1.day())?;
                self.api_time_zone.to_timestamp(local)?
            }
        };

        Ok(end)
    }
}

/// Whether `url` is `base` or below it: the same scheme, credentials, host and port, and a path
/// whose segments start with all of the base path's segments.
fn is_below(base: &Url, url: &Url) -> bool {
    let same_origin = url.scheme() == base.scheme()
        && url.username() == base.username()
        && url.password() == base.password()
        && url.host() == base.host()
        && url.port_or_known_default() == base.port_or_known_default();

    // The base path ends in `/`, so its last segment is empty.
    let (Some(base_segments), Some(mut segments)) = (base.path_segments(), url.path_segments())
    else {
        return false;
    };
    let mut base_segments = base_segments.collect::<Vec<_>>();
    base_segments.pop();

    same_origin
        && base_segments
            .iter()
            .all(|base_segment| segments.next() == Some(base_segment))
        && segments.next().is_some()
}

/// Whether a path has a segment that is `..` or contains `/` or `\` once percent-decoded,
/// repeatedly, so that a server decoding it could resolve it outside the base URL.
fn may_escape(path: &str) -> bool {
    let path = path.split(['?', '#']).next().unwrap_or_default();

    path.split(['/', '\\']).any(|segment| {
        let mut decoded = segment.as_bytes().to_vec();
        loop {
            let next = percent_decode(&decoded);
            if next == decoded {
                break;
            }
            decoded = next;
        }

        decoded == b".." || decoded.contains(&b'/') || decoded.contains(&b'\\')
    })
}

/// Decodes the `%XX` escapes in `bytes`, keeping invalid ones as they are.
fn percent_decode(bytes: &[u8]) -> Vec<u8> {
    let hex = |byte: u8| char::from(byte).to_digit(16);
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while let Some(&byte) = bytes.get(index) {
        if byte == b'%'
            && let (Some(high), Some(low)) = (
                bytes.get(index + 1).copied().and_then(hex),
                bytes.get(index + 2).copied().and_then(hex),
            )
        {
            // Two hexadecimal digits make at most 255.
            decoded.push(u8::try_from(high * 16 + low).unwrap_or(u8::MAX));
            index += 3;
        } else {
            decoded.push(byte);
            index += 1;
        }
    }

    decoded
}

/// The error for an unsuccessful response, with the API's explanation when it sent one.
fn status_error(status: StatusCode, body: String) -> Error {
    let error: Option<Value> = serde_json::from_str(&body).ok();
    let field = |name: &str| error.as_ref().and_then(|error| error.get(name));
    let message = field("message").and_then(Value::as_str).map(str::to_owned);

    if status == StatusCode::NOT_FOUND
        && field("code").and_then(Value::as_i64) == Some(NO_PRICES_CODE)
    {
        return Error::NotPublished { message };
    }

    Error::Status {
        status,
        message,
        body,
    }
}

/// Configures and builds an [`EnergyZero`] client.
///
/// ```
/// use std::time::Duration;
///
/// use energyzero::{EnergyType, EnergyZero, Interval, PriceType};
///
/// let client = EnergyZero::builder()
///     .default_interval(Interval::Quarter)
///     .default_energy_type(EnergyType::Electricity)
///     .default_price_type(PriceType::AllInWithVat)
///     .timeout(Duration::from_secs(10))
///     .build()?;
///
/// assert_eq!(client.default_interval(), Interval::Quarter);
/// # Ok::<(), energyzero::Error>(())
/// ```
#[derive(Clone)]
#[must_use]
pub struct EnergyZeroBuilder {
    base_url: String,
    timeout: Option<Duration>,
    user_agent: Option<String>,
    http: Option<reqwest::Client>,
    time_zone: Option<TimeZone>,
    clock: Option<Arc<dyn Clock>>,
    defaults: Defaults,
}

impl fmt::Debug for EnergyZeroBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnergyZeroBuilder")
            .field("base_url", &redact_url(&self.base_url))
            .field("timeout", &self.timeout)
            .field("user_agent", &self.user_agent)
            .field("time_zone", &self.time_zone)
            .field("defaults", &self.defaults)
            .finish_non_exhaustive()
    }
}

impl Default for EnergyZeroBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl EnergyZeroBuilder {
    /// Starts from the default settings.
    pub fn new() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_owned(),
            timeout: None,
            user_agent: None,
            http: None,
            time_zone: None,
            clock: None,
            defaults: Defaults::default(),
        }
    }

    /// Sends requests to another base URL, such as a proxy or a mock server in tests. The client
    /// requests the relative path `prices`.
    ///
    /// It must be an absolute `http` or `https` URL without a query or fragment, since request
    /// paths are joined onto it. A missing trailing `/` is added, so `http://localhost:8080/v1`
    /// and `http://localhost:8080/v1/` behave the same.
    pub fn base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    /// Fails each request that takes longer than `timeout` (the default is
    /// [`DEFAULT_TIMEOUT`]).
    ///
    /// The timeout applies to every request, even with a custom
    /// [`http_client`](Self::http_client). A zero timeout would fail every request, so
    /// [`build`](Self::build) rejects it.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Sends this `User-Agent` instead of [`DEFAULT_USER_AGENT`].
    ///
    /// It's ignored with a custom [`http_client`](Self::http_client): set it on that client.
    /// [`build`](Self::build) rejects a value that isn't a valid header value, such as one with
    /// a line break.
    pub fn user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.user_agent = Some(user_agent.into());
        self
    }

    /// Sends requests with this [`reqwest::Client`], for example to share a connection pool or
    /// configure a proxy.
    ///
    /// Without an explicit [`timeout`](Self::timeout), the client's own timeout settings apply.
    pub fn http_client(mut self, client: reqwest::Client) -> Self {
        self.http = Some(client);
        self
    }

    /// Reads the current time from `clock` instead of the [`SystemClock`], for example to
    /// control "now" in tests. See [`Clock`] for the clocks you can pass.
    pub fn clock(mut self, clock: impl Clock + 'static) -> Self {
        self.clock = Some(Arc::new(clock));
        self
    }

    /// Interprets query days and hours in this time zone instead of `Europe/Amsterdam`.
    ///
    /// The client then requests every Dutch day a query's days touch and keeps the slots that
    /// start inside them. The current price doesn't depend on it.
    #[doc(alias = "setTimezone")]
    pub fn time_zone(mut self, time_zone: TimeZone) -> Self {
        self.time_zone = Some(time_zone);
        self
    }

    /// Fetches electricity prices at this interval when a query doesn't set one (the default is
    /// [`Interval::Hour`]). Gas is always daily, so this doesn't apply to it.
    ///
    /// Electricity has no daily prices, so [`build`](Self::build) rejects [`Interval::Day`].
    #[doc(alias = "setDefaultInterval")]
    pub const fn default_interval(mut self, interval: Interval) -> Self {
        self.defaults.interval = interval;
        self
    }

    /// Fetches prices for this energy type when a query doesn't set one (the default is
    /// [`EnergyType::Electricity`]).
    #[doc(alias = "setDefaultEnergyType")]
    pub const fn default_energy_type(mut self, energy_type: EnergyType) -> Self {
        self.defaults.energy_type = energy_type;
        self
    }

    /// Reads this price type when a query doesn't set one (the default is
    /// [`PriceType::MarketWithVat`]).
    #[doc(alias = "setDefaultPriceType")]
    pub const fn default_price_type(mut self, price_type: PriceType) -> Self {
        self.defaults.price_type = price_type;
        self
    }

    /// Builds the client.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::InvalidUrl`] when the base URL isn't an absolute `http` or `https`
    /// URL or has a query or fragment, with [`Error::ZeroTimeout`] when the timeout is zero,
    /// with [`Error::UnsupportedInterval`] when the default interval is [`Interval::Day`], with
    /// [`Error::InvalidUserAgent`] when the `User-Agent` isn't a valid header value, with
    /// [`Error::Time`] when the time zone database lacks `Europe/Amsterdam`, and with
    /// [`Error::Http`] when the HTTP client can't be initialised.
    pub fn build(self) -> Result<EnergyZero> {
        if self.timeout == Some(Duration::ZERO) {
            return Err(Error::ZeroTimeout);
        }

        // The default interval applies to electricity queries that don't set one, so a daily
        // default would fail them all. Gas without an interval is always daily.
        PriceOptions::new()
            .energy_type(EnergyType::Electricity)
            .resolve(self.defaults)?;

        let base_url = parse_base_url(&self.base_url)?;
        let api_time_zone = TimeZone::get(API_TIME_ZONE)?;
        let time_zone = match self.time_zone {
            Some(time_zone) => time_zone,
            None => TimeZone::get(DEFAULT_TIME_ZONE)?,
        };

        let user_agent = match self.user_agent {
            Some(user_agent) => HeaderValue::from_str(&user_agent)
                .map_err(|_| Error::InvalidUserAgent { user_agent })?,
            None => HeaderValue::from_static(DEFAULT_USER_AGENT),
        };

        let (http, timeout) = match self.http {
            Some(http) => (http, self.timeout),
            None => {
                let http = reqwest::Client::builder().user_agent(user_agent).build()?;

                (http, Some(self.timeout.unwrap_or(DEFAULT_TIMEOUT)))
            }
        };

        Ok(EnergyZero {
            http,
            base_url,
            timeout,
            time_zone,
            api_time_zone,
            defaults: self.defaults,
            clock: self.clock.unwrap_or_else(|| Arc::new(SystemClock)),
        })
    }
}

/// `url` with its user name and password replaced by `***`, for error messages and debug output.
///
/// Text without credentials that a URL parser finds is redacted by [`redact_text`], since
/// malformed input such as `https://user:pa?ss@host` doesn't parse the way it was meant.
fn redact_url(url: &str) -> Cow<'_, str> {
    if let Ok(mut parsed) = Url::parse(url)
        && parsed.has_authority()
        && (!parsed.username().is_empty() || parsed.password().is_some())
    {
        // A URL with credentials has an authority, so neither can fail.
        if !parsed.username().is_empty() {
            let _ = parsed.set_username("***");
        }
        if parsed.password().is_some() {
            let _ = parsed.set_password(Some("***"));
        }

        return Cow::Owned(parsed.into());
    }

    redact_text(url)
}

/// Redacts what could be credentials in text that may not be a valid URL: everything from the
/// `//` after the scheme up to the last `@` in the text, whatever `/`, `?` or `#` it holds.
///
/// Text with an `@` whose authority can't be told apart, because there is no `//` right after a
/// scheme, becomes `<invalid URL>`. Text without an `@` can't hold credentials and is kept.
fn redact_text(url: &str) -> Cow<'_, str> {
    const INVALID: &str = "<invalid URL>";

    if !url.contains('@') {
        return Cow::Borrowed(url);
    }

    let Some(slashes) = url.find("//") else {
        return Cow::Borrowed(INVALID);
    };
    let scheme = &url[..slashes];
    let is_scheme = scheme.is_empty()
        || scheme.strip_suffix(':').is_some_and(|name| {
            name.starts_with(|character: char| character.is_ascii_alphabetic())
                && name
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || "+-.".contains(character))
        });
    if !is_scheme {
        return Cow::Borrowed(INVALID);
    }

    // Fail closed: a password may itself contain `/`, `?` or `#`, so the authority can't be
    // bounded reliably here. Redact up to the last `@` in the rest of the text, even if that
    // also hides part of a path.
    let start = slashes + 2;
    match url[start..].rfind('@') {
        Some(at) => Cow::Owned(format!("{}***{}", &url[..start], &url[start + at..])),
        None => Cow::Borrowed(url),
    }
}

fn parse_base_url(raw: &str) -> Result<Url> {
    let invalid = |reason: String| Error::InvalidUrl {
        url: redact_url(raw).into_owned(),
        reason,
    };

    let mut url = Url::parse(raw).map_err(|error| invalid(error.to_string()))?;
    if url.cannot_be_a_base() || !matches!(url.scheme(), "http" | "https") {
        return Err(invalid("expected an absolute http or https URL".to_owned()));
    }

    // Joining a path onto the base URL would silently drop these.
    if url.query().is_some() || url.fragment().is_some() {
        return Err(invalid(
            "a base URL can't have a query or fragment".to_owned(),
        ));
    }

    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }

    Ok(url)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn ts(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn options(interval: Interval, price_type: PriceType) -> ResolvedOptions {
        ResolvedOptions {
            interval,
            energy_type: EnergyType::Electricity,
            price_type,
        }
    }

    #[test]
    fn defaults_match_the_php_package() {
        let client = EnergyZero::new().unwrap();

        assert_eq!(
            client.base_url().as_str(),
            "https://public.api.energyzero.nl/public/v1/"
        );
        assert_eq!(client.default_interval(), Interval::Hour);
        assert_eq!(client.default_energy_type(), EnergyType::Electricity);
        assert_eq!(client.default_price_type(), PriceType::MarketWithVat);
        assert_eq!(client.time_zone().iana_name(), Some("Europe/Amsterdam"));
        assert_eq!(client.timeout(), Some(DEFAULT_TIMEOUT));
    }

    #[test]
    fn the_builder_sets_the_defaults() {
        let client = EnergyZero::builder()
            .default_interval(Interval::Quarter)
            .default_energy_type(EnergyType::Gas)
            .default_price_type(PriceType::AllIn)
            .time_zone(TimeZone::UTC)
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();

        assert_eq!(client.default_interval(), Interval::Quarter);
        assert_eq!(client.default_energy_type(), EnergyType::Gas);
        assert_eq!(client.default_price_type(), PriceType::AllIn);
        assert_eq!(client.time_zone(), &TimeZone::UTC);
        assert_eq!(client.timeout(), Some(Duration::from_secs(5)));
    }

    #[test]
    fn requests_go_to_the_prices_endpoint() {
        let client = EnergyZero::new().unwrap();
        assert_eq!(
            client.endpoint("prices").unwrap().as_str(),
            "https://public.api.energyzero.nl/public/v1/prices"
        );

        let proxied = EnergyZero::builder()
            .base_url("https://proxy.test/energyzero")
            .build()
            .unwrap();
        assert_eq!(
            proxied.endpoint("prices").unwrap().as_str(),
            "https://proxy.test/energyzero/prices"
        );
    }

    #[test]
    fn credentials_in_urls_are_redacted() {
        let client = EnergyZero::builder()
            .base_url("https://alice:s3cret@proxy.test/energyzero/")
            .build()
            .unwrap();
        let builder = EnergyZero::builder().base_url("https://alice:s3cret@proxy.test/energyzero/");

        for debug in [format!("{client:?}"), format!("{builder:?}")] {
            assert!(
                !debug.contains("alice") && !debug.contains("s3cret"),
                "{debug}"
            );
            assert!(
                debug.contains("https://***:***@proxy.test/energyzero/"),
                "{debug}"
            );
        }

        for raw in [
            "https://alice:s3cret@proxy.test/energyzero/?token=1",
            "https:alice:s3cret@proxy.test/#prices",
            "https://alice:s3cret@proxy test/",
            "alice:s3cret@proxy.test",
            "ftp://alice@proxy.test/",
        ] {
            let error = EnergyZero::builder().base_url(raw).build().unwrap_err();

            let Error::InvalidUrl { url, .. } = &error else {
                panic!("{raw}: {error:?}");
            };
            for text in [url.clone(), error.to_string(), format!("{error:?}")] {
                assert!(
                    !text.contains("alice") && !text.contains("s3cret"),
                    "{raw}: {text}"
                );
            }
        }

        let error = client
            .endpoint("https://alice:s3cret@elsewhere.test/")
            .unwrap_err();
        let message = format!("{error} {error:?}");
        assert!(
            !message.contains("alice") && !message.contains("s3cret"),
            "{message}"
        );
        assert!(
            message.contains("https://***:***@proxy.test/energyzero/"),
            "{message}"
        );

        assert_eq!(redact_url("https://user@host/"), "https://***@host/");
        assert_eq!(redact_url("https://:pass@host/"), "https://:***@host/");
        // Fail closed: `https://user:12/ss@host` parses as host `user`, port 12 and path
        // `/ss@host`, so an `@` after what parses as the authority may still end a password.
        assert_eq!(redact_url("https://host/a@b?c@d"), "https://***@d");
        assert_eq!(redact_url("https://user:12/ss@host"), "https://***@host");
        assert_eq!(redact_url("not a url"), "not a url");
    }

    #[test]
    fn redaction_of_malformed_urls_ignores_queries_and_fragments_and_fails_closed() {
        for (raw, redacted) in [
            // `?` and `#` inside the password: these don't parse as intended.
            ("https://user:pa?ss@host/prices", "https://***@host/prices"),
            ("https://user:pa#ss@host", "https://***@host"),
            ("https://user:12?ss@host/", "https://***@host/"),
            ("https://user:pa?s#s@host?x#y", "https://***@host?x#y"),
            // `/` inside the password: redaction can't stop at the first `/`.
            ("https://user:pa/ss@host", "https://***@host"),
            ("https://user:pa/ss@host/prices", "https://***@host/prices"),
            ("https://user:p/a?s#s@ho st/", "https://***@ho st/"),
            // Several `@`: everything up to the last one before the path.
            ("https://user:p@ss@host/a@b", "https://***:***@host/a@b"),
            // An invalid host, so these don't parse at all.
            ("https://us@er:p@ss@ho st/", "https://***@ho st/"),
            ("https://us@er:p?a#ss@ho st", "https://***@ho st"),
            ("//user:pa?ss@host/", "//***@host/"),
            // No `//` right after a scheme: fail closed.
            ("user:pass@host", "<invalid URL>"),
            ("user:pa?ss@host//prices", "<invalid URL>"),
            ("mailto:alice@example.com", "<invalid URL>"),
            ("https:user:pa?ss@host", "<invalid URL>"),
            ("1https://user:pass@host/", "<invalid URL>"),
            ("https:\\\\user:pa?ss@ho st", "<invalid URL>"),
        ] {
            assert_eq!(redact_url(raw), redacted, "{raw}");
        }

        // Backslashes count as slashes in `https` URLs, so this one parses.
        assert_eq!(
            redact_url("https:\\\\user:pa ss@host"),
            "https://***:***@host/"
        );

        for raw in [
            "https://user:pa?ss@host/",
            "https://user:pa#ss@host/",
            "user:pa?ss@host",
        ] {
            let error = EnergyZero::builder().base_url(raw).build().unwrap_err();

            for text in [error.to_string(), format!("{error:?}")] {
                assert!(
                    !text.contains("user") && !text.contains("ss@"),
                    "{raw}: {text}"
                );
            }
        }
    }

    #[test]
    fn invalid_base_urls_are_rejected() {
        for url in [
            "not a url",
            "/v1/",
            "data:text/plain,prices",
            "ftp://example.com/",
        ] {
            let error = EnergyZero::builder().base_url(url).build().unwrap_err();

            assert!(
                matches!(&error, Error::InvalidUrl { url: given, .. } if given == url),
                "{url}: {error:?}"
            );
        }
    }

    #[test]
    fn a_base_url_with_a_query_or_fragment_is_rejected() {
        for url in [
            "https://api.example.com/v1/?token=secret",
            "https://api.example.com/v1?",
            "https://api.example.com/v1/#prices",
            "https://api.example.com/v1#",
        ] {
            let error = EnergyZero::builder().base_url(url).build().unwrap_err();

            assert!(
                matches!(&error, Error::InvalidUrl { url: given, reason }
                    if given == url && reason.contains("query or fragment")),
                "{url}: {error:?}"
            );
        }
    }

    #[test]
    fn request_paths_stay_below_the_base_url() {
        let client = EnergyZero::builder()
            .base_url("https://api.example.com/v1/")
            .build()
            .unwrap();

        for (path, expected) in [
            ("prices", "https://api.example.com/v1/prices"),
            ("/prices", "https://api.example.com/v1/prices"),
            (
                "prices%20today",
                "https://api.example.com/v1/prices%20today",
            ),
            (
                "a..b/.../prices",
                "https://api.example.com/v1/a..b/.../prices",
            ),
            ("", "https://api.example.com/v1/"),
        ] {
            assert_eq!(client.endpoint(path).unwrap().as_str(), expected, "{path}");
        }

        for path in [
            "..",
            "../admin",
            "/../admin",
            "prices/../../admin",
            "other/../prices",
            "%2e%2e/admin",
            ".%2E/admin",
            "..\\admin",
            // Separators and dots that a server may decode before resolving the path.
            "..%2fadmin",
            "..%2Fadmin",
            "%2e%2e%2fadmin",
            "prices%2f..%2f..%2fadmin",
            "prices/..%2f..%2fadmin",
            "..%5cadmin",
            "%5c..%5cadmin",
            "%2e%2e%5Cadmin",
            "%252e%252e/admin",
            "..%252fadmin",
            "https://example.com/v1/prices",
            "http://api.example.com/v1/prices",
            "data:text/plain,prices",
            // Tabs and line breaks, which URL parsers drop, inside dot segments and around
            // encoded separators.
            ".\t./admin",
            ".\n./admin",
            ".\r./admin",
            "\t../admin",
            "..\n/admin",
            "%2e\t%2e/admin",
            ".\r%2e/admin",
            "..%2\tf/admin",
            "..%\n2f/admin",
            "prices/%2\rF..%5\tc/admin",
            "\n%2f/admin",
            // Other control characters.
            "prices\0",
            "prices\u{7f}",
            "\u{1b}../admin",
            // A leading space, which `join` drops before following `..`.
            " ../admin",
            " /../admin",
        ] {
            let error = client.endpoint(path).unwrap_err();

            assert!(
                matches!(&error, Error::InvalidUrl { url, reason }
                    if url == path && reason.contains("outside the base URL")),
                "{path}: {error:?}"
            );
        }
    }

    #[test]
    fn is_below_compares_whole_path_segments_and_the_origin() {
        let base = Url::parse("https://user:pass@api.example.com/public/v1/").unwrap();
        let url = |text: &str| Url::parse(text).unwrap();

        for below in [
            "https://user:pass@api.example.com/public/v1/",
            "https://user:pass@api.example.com/public/v1/prices",
            "https://user:pass@api.example.com:443/public/v1/a/b?c#d",
        ] {
            assert!(is_below(&base, &url(below)), "{below}");
        }

        for outside in [
            "https://user:pass@api.example.com/public/v1x/prices",
            "https://user:pass@api.example.com/public/v1",
            "https://user:pass@api.example.com/public/",
            "https://user:pass@api.example.com/publicv1/prices",
            "https://user:pass@api.example.com:8443/public/v1/prices",
            "http://user:pass@api.example.com/public/v1/prices",
            "https://user:pass@api.example.com.evil/public/v1/prices",
            "https://other:pass@api.example.com/public/v1/prices",
            "https://user:other@api.example.com/public/v1/prices",
            "https://api.example.com/public/v1/prices",
            "data:text/plain,public/v1/prices",
        ] {
            assert!(!is_below(&base, &url(outside)), "{outside}");
        }
    }

    #[test]
    fn a_daily_default_interval_is_rejected() {
        for energy_type in EnergyType::ALL {
            let error = EnergyZero::builder()
                .default_energy_type(energy_type)
                .default_interval(Interval::Day)
                .build()
                .unwrap_err();

            assert!(
                matches!(
                    error,
                    Error::UnsupportedInterval {
                        interval: Interval::Day,
                        energy_type: EnergyType::Electricity
                    }
                ),
                "{energy_type}: {error:?}"
            );
            assert!(error.is_invalid_input());
        }

        // Gas ignores the default interval, as in the PHP package.
        for interval in [Interval::Quarter, Interval::Hour] {
            EnergyZero::builder()
                .default_energy_type(EnergyType::Gas)
                .default_interval(interval)
                .build()
                .unwrap();
        }
    }

    #[test]
    fn an_invalid_user_agent_is_invalid_input() {
        for user_agent in [
            "my-app/1.0\r\nX-Injected: yes",
            "tab\tis fine\u{7f}",
            "nul\0",
            "café/1.0",
        ] {
            let error = EnergyZero::builder()
                .user_agent(user_agent)
                .build()
                .unwrap_err();

            assert!(
                matches!(&error, Error::InvalidUserAgent { user_agent: given } if given == user_agent),
                "{user_agent:?}: {error:?}"
            );
            assert!(error.is_invalid_input() && !error.is_api(), "{error:?}");
        }

        for user_agent in ["my-app/1.0 (+https://example.com)", "with\ttab"] {
            EnergyZero::builder()
                .user_agent(user_agent)
                .build()
                .unwrap();
        }
    }

    #[test]
    fn a_zero_timeout_is_rejected() {
        let error = EnergyZero::builder()
            .timeout(Duration::ZERO)
            .build()
            .unwrap_err();
        assert!(matches!(error, Error::ZeroTimeout), "{error:?}");

        let error = EnergyZero::builder()
            .http_client(reqwest::Client::new())
            .timeout(Duration::ZERO)
            .build()
            .unwrap_err();
        assert!(matches!(error, Error::ZeroTimeout), "{error:?}");
    }

    #[test]
    fn a_custom_http_client_keeps_its_own_timeout() {
        let client = EnergyZero::builder()
            .http_client(reqwest::Client::new())
            .build()
            .unwrap();
        assert_eq!(client.timeout(), None);

        let client = EnergyZero::builder()
            .http_client(reqwest::Client::new())
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        assert_eq!(client.timeout(), Some(Duration::from_secs(3)));
    }

    #[test]
    fn the_user_agent_names_the_crate() {
        assert!(
            DEFAULT_USER_AGENT.starts_with(concat!("energyzero-rs/", env!("CARGO_PKG_VERSION")))
        );
    }

    #[test]
    fn prices_are_read_from_the_requested_list() {
        let client = EnergyZero::new().unwrap();
        let entry = |value: &str| {
            json!([{
                "start": "2026-12-01T23:00:00Z",
                "end": "2026-12-01T23:15:00Z",
                "price": { "value": value },
            }])
        };
        let response = json!({
            "base": entry("0.16875"),
            "base_with_vat": entry("0.2041875"),
            "all_in": entry("0.2596"),
            "all_in_with_vat": entry("0.314116"),
        });

        for (price_type, expected) in [
            (PriceType::Market, 0.16875),
            (PriceType::MarketWithVat, 0.2041875),
            (PriceType::AllIn, 0.2596),
            (PriceType::AllInWithVat, 0.314116),
        ] {
            let prices = client
                .parse_prices(&response, options(Interval::Quarter, price_type))
                .unwrap();

            assert_eq!(
                prices,
                [Price::new(
                    ts("2026-12-01T23:00:00Z"),
                    ts("2026-12-01T23:15:00Z"),
                    expected
                )]
            );
        }
    }

    #[test]
    fn a_missing_list_is_unexpected() {
        let client = EnergyZero::new().unwrap();
        let response = json!({ "interval": "RESPONSE_INTERVAL_HOUR" });

        let error = client
            .parse_prices(&response, options(Interval::Hour, PriceType::MarketWithVat))
            .unwrap_err();

        assert_eq!(
            error.to_string(),
            "the EnergyZero API returned no `base_with_vat` prices"
        );
    }

    #[test]
    fn malformed_prices_are_unexpected() {
        let client = EnergyZero::new().unwrap();

        for entry in [
            json!("0.21"),
            json!({ "price": { "value": "0.21" } }),
            json!({ "start": "soon", "price": { "value": "0.21" } }),
            json!({ "start": "2026-11-12T23:00:00Z", "price": {} }),
            json!({ "start": "2026-11-12T23:00:00Z", "price": { "value": "n/a" } }),
            json!({ "start": "2026-11-12T23:00:00Z", "price": { "value": "NaN" } }),
            json!({ "start": "2026-11-12T23:00:00Z", "end": "2026-11-12T22:00:00Z", "price": { "value": "0.21" } }),
        ] {
            let error = client.parse_price(&entry, Interval::Hour).unwrap_err();

            assert!(
                error
                    .to_string()
                    .starts_with("the EnergyZero API returned a price in an unexpected format"),
                "{entry}: {error}"
            );
        }
    }

    #[test]
    fn numbers_and_missing_ends_are_accepted() {
        let client = EnergyZero::new().unwrap();

        let price = client
            .parse_price(
                &json!({ "start": "2026-11-12T23:00:00Z", "price": { "value": 0.21 } }),
                Interval::Quarter,
            )
            .unwrap();
        assert_eq!(price.price, 0.21);
        assert_eq!(price.end, ts("2026-11-12T23:15:00Z"));

        let price = client
            .parse_price(
                &json!({ "start": "2026-11-12T23:00:00Z", "price": { "value": "0.21" } }),
                Interval::Hour,
            )
            .unwrap();
        assert_eq!(price.end, ts("2026-11-13T00:00:00Z"));
    }

    #[test]
    fn a_gas_day_without_an_end_lasts_until_six_the_next_morning() {
        let client = EnergyZero::new().unwrap();

        // The gas day of 24 October 2026 starts at 06:00 summer time and ends at 06:00 winter
        // time, 25 hours later.
        assert_eq!(
            client
                .slot_end(ts("2026-10-24T04:00:00Z"), Interval::Day)
                .unwrap(),
            ts("2026-10-25T05:00:00Z")
        );
        assert_eq!(
            client
                .slot_end(ts("2026-12-01T05:00:00Z"), Interval::Day)
                .unwrap(),
            ts("2026-12-02T05:00:00Z")
        );
    }

    #[test]
    fn a_404_with_code_5_means_no_prices() {
        let error = status_error(
            StatusCode::NOT_FOUND,
            r#"{"code":5,"message":"prices do not span the whole requested date","details":[]}"#
                .to_owned(),
        );
        assert!(
            matches!(&error, Error::NotPublished { message: Some(message) }
                if message == "prices do not span the whole requested date"),
            "{error:?}"
        );

        for body in ["", r#"{"code":3,"message":"bad request"}"#] {
            let error = status_error(StatusCode::NOT_FOUND, body.to_owned());
            assert!(matches!(error, Error::Status { .. }), "{body}: {error:?}");
        }

        let error = status_error(
            StatusCode::BAD_REQUEST,
            r#"{"code":5,"message":"no prices"}"#.to_owned(),
        );
        assert!(matches!(error, Error::Status { .. }), "{error:?}");
    }

    #[test]
    fn futures_are_send() {
        fn assert_send<T: Send>(_: &T) {}

        let client = EnergyZero::new().unwrap();
        let query = PriceQuery::today();

        assert_send(&client.energy_prices(query));
        assert_send(&client.current_price(PriceOptions::new()));
        assert_send(&client.request::<serde_json::Value, _>("prices", &[("a", "b")]));
    }

    #[test]
    fn the_client_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync + 'static>() {}

        assert_send_sync::<EnergyZero>();
        assert_send_sync::<EnergyZeroBuilder>();
        assert_send_sync::<Error>();
    }
}
