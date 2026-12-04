//! Integration with [Laravel Rust](https://laravel.com/rust), behind the `laravel` feature.
//!
//! [`EnergyZeroServiceProvider`] reads an [`EnergyZeroConfig`] section from the environment and
//! registers an [`EnergyZero`] client as a singleton, so handlers, commands, jobs and listeners
//! can take an `Inject<EnergyZero>`. Register the provider in your application's `src/app.rs`:
//!
//! ```no_run
//! use laravel::Application;
//!
//! # fn configure() -> laravel::foundation::ApplicationBuilder {
//! Application::configure()
//!     .with_providers(|providers| {
//!         providers.add(energyzero::laravel::EnergyZeroServiceProvider);
//!     })
//! # }
//! ```
//!
//! Then inject the client wherever you need prices:
//!
//! ```no_run
//! use energyzero::{EnergyZero, PriceOptions};
//! use laravel::container::Inject;
//!
//! pub async fn current_price(energyzero: Inject<EnergyZero>) -> laravel::Result<String> {
//!     let price = energyzero.current_price(PriceOptions::new()).await?;
//!
//!     Ok(format!("€{:.4}/kWh", price.price))
//! }
//! ```
//!
//! # Configuration
//!
//! Every setting is optional:
//!
//! | Variable | Setting | Default |
//! | --- | --- | --- |
//! | `ENERGYZERO_BASE_URL` | The API's base URL | `https://public.api.energyzero.nl/public/v1/` |
//! | `ENERGYZERO_TIMEOUT` | The request timeout, in whole seconds (more than zero) | `30` |
//! | `ENERGYZERO_INTERVAL` | The default electricity [`Interval`]: `quarter` or `hour` (or the code 3 or 4); gas is always daily, and `day` stops the application from booting | `hour` |
//! | `ENERGYZERO_ENERGY_TYPE` | The default [`EnergyType`]: `electricity` or `gas` (or the code 1 or 3) | `electricity` |
//! | `ENERGYZERO_PRICE_TYPE` | The default [`PriceType`]: `market`, `market_with_vat`, `all_in` or `all_in_with_vat` (or the API keys `base`, `base_with_vat`) | `market_with_vat` |
//! | `ENERGYZERO_TIMEZONE` | The IANA time zone in which query days and hours are interpreted | `Europe/Amsterdam` |
//! | `ENERGYZERO_USER_AGENT` | The `User-Agent` header | [`DEFAULT_USER_AGENT`](crate::DEFAULT_USER_AGENT) |
//!
//! An invalid value, such as `ENERGYZERO_INTERVAL=fortnight`, stops the application from
//! starting, and so does a value the client rejects when it's built: an invalid base URL, a
//! zero timeout, a daily default interval, an invalid `User-Agent`, or an unknown time zone.
//! Applications can change the section in code with `with_config`, or replace the client in
//! `with_services`:
//!
//! ```no_run
//! use energyzero::Interval;
//! use energyzero::laravel::{EnergyZeroConfig, EnergyZeroServiceProvider};
//! use laravel::Application;
//!
//! # fn configure() -> laravel::foundation::ApplicationBuilder {
//! Application::configure()
//!     .with_providers(|providers| {
//!         providers.add(EnergyZeroServiceProvider);
//!     })
//!     .with_config(|config, _env| {
//!         config.section_mut::<EnergyZeroConfig>().interval = Interval::Quarter;
//!     })
//! # }
//! ```

use std::time::Duration;

use jiff::tz::TimeZone;
use laravel::config::{Config, Env, Section};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::client::{EnergyZero, EnergyZeroBuilder};
use crate::error::Result;
use crate::types::{EnergyType, Interval, PriceType};

/// The client's settings, read from `ENERGYZERO_*` environment variables.
///
/// [`EnergyZeroServiceProvider`] reads this section, so applications don't register it
/// themselves. The [module documentation](self) lists the variables.
#[derive(Debug, Clone, Section)]
pub struct EnergyZeroConfig {
    /// The API's base URL.
    #[env(
        "ENERGYZERO_BASE_URL",
        default = "https://public.api.energyzero.nl/public/v1/"
    )]
    pub base_url: String,

    /// How long a request may take before it fails.
    #[env("ENERGYZERO_TIMEOUT", seconds, default = 30)]
    pub timeout: Duration,

    /// The electricity interval used when a query doesn't set one. Gas is always daily.
    #[env("ENERGYZERO_INTERVAL", default = Interval::Hour)]
    pub interval: Interval,

    /// The energy type used when a query doesn't set one.
    #[env("ENERGYZERO_ENERGY_TYPE", default = EnergyType::Electricity)]
    pub energy_type: EnergyType,

    /// The price type used when a query doesn't set one.
    #[env("ENERGYZERO_PRICE_TYPE", default = PriceType::MarketWithVat)]
    pub price_type: PriceType,

    /// The IANA time zone in which query days and hours are interpreted.
    #[env("ENERGYZERO_TIMEZONE", default = "Europe/Amsterdam")]
    pub time_zone: String,

    /// The `User-Agent` header, or `None` for the crate's default.
    #[env("ENERGYZERO_USER_AGENT")]
    pub user_agent: Option<String>,
}

