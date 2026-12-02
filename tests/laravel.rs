//! Tests for the Laravel Rust integration (`--features laravel`).

mod common;

use common::{json_fixture, prices_endpoint};
use energyzero::jiff::civil::date;
use energyzero::laravel::{EnergyZeroConfig, EnergyZeroServiceProvider};
use energyzero::{DEFAULT_BASE_URL, DEFAULT_TIMEOUT, EnergyType, EnergyZero, Interval, PriceQuery};
use laravel::foundation::{ApplicationBuilder, StartupError};
use laravel::testing::prelude::*;
use wiremock::MockServer;
use wiremock::matchers::{header, query_param};

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(EnergyZeroServiceProvider);
        })
}

fn create() -> Application {
    configure().create()
}

/// `GET /cheapest`: the cheapest price on 30 November 2026.
async fn cheapest(energyzero: Inject<EnergyZero>) -> laravel::Result<String> {
    let prices = energyzero
        .energy_prices(PriceQuery::day(date(2026, 11, 30)))
        .await?;
    let cheapest = prices.lowest().expect("the fixture holds prices");

    Ok(format!("{:.2}", cheapest.price))
}

#[laravel::test(app = create)]
async fn the_client_is_registered_with_the_default_config(app: Application) {
    let config = app.config().section::<EnergyZeroConfig>();
    assert_eq!(config.base_url, DEFAULT_BASE_URL);
    assert_eq!(config.interval, Interval::Hour);

    let client = app.resolve::<EnergyZero>().await;
    assert_eq!(client.base_url().as_str(), DEFAULT_BASE_URL);
    assert_eq!(client.timeout(), Some(DEFAULT_TIMEOUT));
    assert_eq!(client.default_interval(), Interval::Hour);
    assert_eq!(client.default_energy_type(), EnergyType::Electricity);
    assert!(client.default_vat());
    assert_eq!(client.time_zone().iana_name(), Some("Europe/Amsterdam"));
}

#[laravel::test(app = create)]
async fn the_client_is_a_singleton(app: Application) {
    let first = app.resolve::<EnergyZero>().await;
    let second = laravel::resolve::<EnergyZero>().await.unwrap();

    assert!(std::ptr::eq(&*first, &*second));
}

#[laravel::test]
async fn environment_variables_configure_the_client() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("interval", "3"))
        .and(query_param("usageType", "3"))
        .and(query_param("inclBtw", "false"))
        .and(header("user-agent", "my-app/1.0"))
        .respond_with(json_fixture("quarter_hourly.json"))
        .expect(1)
        .mount(&server)
        .await;

    let app = configure()
        .with_env("ENERGYZERO_BASE_URL", server.uri())
        .with_envs([
            ("ENERGYZERO_INTERVAL", "quarter"),
            ("ENERGYZERO_ENERGY_TYPE", "gas"),
            ("ENERGYZERO_VAT", "false"),
            ("ENERGYZERO_TIMEOUT", "5"),
            ("ENERGYZERO_USER_AGENT", "my-app/1.0"),
        ])
        .create();

    let client = app.resolve::<EnergyZero>().await;
    assert_eq!(client.timeout(), Some(std::time::Duration::from_secs(5)));

    let prices = client
        .energy_prices(PriceQuery::day(date(2023, 5, 1)))
        .await
        .unwrap();
    assert_eq!(prices.len(), 4);
}

#[laravel::test]
async fn handlers_can_inject_the_client() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(json_fixture("day_electricity.json"))
        .expect(1)
        .mount(&server)
        .await;

    let app = configure()
        .with_env("ENERGYZERO_BASE_URL", server.uri())
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/cheapest", cheapest);
            });
        })
        .create();

    app.get("/cheapest").await.assert_ok().assert_see("0.21");
}

#[laravel::test]
async fn applications_can_override_the_section() {
    let app = configure()
        .with_config(|config, _| {
            config.section_mut::<EnergyZeroConfig>().vat = false;
        })
        .create();

    assert!(!app.resolve::<EnergyZero>().await.default_vat());
}

#[laravel::test]
async fn applications_can_replace_the_client() {
    let app = configure()
        .with_services(|app| {
            app.instance(
                EnergyZero::builder()
                    .default_interval(Interval::Day)
                    .build()
                    .unwrap(),
            );
        })
        .create();

    assert_eq!(
        app.resolve::<EnergyZero>().await.default_interval(),
        Interval::Day
    );
}

#[laravel::test]
async fn an_invalid_variable_stops_the_application_from_starting() {
    let error = configure()
        .with_env("ENERGYZERO_INTERVAL", "fortnight")
        .try_create()
        .expect_err("the application should refuse to start");

    assert!(matches!(error, StartupError::Env(_)), "{error}");
    assert!(error.to_string().contains("ENERGYZERO_INTERVAL"), "{error}");
}

#[laravel::test]
async fn an_invalid_base_url_stops_the_application_from_booting() {
    let error = configure()
        .with_env("ENERGYZERO_BASE_URL", "not a url")
        .create()
        .boot()
        .await
        .expect_err("booting should fail");

    let message = format!("{error:#}");
    assert!(message.contains("invalid URL `not a url`"), "{message}");
}

#[laravel::test]
async fn a_zero_timeout_stops_the_application_from_booting() {
    let error = configure()
        .with_env("ENERGYZERO_TIMEOUT", "0")
        .create()
        .boot()
        .await
        .expect_err("booting should fail");

    let message = format!("{error:#}");
    assert!(
        message.contains("the timeout must be longer than zero"),
        "{message}"
    );
}

#[laravel::test]
async fn an_unknown_time_zone_stops_the_application_from_booting() {
    let error = configure()
        .with_env("ENERGYZERO_TIMEZONE", "Mars/Olympus_Mons")
        .create()
        .boot()
        .await
        .expect_err("booting should fail");

    let message = format!("{error:#}");
    assert!(message.contains("EnergyZeroServiceProvider"), "{message}");
}
