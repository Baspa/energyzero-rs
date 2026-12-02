# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0-alpha.1] - 2026-12-01

First pre-release: a Rust port of the PHP package
[baspa/energyzero-php-api](https://github.com/Baspa/energyzero-php-api).

### Added

- Async `EnergyZero` client on `reqwest` with rustls, configured through `EnergyZeroBuilder`
  (base URL, timeout, `User-Agent`, custom `reqwest::Client`, time zone, and the default
  interval, energy type and VAT setting). `build` rejects a zero timeout (so a Laravel Rust
  application with `ENERGYZERO_TIMEOUT=0` fails at boot) and a base URL with a query or
  fragment, which joining a path would drop.
- `PriceQuery` for whole days (`today`, `tomorrow`, `day`, `new`), converted from
  `Europe/Amsterdam` to the UTC range the API expects, with per-query interval, energy type and
  VAT overrides.
- `Interval` and `EnergyType` enums with the API's numeric codes, parsing from names and codes.
- Typed `EnergyPrices` and `Price` responses that serialize back to the API's JSON format. An
  unknown or malformed `intervalType` decodes as `None` instead of failing the response.
- Helpers on the client and on `EnergyPrices`: current price, prices for given local hours,
  average, lowest, highest, prices above or below a threshold, peak and valley prices.
- `EnergyPrices::price_at` and `current`: a quarter-hour or hourly price covers only its own
  slot, so moments in gaps, after the last published slot, or after `tillDate` have no price.
- `EnergyZero::current_price` looks the price up when the response arrives, and fetches the new
  day's prices once when midnight passes while the request is underway.
- `request` for raw `GET` requests to any endpoint below the base URL; paths that lead outside
  it are rejected.
- `Error` enum separating transport failures, HTTP statuses, decode errors, empty periods and
  invalid input. Quarter-hour gas queries fail with `Error::UnsupportedInterval` instead of
  sending a request that returns no prices.
- Optional `laravel` feature with `EnergyZeroConfig` and `EnergyZeroServiceProvider` for
  Laravel Rust.
- Optional `bundled-tzdb` feature for systems without a time zone database.

[Unreleased]: https://github.com/Baspa/energyzero-rs/compare/v0.1.0-alpha.1...HEAD
[0.1.0-alpha.1]: https://github.com/Baspa/energyzero-rs/releases/tag/v0.1.0-alpha.1
