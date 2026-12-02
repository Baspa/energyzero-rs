//! The async HTTP client and its builder.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use reqwest::Url;
use reqwest::header::ACCEPT;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::clock::{Clock, SystemClock};
use crate::error::{Error, Result};
use crate::model::{EnergyPrices, Price};
use crate::query::{Defaults, PriceQuery, ResolvedQuery};
use crate::types::{EnergyType, Interval};

/// The API's base URL.
pub const DEFAULT_BASE_URL: &str = "https://api.energyzero.nl/v1/";

/// How long a request may take before it fails, unless configured otherwise.
///
/// The API sometimes takes tens of seconds to answer, so the default is generous.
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

/// The `Accept` header the original PHP client sends.
const ACCEPT_VALUE: &str = "application/json, text/plain";

/// An async client for EnergyZero's dynamic energy prices.
///
/// The client is cheap to clone: clones share one connection pool. Its defaults (hourly
/// electricity prices including VAT, in `Europe/Amsterdam`) are set with
/// [`EnergyZero::builder`], and each [`PriceQuery`] may override them.
///
/// ```no_run
/// use energyzero::{EnergyZero, PriceQuery};
///
/// # async fn run() -> energyzero::Result<()> {
/// let client = EnergyZero::new()?;
///
/// let prices = client.energy_prices(PriceQuery::today()).await?;
/// let cheapest = prices.lowest().expect("the API returned prices");
///
/// println!("Cheapest at {}: €{:.2}/kWh", cheapest.reading_date, cheapest.price);
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct EnergyZero {
    http: reqwest::Client,
    base_url: Url,
    timeout: Option<Duration>,
    time_zone: TimeZone,
    defaults: Defaults,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for EnergyZero {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnergyZero")
            .field("base_url", &self.base_url.as_str())
            .field("timeout", &self.timeout)
            .field("time_zone", &self.time_zone)
            .field("defaults", &self.defaults)
            .finish_non_exhaustive()
    }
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

    /// The interval used when a query doesn't set one.
    #[must_use]
    pub const fn default_interval(&self) -> Interval {
        self.defaults.interval
    }

    /// The energy type used when a query doesn't set one.
    #[must_use]
    pub const fn default_energy_type(&self) -> EnergyType {
        self.defaults.energy_type
    }

    /// Whether prices include VAT when a query doesn't say.
    #[must_use]
    pub const fn default_vat(&self) -> bool {
        self.defaults.vat
    }

    /// Sends a `GET` request to an endpoint relative to the base URL and decodes its JSON.
    ///
    /// This is the escape hatch for endpoints or parameters the typed methods don't cover.
    /// `query` is anything [`reqwest::RequestBuilder::query`] accepts, such as a slice of
    /// pairs or a struct deriving `Serialize`. Decode into [`serde_json::Value`] to inspect an
    /// unknown response.
    ///
    /// ```no_run
    /// # async fn run(client: energyzero::EnergyZero) -> energyzero::Result<()> {
    /// let raw: serde_json::Value = client
    ///     .request("energyprices", &[
    ///         ("fromDate", "2024-01-14T23:00:00.000Z"),
    ///         ("tillDate", "2024-01-15T22:59:59.999Z"),
    ///         ("interval", "4"),
    ///         ("usageType", "1"),
    ///         ("inclBtw", "true"),
    ///     ])
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Http`] when the request fails or times out, [`Error::Status`] when the
    /// API responds with an unsuccessful status (with an empty body when the body can't be
    /// read), [`Error::Decode`] when the body isn't the
    /// expected JSON, and [`Error::InvalidUrl`] when `path` can't be joined to the base URL or
    /// leads outside it, such as an absolute URL or a path with `..` segments.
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
            return Err(Error::Status { status, body });
        }

        let body = response.bytes().await?;
        serde_json::from_slice(&body).map_err(|source| Error::Decode {
            source,
            body: String::from_utf8_lossy(&body).into_owned(),
        })
    }

    /// Fetches the prices a query asks for.
    ///
    /// ```no_run
    /// use energyzero::jiff::civil::date;
    /// use energyzero::{EnergyZero, Interval, PriceQuery};
    ///
    /// # async fn run() -> energyzero::Result<()> {
    /// let client = EnergyZero::new()?;
    /// let query = PriceQuery::day(date(2024, 1, 15)).interval(Interval::Quarter);
    ///
    /// for price in &client.energy_prices(query).await? {
    ///     println!("{}: €{:.4}", price.reading_date, price.price);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails with [`Error::NoPrices`] when the API returns no prices for the period, with
    /// [`Error::InvalidDateRange`] when the query's start date is after its end date, with
    /// [`Error::UnsupportedInterval`] when asking for quarter-hour gas prices, and with the
    /// errors of [`request`](Self::request).
    #[doc(alias = "energyPrices")]
    pub async fn energy_prices(&self, query: PriceQuery) -> Result<EnergyPrices> {
        self.fetch(self.resolve(query, self.clock.now())?).await
    }

    /// Fetches gas prices: [`energy_prices`](Self::energy_prices) with the energy type set to
    /// [`EnergyType::Gas`].
    ///
    /// # Errors
    ///
    /// Fails like [`energy_prices`](Self::energy_prices).
    #[doc(alias = "gasPrices")]
    pub async fn gas_prices(&self, query: PriceQuery) -> Result<EnergyPrices> {
        self.energy_prices(query.energy_type(EnergyType::Gas)).await
    }

    /// Fetches a query's prices and returns the one that applies right now.
    ///
    /// Pass [`PriceQuery::today()`], optionally with overrides such as
    /// `PriceQuery::today().energy_type(EnergyType::Gas)`.
    ///
    /// The price is looked up at the moment the response arrives, not when the request was sent.
    /// When the local day changes while the request is underway (around midnight), the query no
    /// longer means the same day, so the client fetches the new day's prices once more.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::PriceNotFound`] when no returned price covers the current moment, and
    /// like [`energy_prices`](Self::energy_prices) otherwise.
    #[doc(alias = "getCurrentPrice")]
    pub async fn current_price(&self, query: PriceQuery) -> Result<Price> {
        let requested = self.resolve(query, self.clock.now())?;
        let mut prices = self.fetch(requested).await?;
        let mut now = self.clock.now();

        // A relative query such as `today` may mean another day by now: fetch that day once.
        let current = self.resolve(query, now)?;
        if current != requested {
            prices = self.fetch(current).await?;
            now = self.clock.now();
        }

        prices.price_at(now).ok_or(Error::PriceNotFound { at: now })
    }

    /// Fetches a query's prices and keeps those starting on one of `hours` (0 to 23), in the
    /// client's time zone.
    ///
    /// # Errors
    ///
    /// Fails like [`energy_prices`](Self::energy_prices).
    #[doc(alias = "getPricesForHours")]
    pub async fn prices_for_hours(&self, query: PriceQuery, hours: &[i8]) -> Result<Vec<Price>> {
        let prices = self.energy_prices(query).await?;

        Ok(prices.at_hours(hours, &self.time_zone))
    }

    /// Fetches a query's prices and returns their average, as the API reports it (or the mean of
    /// the prices when the API leaves it out).
    ///
    /// # Errors
    ///
    /// Fails like [`energy_prices`](Self::energy_prices).
    #[doc(alias = "getAveragePriceForPeriod")]
    pub async fn average_price(&self, query: PriceQuery) -> Result<f64> {
        let prices = self.energy_prices(query).await?;

        prices
            .average
            .or_else(|| prices.mean())
            .ok_or(Error::NoPrices)
    }

    /// Fetches a query's prices and returns the lowest.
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

    /// Fetches a query's prices and returns the highest.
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
    #[doc(alias = "cheapest_hours")]
    pub async fn valley_prices(&self, query: PriceQuery, count: usize) -> Result<Vec<Price>> {
        Ok(self.energy_prices(query).await?.valley(count))
    }

    /// Joins `path` onto the base URL, refusing any path that leads outside it.
    fn endpoint(&self, path: &str) -> Result<Url> {
        let invalid = |reason: String| Error::InvalidUrl {
            url: path.to_owned(),
            reason,
        };

        let url = self
            .base_url
            .join(path.trim_start_matches('/'))
            .map_err(|error| invalid(error.to_string()))?;

        // `join` follows absolute URLs and `..` segments. The base URL ends in `/` and has no
        // query or fragment, so every URL below it starts with it.
        if !url.as_str().starts_with(self.base_url.as_str()) {
            return Err(invalid(format!(
                "the path leads outside the base URL {}",
                self.base_url
            )));
        }

        Ok(url)
    }

    fn resolve(&self, query: PriceQuery, now: Timestamp) -> Result<ResolvedQuery> {
        query.resolve(now, &self.time_zone, self.defaults)
    }

    async fn fetch(&self, query: ResolvedQuery) -> Result<EnergyPrices> {
        let prices: EnergyPrices = self.request("energyprices", &query.params()).await?;

        if prices.is_empty() {
            return Err(Error::NoPrices);
        }

        Ok(prices)
    }
}

