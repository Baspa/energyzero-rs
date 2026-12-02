# energyzero

[![Crates.io](https://img.shields.io/crates/v/energyzero.svg)](https://crates.io/crates/energyzero)
[![Docs.rs](https://docs.rs/energyzero/badge.svg)](https://docs.rs/energyzero)
[![CI](https://github.com/Baspa/energyzero-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/Baspa/energyzero-rs/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE.md)

An async Rust client for the dynamic (day-ahead) electricity and gas prices that
[EnergyZero](https://www.energyzero.nl/) publishes for the Dutch market. It's a Rust port of the
PHP package [baspa/energyzero-php-api](https://github.com/Baspa/energyzero-php-api).

> **Unofficial:** this crate is not affiliated with or endorsed by EnergyZero. The API it uses is
> public but undocumented, and may change without notice.

> [!WARNING]
> **Alpha release.** `0.1.0-alpha.1` is a pre-release. The API may change in breaking ways before
> 1.0.

- Typed queries: whole days in `Europe/Amsterdam`, converted to the UTC range the API expects
  (daylight saving time included).
- Typed responses with helpers: current, lowest, highest and average price, prices above or below
  a threshold, the most expensive and the cheapest moments.
- Quarter-hour, hourly, daily, weekly, monthly and yearly intervals; electricity and gas; with or
  without VAT.
- Async, built on [`reqwest`](https://docs.rs/reqwest) with rustls (no OpenSSL or native-tls).
- Optional [Laravel Rust](https://laravel.com/rust) integration.

## Installation

```shell
cargo add energyzero@0.1.0-alpha.1
```

The client is async, so you also need a runtime such as [Tokio](https://tokio.rs).

## Price availability

| Energy type | A price applies to | New prices are published |
| --- | --- | --- |
| Electricity | One hour or quarter-hour of a calendar day | Tomorrow's, around **14:00 UTC** (15:00 CET / 16:00 CEST) |
| Gas | A gas day, from **06:00 to 06:00** local time | The new gas day's, early on that day itself |

The API still returns gas prices per calendar day, hour by hour: the hours before 06:00 carry the
previous gas day's price. So `current_price` for gas works before 06:00 as well, and a gas query
for tomorrow returns only tomorrow's hours before 06:00 until the new gas day's price is out (the
PHP client puts that around 05:00 UTC). Between 06:00 and that moment, `current_price` for gas
fails with `Error::PriceNotFound` instead of returning a stale price.

## Usage

```rust
use energyzero::{EnergyZero, PriceQuery};

#[tokio::main]
async fn main() -> Result<(), energyzero::Error> {
    let client = EnergyZero::new()?;

    let prices = client.energy_prices(PriceQuery::today()).await?;

    for price in &prices {
        println!("{}: €{:.2}/kWh", price.reading_date, price.price);
    }

    Ok(())
}
```

`cargo run --example prices` prints today's prices in Amsterdam time.

### Choosing what to fetch

A `PriceQuery` covers whole calendar days in the client's time zone (`Europe/Amsterdam` by
default). Options you don't set fall back to the client's defaults: hourly electricity prices
including VAT.

```rust
use energyzero::jiff::civil::date;
use energyzero::{EnergyType, Interval, PriceQuery};

let today = PriceQuery::today();
let tomorrow = PriceQuery::tomorrow();
let one_day = PriceQuery::day(date(2024, 1, 15));
let two_days = PriceQuery::new(date(2024, 1, 1), date(2024, 1, 2));

let quarter_hours_without_vat = PriceQuery::today()
    .interval(Interval::Quarter)
    .vat(false);
let gas = PriceQuery::today().energy_type(EnergyType::Gas);
```

| Interval | API code | Description |
| --- | --- | --- |
| `Interval::Quarter` | 3 | 15-minute prices (electricity only; gas fails with `Error::UnsupportedInterval`) |
| `Interval::Hour` | 4 | Hourly prices (default) |
| `Interval::Day` | 5 | Daily prices |
| `Interval::Week` | 6 | Weekly prices |
| `Interval::Month` | 7 | Monthly prices |
| `Interval::Year` | 8 | Yearly prices |

`Interval` and `EnergyType` also parse from their names or API codes (`"quarter".parse()`,
`Interval::try_from(4)`).

### Changing the client's defaults

```rust
use std::time::Duration;

use energyzero::{EnergyType, EnergyZero, Interval};

let client = EnergyZero::builder()
    .default_interval(Interval::Quarter)
    .default_energy_type(EnergyType::Electricity)
    .default_vat(false)
    .timeout(Duration::from_secs(10)) // the default is 30 seconds
    .build()?;
```

The builder also accepts a custom base URL (for example a mock server in tests), a `User-Agent`,
a time zone, and your own `reqwest::Client` (`energyzero::reqwest` re-exports the version this
crate uses).

### Helpers

Each helper fetches the query's prices and analyses them:

```rust
use energyzero::PriceQuery;

let today = PriceQuery::today();

let now = client.current_price(today).await?;
let at_8_and_18 = client.prices_for_hours(today, &[8, 18]).await?; // hours in Amsterdam time
let average = client.average_price(today).await?;
let lowest = client.lowest_price(today).await?;
let highest = client.highest_price(today).await?;
let expensive = client.prices_above(today, 0.30).await?;
let cheap = client.prices_below(today, 0.20).await?;
let peak = client.peak_prices(today, 5).await?; // most expensive first
let valley = client.valley_prices(today, 5).await?; // cheapest first
let gas = client.gas_prices(today).await?;
```

To answer several questions from one request, fetch the prices once and use the same helpers on
the response:

```rust
use energyzero::jiff::Timestamp;

let prices = client.energy_prices(PriceQuery::today()).await?;

let cheapest_three = prices.valley(3);
let lowest = prices.lowest();
let mean = prices.mean(); // exact; `prices.average` is the API's rounded figure
let current = prices.current();
let at_noon = prices.price_at("2024-01-15T11:00:00Z".parse::<Timestamp>()?);
let mornings = prices.at_hours(&[7, 8, 9], client.time_zone());
```

`current()` and `price_at()` return `None` for a moment no published price covers. A quarter-hour
or hourly price covers only its own slot, so asking for 10:00 tomorrow before tomorrow's prices
are published returns `None` rather than today's last price.

`EnergyPrices` serializes back to the API's own JSON format, so you can cache a response and read
it again later.

### Dates and time zones

`Price::reading_date` is an exact instant (a [`jiff::Timestamp`](https://docs.rs/jiff)). Use
`price.reading_date_in(client.time_zone())` to show it in local time. A day in a query becomes the
UTC range the API expects: 15 January 2024 is `2024-01-14T23:00:00.000Z` through
`2024-01-15T22:59:59.999Z`, and 15 July 2024 is `2024-07-14T22:00:00.000Z` through
`2024-07-15T21:59:59.999Z`.

On systems without a time zone database (such as minimal containers without
`/usr/share/zoneinfo`), enable the `bundled-tzdb` feature.

### Errors

Every fallible method returns `energyzero::Result<T>`. The `Error` enum separates transport
failures and timeouts (`Error::Http`), unsuccessful HTTP statuses (`Error::Status`, with the
response body when it can be read and an empty body otherwise), unexpected JSON
(`Error::Decode`), periods without prices (`Error::NoPrices`, for example before tomorrow's
prices are published), and invalid input such as a reversed date range, quarter-hour gas prices
(`Error::UnsupportedInterval`), an invalid base URL (`Error::InvalidUrl`, also for a base URL
with a query or fragment) or a zero timeout (`Error::ZeroTimeout`); `build` checks the last two.

### Raw requests

`client.request::<T, _>(path, &query)` sends a `GET` request to any endpoint relative to the base
URL and decodes the JSON into any `T: Deserialize`, such as `serde_json::Value`. A path that
leads outside the base URL, such as an absolute URL or one with `..` segments, fails with
`Error::InvalidUrl` before anything is sent.

## Laravel Rust integration

Enable the `laravel` feature to use the client in a [Laravel Rust](https://laravel.com/rust)
application:

```shell
cargo add energyzero@0.1.0-alpha.1 --features laravel
```

Register the service provider in `src/app.rs`:

```rust
use laravel::Application;

Application::configure()
    .with_providers(|providers| {
        providers.add(energyzero::laravel::EnergyZeroServiceProvider);
    })
```

The provider reads an `EnergyZeroConfig` section from the environment and registers the client
as a singleton, so handlers, commands, jobs and listeners can inject it:

```rust
use energyzero::{EnergyZero, PriceQuery};
use laravel::container::Inject;

pub async fn current_price(energyzero: Inject<EnergyZero>) -> laravel::Result<String> {
    let price = energyzero.current_price(PriceQuery::today()).await?;

    Ok(format!("€{:.2}/kWh", price.price))
}
```

| Variable | Default |
| --- | --- |
| `ENERGYZERO_BASE_URL` | `https://api.energyzero.nl/v1/` |
| `ENERGYZERO_TIMEOUT` (seconds, more than 0) | `30` |
| `ENERGYZERO_INTERVAL` (`quarter`, `hour`, `day`, `week`, `month`, `year`) | `hour` |
| `ENERGYZERO_ENERGY_TYPE` (`electricity`, `gas`) | `electricity` |
| `ENERGYZERO_VAT` | `true` |
| `ENERGYZERO_TIMEZONE` | `Europe/Amsterdam` |
| `ENERGYZERO_USER_AGENT` | `energyzero-rs/<version> (+https://github.com/Baspa/energyzero-rs)` |

An invalid value stops the application from starting, as does a base URL or time zone the client
rejects. Change settings in code with
`config.section_mut::<EnergyZeroConfig>()` in `with_config`, or replace the client with
`app.instance(..)` in `with_services`. Without the feature, the crate doesn't depend on
`laravel-rust` at all.

## Coming from the PHP package

| PHP (`baspa/energyzero-php-api`) | Rust (`energyzero`) |
| --- | --- |
| `new EnergyZero()` | `EnergyZero::new()?` or `EnergyZero::builder()…build()?` |
| `setDefaultInterval()`, `setDefaultEnergyType()` | `builder().default_interval()`, `.default_energy_type()`, `.default_vat()` |
| `energyPrices($start, $end, $interval, $vat, $type)` | `energy_prices(PriceQuery::new(start, end).interval(..).vat(..).energy_type(..))` |
| `gasPrices()` | `gas_prices(query)` |
| `getCurrentPrice()` | `current_price(PriceQuery::today())` |
| `getPricesForHours($date, $hours)` | `prices_for_hours(PriceQuery::day(date), &hours)` (local hours) |
| `getAveragePriceForPeriod()` | `average_price(query)` |
| `getLowestPriceForPeriod()`, `getHighestPriceForPeriod()` | `lowest_price(query)`, `highest_price(query)` |
| `getPricesAboveThreshold()`, `getPricesBelowThreshold()` | `prices_above(query, t)`, `prices_below(query, t)` |
| `getPeakHours()`, `getValleyHours()` | `peak_prices(query, n)`, `valley_prices(query, n)` |
| `request($uri, $params)` | `request::<T, _>(path, &params)` |

Methods return typed values (`EnergyPrices`, `Price`, `f64`) instead of arrays, and failures are
`Err` values instead of `null` or exceptions.

## Features

| Feature | Enables |
| --- | --- |
| `laravel` | `energyzero::laravel`: a service provider and config section for Laravel Rust |
| `bundled-tzdb` | Bundles the IANA time zone database in the binary |

## Testing

```shell
cargo test                  # unit tests and mock-server integration tests
cargo test --all-features   # also the Laravel Rust integration tests
cargo test --test live -- --ignored   # against the live API
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## License

The MIT License (MIT). See [LICENSE.md](LICENSE.md).
