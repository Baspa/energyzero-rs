# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0-alpha.1] - 2026-12-06

First pre-release: a Rust port of the PHP package
[baspa/energyzero-php-api](https://github.com/Baspa/energyzero-php-api) v3.1.0, on EnergyZero's
public API (`https://public.api.energyzero.nl/public/v1/prices`).

### Added

- Async `EnergyZero` client on `reqwest` with rustls, configured through `EnergyZeroBuilder`:
  base URL, timeout (30 seconds by default), `User-Agent`, custom `reqwest::Client`, time zone,
  clock, and the default interval, energy type and price type. `build` rejects a zero timeout,
  a base URL with a query or fragment, which joining a path would drop, and a daily default
  interval, which would fail every electricity query, so a Laravel Rust application with such a
  setting fails at boot. A `User-Agent` that isn't a valid header value fails with
  `Error::InvalidUserAgent`. The client's and the builder's `Debug` output and `Error::InvalidUrl` replace
  any user name and password in a URL with `***`. When the credentials can't be told apart, they
  fail closed: everything up to the last `@` is hidden, or the text shows as `<invalid URL>`.
- `energy_prices` and `gas_prices`, which request every Dutch day a query touches, newest first,
  skip days an earlier response already covered, treat unpublished days as days without
  prices, and keep the slots that start inside the query's days, like the PHP package.
- `PriceQuery` for whole days (`today`, `tomorrow`, `day`, `new`) in `Europe/Amsterdam` or the
  client's time zone, with per-query interval, energy type and price type, and `PriceOptions`
  for the options alone.
- `PriceType` enum for market and all-in prices, with or without VAT (market prices with VAT by
  default); `Interval` (quarter-hour and hourly electricity, daily gas) and `EnergyType` enums
  with the PHP package's integer values. They serialize as those values (`PriceType` as its
  API key) and deserialize from anything their `FromStr` parses, names included. Combinations
  the API doesn't offer fail with `Error::UnsupportedInterval` before a request is sent.
- Typed `EnergyPrices` and `Price` results: each price has a start and an end, and covers
  [start, end). They implement `Serialize` and `Deserialize`.
- Helpers on the client and on `EnergyPrices`: current price, prices for given local hours,
  unrounded average, lowest, highest, prices above or below a threshold, peak and valley prices,
  and the price at any moment.
- `current_price` tries today's and then yesterday's Dutch day, so the current gas price works
  before 06:00. It looks the price up when the response arrives, and fetches the new day's
  prices when midnight passes while a request is underway.
- `Clock` trait with `SystemClock`, implemented for a fixed `Timestamp` and for closures, to
  control the current time, and `EnergyZero::now` to read it, for example to find the current
  slot with `EnergyPrices::price_at`.
- `request` for raw `GET` requests to any path below the base URL; paths that could lead
  outside it, including through `..` segments, percent-encoded `/` and `\`, or control
  characters, are rejected. An unsuccessful status is reported even when its body can't be read.
- `Error` enum whose variants are grouped like the PHP package's `ApiException`,
  `NoPricesException` and `InvalidArgumentException` (`is_api`, `is_no_prices`,
  `is_invalid_input`), carrying the API's error message and status.
- Optional `laravel` feature with `EnergyZeroConfig` (including `ENERGYZERO_PRICE_TYPE`) and
  `EnergyZeroServiceProvider` for Laravel Rust.
- Optional `bundled-tzdb` feature for systems without a time zone database.

[Unreleased]: https://github.com/Baspa/energyzero-rs/compare/v0.1.0-alpha.1...HEAD
[0.1.0-alpha.1]: https://github.com/Baspa/energyzero-rs/releases/tag/v0.1.0-alpha.1