/// Configures and builds an [`EnergyZero`] client.
///
/// ```
/// use std::time::Duration;
///
/// use energyzero::{EnergyType, EnergyZero, Interval};
///
/// let client = EnergyZero::builder()
///     .default_interval(Interval::Quarter)
///     .default_energy_type(EnergyType::Electricity)
///     .default_vat(false)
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
            .field("base_url", &self.base_url)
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

    /// Sends requests to another base URL, such as a mock server in tests.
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
    pub fn time_zone(mut self, time_zone: TimeZone) -> Self {
        self.time_zone = Some(time_zone);
        self
    }

    /// Fetches prices at this interval when a query doesn't set one (the default is
    /// [`Interval::Hour`]).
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

    /// Includes VAT in the prices when a query doesn't say (the default is `true`).
    pub const fn default_vat(mut self, include: bool) -> Self {
        self.defaults.vat = include;
        self
    }

    /// Builds the client.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::InvalidUrl`] when the base URL isn't an absolute `http` or `https`
    /// URL or has a query or fragment, with [`Error::ZeroTimeout`] when the timeout is zero, with [`Error::Time`] when no time zone was set and the time zone database lacks
    /// `Europe/Amsterdam`, and with [`Error::Http`] when the HTTP client can't be initialised.
    pub fn build(self) -> Result<EnergyZero> {
        if self.timeout == Some(Duration::ZERO) {
            return Err(Error::ZeroTimeout);
        }

        let base_url = parse_base_url(&self.base_url)?;

        let time_zone = match self.time_zone {
            Some(time_zone) => time_zone,
            None => TimeZone::get(DEFAULT_TIME_ZONE)?,
        };

        let (http, timeout) = match self.http {
            Some(http) => (http, self.timeout),
            None => {
                let http = reqwest::Client::builder()
                    .user_agent(self.user_agent.as_deref().unwrap_or(DEFAULT_USER_AGENT))
                    .build()?;

                (http, Some(self.timeout.unwrap_or(DEFAULT_TIMEOUT)))
            }
        };

        Ok(EnergyZero {
            http,
            base_url,
            timeout,
            time_zone,
            defaults: self.defaults,
            clock: self.clock.unwrap_or_else(|| Arc::new(SystemClock)),
        })
    }
}