impl EnergyZeroConfig {
    /// A client builder with these settings, to adjust further before building.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Time`](crate::Error::Time) when the time zone database doesn't
    /// contain [`time_zone`](Self::time_zone).
    pub fn builder(&self) -> Result<EnergyZeroBuilder> {
        let mut builder = EnergyZero::builder()
            .base_url(self.base_url.as_str())
            .timeout(self.timeout)
            .time_zone(TimeZone::get(&self.time_zone)?)
            .default_interval(self.interval)
            .default_energy_type(self.energy_type)
            .default_price_type(self.price_type);

        if let Some(user_agent) = &self.user_agent {
            builder = builder.user_agent(user_agent.as_str());
        }

        Ok(builder)
    }

    /// A client with these settings.
    ///
    /// # Errors
    ///
    /// Fails like [`builder`](Self::builder) and [`EnergyZeroBuilder::build`].
    pub fn client(&self) -> Result<EnergyZero> {
        self.builder()?.build()
    }
}

/// Registers [`EnergyZeroConfig`] and an [`EnergyZero`] singleton in a Laravel Rust application.
///
/// * `config` discovers [`EnergyZeroConfig`] from the environment.
/// * `register` registers the client as a singleton built from the final configuration, so
///   handlers can take an `Inject<EnergyZero>`. An application may replace it in
///   `with_services`.
/// * `boot` builds the client once, so an invalid base URL or time zone stops the application at
///   startup instead of failing the first request. Building the client sends no requests.
#[derive(Debug, Clone, Copy, Default)]
pub struct EnergyZeroServiceProvider;

impl ServiceProvider for EnergyZeroServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.singleton(async |app| {
            let client = app.config().section::<EnergyZeroConfig>().client()?;

            Ok(client)
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.resolve::<EnergyZero>().await?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{DEFAULT_BASE_URL, DEFAULT_TIME_ZONE, DEFAULT_TIMEOUT};

    #[test]
    fn the_section_defaults_match_the_client_defaults() {
        let config = EnergyZeroConfig::default();

        assert_eq!(config.base_url, DEFAULT_BASE_URL);
        assert_eq!(config.timeout, DEFAULT_TIMEOUT);
        assert_eq!(config.interval, Interval::Hour);
        assert_eq!(config.energy_type, EnergyType::Electricity);
        assert_eq!(config.price_type, PriceType::MarketWithVat);
        assert_eq!(config.time_zone, DEFAULT_TIME_ZONE);
        assert_eq!(config.user_agent, None);
    }

    #[test]
    fn the_section_reads_the_environment() {
        let env = Env::from_iter([
            ("ENERGYZERO_BASE_URL", "http://localhost:8080/v1"),
            ("ENERGYZERO_TIMEOUT", "5"),
            ("ENERGYZERO_INTERVAL", "quarter"),
            ("ENERGYZERO_ENERGY_TYPE", "3"),
            ("ENERGYZERO_PRICE_TYPE", "all_in_with_vat"),
            ("ENERGYZERO_TIMEZONE", "UTC"),
            ("ENERGYZERO_USER_AGENT", "my-app/1.0"),
        ]);

        let config = EnergyZeroConfig::from_env(&env);
        env.validate().unwrap();

        assert_eq!(config.base_url, "http://localhost:8080/v1");
        assert_eq!(config.timeout, Duration::from_secs(5));
        assert_eq!(config.interval, Interval::Quarter);
        assert_eq!(config.energy_type, EnergyType::Gas);
        assert_eq!(config.price_type, PriceType::AllInWithVat);
        assert_eq!(config.time_zone, "UTC");
        assert_eq!(config.user_agent.as_deref(), Some("my-app/1.0"));

        let client = config.client().unwrap();
        assert_eq!(client.base_url().as_str(), "http://localhost:8080/v1/");
        assert_eq!(client.timeout(), Some(Duration::from_secs(5)));
        assert_eq!(client.default_interval(), Interval::Quarter);
        assert_eq!(client.default_energy_type(), EnergyType::Gas);
        assert_eq!(client.default_price_type(), PriceType::AllInWithVat);
        assert_eq!(client.time_zone().iana_name(), Some("UTC"));
    }

    #[test]
    fn invalid_values_are_recorded() {
        let env = Env::from_iter([
            ("ENERGYZERO_INTERVAL", "week"),
            ("ENERGYZERO_PRICE_TYPE", "true"),
        ]);

        let config = EnergyZeroConfig::from_env(&env);

        assert_eq!(config.interval, Interval::Hour);
        assert_eq!(config.price_type, PriceType::MarketWithVat);
        let error = env.validate().unwrap_err().to_string();
        assert!(error.contains("ENERGYZERO_INTERVAL"), "{error}");
        assert!(error.contains("ENERGYZERO_PRICE_TYPE"), "{error}");
    }

    #[test]
    fn an_unknown_time_zone_fails_to_build() {
        let config = EnergyZeroConfig {
            time_zone: "Mars/Olympus_Mons".to_owned(),
            ..EnergyZeroConfig::default()
        };

        assert!(matches!(config.client(), Err(crate::Error::Time(_))));
    }
}
