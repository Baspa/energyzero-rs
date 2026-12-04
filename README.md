# energyzero

[![Crates.io](https://img.shields.io/crates/v/energyzero.svg)](https://crates.io/crates/energyzero)
[![Docs.rs](https://docs.rs/energyzero/badge.svg)](https://docs.rs/energyzero)
[![CI](https://github.com/Baspa/energyzero-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/Baspa/energyzero-rs/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE.md)

An async Rust client for the dynamic (day-ahead) electricity and gas prices that
[EnergyZero](https://www.energyzero.nl/) publishes for the Dutch market. It's a Rust port of the
PHP package [baspa/energyzero-php-api](https://github.com/Baspa/energyzero-php-api) **v3.1.0**,
and uses the same public API (`https://public.api.energyzero.nl/public/v1/prices`).

> **Unofficial:** this crate is not affiliated with or endorsed by EnergyZero. The API it uses is
> public but undocumented, and may change without notice.

> [!WARNING]
> **Alpha release.** `0.1.0-alpha.1` is a pre-release. The API may change in breaking ways before
> 1.0.

- Quarter-hour and hourly electricity prices, daily gas prices.
- Market and all-in prices, with or without VAT.
- Typed queries of whole days, in `Europe/Amsterdam` or any other time zone (daylight saving time
  included), and typed prices with an exact start and end.
- Helpers for the current, lowest, highest and average price, prices above or below a threshold,
  and the most expensive and cheapest slots.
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
| Electricity | A quarter-hour or hour of a Dutch day (00:00 to 24:00) | Around **14:00 UTC** (15:00 CET / 16:00 CEST), for the next day |
| Gas | A gas day, from **06:00 to 06:00** Dutch time | Around **05:00 UTC** (06:00 CET / 07:00 CEST), when the gas day starts |

Days that aren't published yet have no prices. A query that only covers such days fails with
`Error::NoPrices`; a query that partly covers them returns the prices that are published.

## Usage

```rust
use energyzero::{EnergyZero, PriceOptions, PriceQuery};

#[tokio::main]
async fn main() -> Result<(), energyzero::Error> {
    let client = EnergyZero::new()?;

    let prices = client.energy_prices(PriceQuery::today()).await?;
    for price in &prices {
        println!("{}: €{:.4}/kWh", price.start, price.price);
    }

    let now = client.current_price(PriceOptions::new()).await?;
    println!("Now: €{:.4}/kWh until {}", now.price, now.end);

    Ok(())
}
```

`cargo run --example prices` prints today's quarter-hour prices in Amsterdam time.

Each `Price` has a `start`, an `end` and a `price`, in euro per kWh for electricity and per m³
for gas. A slot runs from its start up to, but not including, its end.

### Choosing what to fetch

A `PriceQuery` covers whole calendar days, both ends included, in the client's time zone
(`Europe/Amsterdam` by default). Options you don't set fall back to the client's defaults:
hourly electricity market prices with VAT.

```rust
use energyzero::jiff::civil::date;
use energyzero::{EnergyType, Interval, PriceQuery, PriceType};

let today = PriceQuery::today();
let tomorrow = PriceQuery::tomorrow();
let one_day = PriceQuery::day(date(2026, 11, 13));
let two_days = PriceQuery::new(date(2026, 11, 12), date(2026, 11, 13));

let all_in_quarters = PriceQuery::today()
    .interval(Interval::Quarter)
    .price_type(PriceType::AllInWithVat);
let gas = PriceQuery::today().energy_type(EnergyType::Gas);
```

| Price type | API key | Description |
| --- | --- | --- |
| `PriceType::Market` | `base` | Market price, without VAT |
| `PriceType::MarketWithVat` | `base_with_vat` | Market price with 21% VAT (default) |
| `PriceType::AllIn` | `all_in` | All-in price as EnergyZero calculates it: the market price plus energy tax and surcharges, without VAT |
| `PriceType::AllInWithVat` | `all_in_with_vat` | All-in price with 21% VAT |

| Interval | Code | Available for |
| --- | --- | --- |
| `Interval::Quarter` | 3 | Electricity |
| `Interval::Hour` | 4 | Electricity (default) |
| `Interval::Day` | 5 | Gas (always) |

Gas without an interval is daily. `Interval::Day` for electricity, or any other interval for gas,
fails with `Error::UnsupportedInterval` before a request is sent. `Interval`, `EnergyType` and
`PriceType` also parse from their names (`"quarter".parse()`, `"all_in_with_vat".parse()`), and
`Interval` and `EnergyType` convert from the PHP package's integer values
(`Interval::try_from(4)`); the removed week, month and year codes 6, 7 and 8 are rejected.

### Changing the client's defaults

```rust
use std::time::Duration;

use energyzero::{EnergyType, EnergyZero, Interval, PriceType};

let client = EnergyZero::builder()
    .default_interval(Interval::Quarter) // electricity: quarter or hour; gas is always daily
    .default_energy_type(EnergyType::Electricity)
    .default_price_type(PriceType::AllInWithVat)
    .timeout(Duration::from_secs(10)) // the default is 30 seconds
    .build()?;
```

The builder also accepts a custom base URL (a proxy, or a mock server in tests), a
`User-Agent`, a time zone, a clock, and your own `reqwest::Client` (`energyzero::reqwest`
re-exports the version this crate uses).

### Helpers

Each helper fetches the query's prices and analyses them:

```rust
use energyzero::{EnergyType, PriceOptions, PriceQuery};

let today = PriceQuery::today();

let now = client.current_price(PriceOptions::new()).await?;
let gas_now = client
    .current_price(PriceOptions::new().energy_type(EnergyType::Gas))
    .await?;
let at_8_and_18 = client.prices_for_hours(today, &[8, 18]).await?; // hourly, local hours
let average = client.average_price(today).await?; // the unrounded mean
let lowest = client.lowest_price(today).await?; // the earliest one on a tie
let highest = client.highest_price(today).await?;
let expensive = client.prices_above(today, 0.30).await?;
let cheap = client.prices_below(today, 0.20).await?;
let peak = client.peak_prices(today, 5).await?; // most expensive first
let valley = client.valley_prices(today, 5).await?; // cheapest first
let gas = client.gas_prices(today).await?;
```

`current_price` asks for today's Dutch day, and for yesterday's when today's prices don't cover
the current moment: before 06:00 the current gas day started the previous morning. It returns
`Error::PriceNotFound` when no published price covers the moment. `prices_for_hours` always
fetches hourly prices and fails for gas, which only has daily prices.

To answer several questions with one request, fetch the prices once and use the same helpers on
the result:

```rust
use energyzero::jiff::Timestamp;

let prices = client.energy_prices(PriceQuery::today()).await?;

let cheapest_three = prices.valley(3);
let lowest = prices.lowest();
let average = prices.average();
let current = prices.price_at(client.now()); // `now` reads the client's clock
let at_noon = prices.price_at("2026-11-13T11:00:00Z".parse::<Timestamp>()?);
let mornings = prices.at_hours(&[7, 8, 9], client.time_zone());
```

`price_at` returns `None` for a moment no slot covers, such as tomorrow 10:00
before tomorrow's prices are published. `EnergyPrices` and `Price` implement `Serialize` and
`Deserialize`, so you can cache a result and read it again later.

### Dates and time zones

The API serves one Dutch day per request, and the response includes the day before it. The
client requests every Dutch day a query touches, newest first, skips days an earlier response
already covered (so a range costs about one request per two days), and keeps the slots that
start inside the query's days.

With another time zone, a query's days are that zone's days:

```rust
use energyzero::EnergyZero;
use energyzero::jiff::tz::TimeZone;

let client = EnergyZero::builder()
    .time_zone(TimeZone::get("Europe/London")?)
    .build()?;
```

The hours of `prices_for_hours` and `EnergyPrices::at_hours` use the time zone too. On the day
the clocks go back, hour 2 occurs twice, so it matches two slots. The current price doesn't
depend on the time zone. `start` and `end` are exact instants (a
[`jiff::Timestamp`](https://docs.rs/jiff)); `price.start_in(client.time_zone())` shows a start
in local time.

On systems without a time zone database (such as minimal containers without
`/usr/share/zoneinfo`), enable the `bundled-tzdb` feature.

### Controlling the clock

`current_price`, the `today` and `tomorrow` queries, and `client.now()` read the time from a
`Clock`. The default is the `SystemClock`. In tests, pass a fixed `Timestamp` or a closure:

```rust
use energyzero::EnergyZero;
use energyzero::jiff::Timestamp;

let client = EnergyZero::builder()
    .clock("2026-11-13T09:35:00Z".parse::<Timestamp>()?)
    .build()?;
```

### Errors

Every fallible method returns `energyzero::Result<T>`. The variants of `Error` fall into the
groups of the PHP package's exceptions:

| Group | PHP | Variants |
| --- | --- | --- |
| `error.is_api()` | `ApiException` | `Http` (transport failures and timeouts), `Status` (an unsuccessful status, with the API's `message`), `Decode` (a body that isn't JSON), `UnexpectedResponse` (JSON that isn't in the API's format) |
| `error.is_no_prices()` | `NoPricesException` | `NoPrices` (no day in the query has prices), `PriceNotFound` (no price covers the current moment), `NotPublished` (from `request` only: the API's 404 with error code 5) |
| `error.is_invalid_input()` | `InvalidArgumentException` | `UnsupportedInterval`, `InvalidDateRange` (an end date before the start date), `InvalidUrl`, `InvalidUserAgent`, `ZeroTimeout` |

`error.status()` returns the HTTP status, like the exceptions' `getCode()`. `Error::Time` covers
a time zone that the time zone database doesn't contain.

### Raw requests

`client.request::<T, _>(path, &query)` sends a `GET` request to any path below the base URL and
decodes the JSON into any `T: Deserialize`, such as `serde_json::Value`. It fails with
`Error::NotPublished` when the API answers that it has no prices for the date, and with
`Error::Status` for any other unsuccessful status. A path that could lead outside the base URL
(an absolute URL, or a path with `..` segments, percent-encoded `/` or `\`, or control
characters) fails with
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
use energyzero::{EnergyZero, PriceOptions};
use laravel::container::Inject;

pub async fn current_price(energyzero: Inject<EnergyZero>) -> laravel::Result<String> {
    let price = energyzero.current_price(PriceOptions::new()).await?;

    Ok(format!("€{:.4}/kWh", price.price))
}
```

| Variable | Default |
| --- | --- |
| `ENERGYZERO_BASE_URL` | `https://public.api.energyzero.nl/public/v1/` |
| `ENERGYZERO_TIMEOUT` (seconds, more than 0) | `30` |
| `ENERGYZERO_INTERVAL` (`quarter` or `hour`; gas is always daily) | `hour` |
| `ENERGYZERO_ENERGY_TYPE` (`electricity` or `gas`) | `electricity` |
| `ENERGYZERO_PRICE_TYPE` (`market`, `market_with_vat`, `all_in` or `all_in_with_vat`) | `market_with_vat` |
| `ENERGYZERO_TIMEZONE` | `Europe/Amsterdam` |
| `ENERGYZERO_USER_AGENT` | `energyzero-rs/<version> (+https://github.com/Baspa/energyzero-rs)` |

An invalid value stops the application from starting, as does a value the client rejects: an
invalid base URL, a zero timeout, a daily default interval, an invalid `User-Agent`, or an
unknown time zone. Change settings in code with `config.section_mut::<EnergyZeroConfig>()` in
`with_config`, or replace the client with `app.instance(..)` in `with_services`. Without the
feature, the crate doesn't depend on `laravel-rust` at all.

## Coming from the PHP package

| PHP (`baspa/energyzero-php-api` v3.1.0) | Rust (`energyzero`) |
| --- | --- |
| `new EnergyZero($client, $clock)` | `EnergyZero::new()?` or `EnergyZero::builder()…build()?` |
| `setDefaultInterval()`, `setDefaultEnergyType()`, `setDefaultPriceType()`, `setTimezone()` | `builder().default_interval()`, `.default_energy_type()`, `.default_price_type()`, `.time_zone()` |
| `energyPrices($start, $end, $interval, $priceType, $energyType)` | `energy_prices(PriceQuery::new(start, end).interval(..).price_type(..).energy_type(..))` |
| `gasPrices($start, $end, $interval, $priceType)` | `gas_prices(query)` |
| `getCurrentPrice($priceType, $energyType)` | `current_price(PriceOptions::new().price_type(..).energy_type(..))` |
| `getPricesForHours($date, $hours, ..)` | `prices_for_hours(PriceQuery::day(date), &hours)` |
| `getAveragePriceForPeriod()` | `average_price(query)` |
| `getLowestPriceForPeriod()`, `getHighestPriceForPeriod()` | `lowest_price(query)`, `highest_price(query)` |
| `getPricesAboveThreshold()`, `getPricesBelowThreshold()` | `prices_above(query, t)`, `prices_below(query, t)` |
| `getPeakHours()`, `getValleyHours()` | `peak_prices(query, n)`, `valley_prices(query, n)` |
| `request($uri, $params)` | `request::<T, _>(path, &params)` |

### Differences from the PHP package

The client requests and maps the API the way v3.1.0 does: the same query parameters, the same
Dutch days newest first, the same skipping of covered days, the same handling of unpublished
days, the same slots kept, and the same validation. These are the differences:

- **Types instead of arrays.** Results are `EnergyPrices` (with `average()` computed on demand)
  and `Price` values instead of `['Prices' => .., 'average' => ..]` arrays. A `Price` has an
  `end` besides its `start` (PHP's `readingDate`), and `lowest_price`/`highest_price` return the
  `Price` instead of `['price', 'datetime']`.
- **Typed input.** Queries take `jiff::civil::Date`s instead of date strings, and price types
  only take a `PriceType`: there is no `true`/`false` shorthand. Integer intervals and energy
  types are converted with `try_from`, so an unknown value fails there instead of at the call.
- **The current price** takes `PriceOptions`, which may also set an interval (PHP always uses
  the default interval). It reads the clock again after each response, so a slow response
  can't return a slot that ended meanwhile, and asks for the new day when midnight passes during
  the request. "Yesterday" is the calendar day before today, where PHP subtracts 86,400 seconds
  (which differs just after midnight following the spring clock change).
- **Slot ends** come from the response's `end`, which PHP ignores; when it's missing, the end
  follows from the interval as in PHP. A slot whose end isn't after its start is rejected as an
  unexpected response.
- **HTTP.** The default timeout is 30 seconds (PHP: 10), and a zero timeout is rejected. The
  `User-Agent` is `energyzero-rs/<version>` instead of `PHPEnergyZero/1.0`; the `Accept` header
  is the same. The base URL is set on the builder instead of through Guzzle's `base_uri`; one
  with a query or fragment is rejected, and request paths can't leave it.
- **`request`** decodes into any `T`, so it doesn't reject JSON that isn't an object (PHP
  does); the price methods still do.
- **A daily default interval** is rejected when the client is built, so a Laravel Rust
  application with `ENERGYZERO_INTERVAL=day` fails at boot; PHP accepts it and throws at each
  electricity call that relies on it.
- **Errors** are one `Error` enum, grouped like the PHP exceptions (see [Errors](#errors)), with
  Rust-style messages.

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

The mock-server tests are a port of the PHP package's v3.1.0 test suite and replay responses
captured from the live API in `tests/fixtures`.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## License

The MIT License (MIT). See [LICENSE.md](LICENSE.md).