fn parse_base_url(raw: &str) -> Result<Url> {
    let invalid = |reason: String| Error::InvalidUrl {
        url: raw.to_owned(),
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
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use jiff::SignedDuration;
    use serde_json::{Value, json};
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    /// A client for `server` whose clock reads `times` in order, one per reading, and then
    /// keeps reading the last one.
    fn client_at(server: &MockServer, times: &[&str]) -> EnergyZero {
        let times = Mutex::new(times.iter().map(|time| ts(time)).collect::<VecDeque<_>>());
        let clock = move || {
            let mut times = times.lock().unwrap();
            if times.len() > 1 {
                times.pop_front().unwrap()
            } else {
                *times.front().expect("a scripted time")
            }
        };

        EnergyZero::builder()
            .base_url(server.uri())
            .clock(clock)
            .build()
            .unwrap()
    }

    fn ts(time: &str) -> Timestamp {
        time.parse().unwrap()
    }

    /// An hourly API response with one price per hour from `first`, priced 0.01 apart.
    fn hourly(first: &str, hours: i64) -> Value {
        let first = ts(first);
        let prices: Vec<Value> = (0..hours)
            .map(|hour| {
                let reading_date = first + SignedDuration::from_hours(hour);
                json!({ "readingDate": reading_date.to_string(), "price": 0.2 + 0.01 * hour as f64 })
            })
            .collect();
        let till = first + SignedDuration::from_hours(hours) - SignedDuration::from_millis(1);

        json!({
            "Prices": prices,
            "intervalType": 4,
            "fromDate": first.to_string(),
            "tillDate": till.to_string(),
        })
    }

    /// Serves `body` for the day starting at `from`, and expects `requests` such requests.
    async fn serve_day(server: &MockServer, from: &str, body: Value, requests: u64) {
        Mock::given(method("GET"))
            .and(path("/energyprices"))
            .and(query_param("fromDate", from))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(requests)
            .mount(server)
            .await;
    }

    /// Live hourly gas prices for 2 December 2026 in Amsterdam, captured that morning: 1.02
    /// (the gas day of 1 December) until 06:00, then 0.99.
    const GAS_DAY: &str = include_str!("../tests/fixtures/gas_day.json");

    /// The same day's gas prices, captured the evening before: only the hours before 06:00.
    const GAS_BEFORE_NEW_GAS_DAY: &str =
        include_str!("../tests/fixtures/gas_before_new_gas_day.json");

    fn fixture(json: &str) -> Value {
        serde_json::from_str(json).unwrap()
    }

    #[tokio::test]
    async fn the_current_gas_price_before_six_comes_from_todays_prices() {
        let server = MockServer::start().await;
        serve_day(&server, "2026-12-01T23:00:00.000Z", fixture(GAS_DAY), 2).await;
        let query = PriceQuery::today().energy_type(EnergyType::Gas);

        // 03:30 in Amsterdam on 2 December: still the gas day that started on 1 December.
        let client = client_at(&server, &["2026-12-02T02:30:00Z"]);
        let price = client.current_price(query).await.unwrap();
        assert_eq!(price.reading_date, ts("2026-12-02T02:00:00Z"));
        assert_eq!(price.price, 1.02);

        // 07:30: the gas day of 2 December.
        let client = client_at(&server, &["2026-12-02T06:30:00Z"]);
        let price = client.current_price(query).await.unwrap();
        assert_eq!(price.reading_date, ts("2026-12-02T06:00:00Z"));
        assert_eq!(price.price, 0.99);
    }

    #[tokio::test]
    async fn the_current_gas_price_is_not_found_until_the_new_gas_day_is_published() {
        let server = MockServer::start().await;
        serve_day(
            &server,
            "2026-12-01T23:00:00.000Z",
            fixture(GAS_BEFORE_NEW_GAS_DAY),
            2,
        )
        .await;
        let query = PriceQuery::today().energy_type(EnergyType::Gas);

        // 05:59 in Amsterdam: the previous gas day still applies.
        let client = client_at(&server, &["2026-12-02T04:59:00Z"]);
        assert_eq!(client.current_price(query).await.unwrap().price, 1.02);

        // 06:30: a new gas day whose price isn't published yet.
        let client = client_at(&server, &["2026-12-02T05:30:00Z"]);
        let error = client.current_price(query).await.unwrap_err();
        assert!(matches!(error, Error::PriceNotFound { .. }), "{error:?}");
    }

    #[tokio::test]
    async fn current_price_uses_the_time_the_response_arrived() {
        let server = MockServer::start().await;
        serve_day(
            &server,
            "2026-11-30T23:00:00.000Z",
            hourly("2026-11-30T23:00:00Z", 24),
            1,
        )
        .await;

        // Sent at 10:59:59 in Amsterdam, answered at 11:00:01.
        let client = client_at(&server, &["2026-12-01T09:59:59Z", "2026-12-01T10:00:01Z"]);
        let price = client.current_price(PriceQuery::today()).await.unwrap();

        assert_eq!(price.reading_date, ts("2026-12-01T10:00:00Z"));
    }

    #[tokio::test]
    async fn current_price_fetches_the_new_day_when_midnight_passes_during_the_request() {
        let server = MockServer::start().await;
        serve_day(
            &server,
            "2026-11-30T23:00:00.000Z",
            hourly("2026-11-30T23:00:00Z", 24),
            1,
        )
        .await;
        serve_day(
            &server,
            "2026-12-01T23:00:00.000Z",
            hourly("2026-12-01T23:00:00Z", 24),
            1,
        )
        .await;

        // Sent at 23:59:59 on 1 December, answered at 00:00:01 on 2 December.
        let client = client_at(&server, &["2026-12-01T22:59:59Z", "2026-12-01T23:00:01Z"]);
        let price = client.current_price(PriceQuery::today()).await.unwrap();

        assert_eq!(price.reading_date, ts("2026-12-01T23:00:00Z"));
    }

    #[tokio::test]
    async fn current_price_fetches_the_new_day_only_once() {
        let server = MockServer::start().await;
        serve_day(
            &server,
            "2026-11-30T23:00:00.000Z",
            hourly("2026-11-30T23:00:00Z", 24),
            1,
        )
        .await;
        serve_day(
            &server,
            "2026-12-01T23:00:00.000Z",
            hourly("2026-12-01T23:00:00Z", 24),
            1,
        )
        .await;

        let client = client_at(
            &server,
            &[
                "2026-12-01T22:59:59Z",
                "2026-12-01T23:00:01Z",
                "2026-12-02T23:00:01Z",
            ],
        );
        let error = client.current_price(PriceQuery::today()).await.unwrap_err();

        assert!(
            matches!(error, Error::PriceNotFound { at } if at == ts("2026-12-02T23:00:01Z")),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn current_price_does_not_refetch_a_fixed_day() {
        let server = MockServer::start().await;
        serve_day(
            &server,
            "2026-11-30T23:00:00.000Z",
            hourly("2026-11-30T23:00:00Z", 24),
            1,
        )
        .await;

        let client = client_at(&server, &["2026-12-01T22:59:59Z", "2026-12-01T23:00:01Z"]);
        let query = PriceQuery::day(jiff::civil::date(2026, 12, 1));
        let error = client.current_price(query).await.unwrap_err();

        assert!(matches!(error, Error::PriceNotFound { .. }), "{error:?}");
    }

    #[test]
    fn defaults_match_the_php_client() {
        let client = EnergyZero::new().unwrap();

        assert_eq!(client.base_url().as_str(), "https://api.energyzero.nl/v1/");
        assert_eq!(client.default_interval(), Interval::Hour);
        assert_eq!(client.default_energy_type(), EnergyType::Electricity);
        assert!(client.default_vat());
        assert_eq!(client.time_zone().iana_name(), Some("Europe/Amsterdam"));
        assert_eq!(client.timeout(), Some(DEFAULT_TIMEOUT));
    }

    #[test]
    fn the_builder_sets_the_defaults() {
        let client = EnergyZero::builder()
            .default_interval(Interval::Quarter)
            .default_energy_type(EnergyType::Gas)
            .default_vat(false)
            .time_zone(TimeZone::UTC)
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();

        assert_eq!(client.default_interval(), Interval::Quarter);
        assert_eq!(client.default_energy_type(), EnergyType::Gas);
        assert!(!client.default_vat());
        assert_eq!(client.time_zone(), &TimeZone::UTC);
        assert_eq!(client.timeout(), Some(Duration::from_secs(5)));
    }

    #[test]
    fn a_trailing_slash_is_added_to_the_base_url() {
        let client = EnergyZero::builder()
            .base_url("http://localhost:8080/v1")
            .build()
            .unwrap();

        assert_eq!(client.base_url().as_str(), "http://localhost:8080/v1/");
        assert_eq!(
            client.base_url().join("energyprices").unwrap().as_str(),
            "http://localhost:8080/v1/energyprices"
        );
    }

    #[test]
    fn invalid_base_urls_are_rejected() {
        for url in [
            "not a url",
            "/v1/",
            "mailto:prices@example.com",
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
            ("energyprices", "https://api.example.com/v1/energyprices"),
            ("/energyprices", "https://api.example.com/v1/energyprices"),
            (
                "prices/../energyprices",
                "https://api.example.com/v1/energyprices",
            ),
            ("", "https://api.example.com/v1/"),
        ] {
            assert_eq!(client.endpoint(path).unwrap().as_str(), expected, "{path}");
        }

        for path in [
            "..",
            "../admin",
            "/../admin",
            "energyprices/../../admin",
            "%2e%2e/admin",
            "..\\admin",
            "https://example.com/v1/energyprices",
            "http://api.example.com/v1/energyprices",
            "mailto:prices@example.com",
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
    fn futures_are_send() {
        fn assert_send<T: Send>(_: &T) {}

        let client = EnergyZero::new().unwrap();
        let query = PriceQuery::today();

        assert_send(&client.energy_prices(query));
        assert_send(&client.current_price(query));
        assert_send(&client.request::<serde_json::Value, _>("energyprices", &[("a", "b")]));
    }

    #[test]
    fn the_client_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync + 'static>() {}

        assert_send_sync::<EnergyZero>();
        assert_send_sync::<EnergyZeroBuilder>();
        assert_send_sync::<Error>();
    }
}
