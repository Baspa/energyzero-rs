//! Tests for the Laravel Rust integration (`--features laravel`).

mod common;

use common::{fake_api, recorded, sent_query};
use energyzero::jiff::civil::date;
use energyzero::laravel::{EnergyZeroConfig, EnergyZeroServiceProvider};
use energyzero::{
    DEFAULT_BASE_URL, DEFAULT_TIMEOUT, EnergyType, EnergyZero, Interval, PriceQuery, PriceType,
};
use laravel::foundation::{ApplicationBuilder, StartupError};
use laravel::testing::prelude::*;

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

/// `GET /cheapest`: the cheapest hour on 2 December 2026.
async fn cheapest(energyzero: Inject<EnergyZero>) -> laravel::Result<String> {
    let cheapest = energyzero
        .lowest_price(PriceQuery::day(date(2026, 12, 2)))
        .await?;

    Ok(format!("{} {:.2}", cheapest.start, cheapest.price))
}

#[laravel::test(app = create)]
async fn the_client_is_registered_with_the_default_config(app: Application) {
    let config = app.config().section::<EnergyZeroConfig>();
    assert_eq!(config.base_url, DEFAULT_BASE_URL);
    assert_eq!(config.price_type, PriceType::MarketWithVat);

    let client = app.resolve::<EnergyZero>().await;
    assert_eq!(
        client.base_url().as_str(),
        "https://public.api.energyzero.nl/public/v1/"
    );
    assert_eq!(client.timeout(), Some(DEFAULT_TIMEOUT));
    assert_eq!(client.default_interval(), Interval::Hour);
    assert_eq!(client.default_energy_type(), EnergyType::Electricity);
    assert_eq!(client.default_price_type(), PriceType::MarketWithVat);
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
    let server = fake_api(vec![("02-12-2026", recorded("gas-day-02-12-2026"))]).await;

    let app = configure()
        .with_env("ENERGYZERO_BASE_URL", server.uri())
        .with_envs([
            ("ENERGYZERO_INTERVAL", "quarter"),
            ("ENERGYZERO_ENERGY_TYPE", "gas"),
            ("ENERGYZERO_PRICE_TYPE", "all_in"),
            ("ENERGYZERO_TIMEOUT", "5"),
            ("ENERGYZERO_USER_AGENT", "my-app/1.0"),
        ])
        .create();

    let client = app.resolve::<EnergyZero>().await;
    assert_eq!(client.timeout(), Some(std::time::Duration::from_secs(5)));
    assert_eq!(client.default_interval(), Interval::Quarter);

    let prices = client
        .energy_prices(PriceQuery::day(date(2026, 12, 2)))
        .await
        .unwrap();
    assert_eq!(prices.len(), 1);
    assert_eq!(prices.prices[0].price, 1.419495718304);

    // Gas is daily, whatever the default interval.
    assert_eq!(
        sent_query(&server).await,
        common::pairs(&[
            ("energyType", "ENERGY_TYPE_GAS"),
            ("date", "02-12-2026"),
            ("interval", "INTERVAL_DAY"),
        ])
    );
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests[0].headers["user-agent"], "my-app/1.0");
}

#[laravel::test]
async fn handlers_can_inject_the_client() {
    let server = fake_api(vec![(
        "02-12-2026",
        recorded("electricity-hour-02-12-2026"),
    )])
    .await;

    let app = configure()
        .with_env("ENERGYZERO_BASE_URL", server.uri())
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/cheapest", cheapest);
            });
        })
        .create();

    app.get("/cheapest")
        .await
        .assert_ok()
        .assert_see("2026-12-02T02:00:00Z 0.21");
}

#[laravel::test]
async fn applications_can_override_the_section() {
    let app = configure()
        .with_config(|config, _| {
            config.section_mut::<EnergyZeroConfig>().price_type = PriceType::AllInWithVat;
        })
        .create();

    assert_eq!(
        app.resolve::<EnergyZero>().await.default_price_type(),
        PriceType::AllInWithVat
    );
}

#[laravel::test]
async fn applications_can_replace_the_client() {
    let app = configure()
        .with_services(|app| {
            app.instance(
                EnergyZero::builder()
                    .default_interval(Interval::Quarter)
                    .build()
                    .unwrap(),
            );
        })
        .create();

    assert_eq!(
        app.resolve::<EnergyZero>().await.default_interval(),
        Interval::Quarter
    );
}

#[laravel::test]
async fn an_invalid_variable_stops_the_application_from_starting() {
    for (variable, value) in [
        ("ENERGYZERO_INTERVAL", "week"),
        ("ENERGYZERO_PRICE_TYPE", "retail"),
    ] {
        let error = configure()
            .with_env(variable, value)
            .try_create()
            .expect_err("the application should refuse to start");

        assert!(matches!(error, StartupError::Env(_)), "{error}");
        assert!(error.to_string().contains(variable), "{error}");
    }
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
async fn a_daily_default_interval_stops_the_application_from_booting() {
    for value in ["day", "5"] {
        let error = configure()
            .with_env("ENERGYZERO_INTERVAL", value)
            .create()
            .boot()
            .await
            .expect_err("booting should fail");

        let message = format!("{error:#}");
        assert!(
            message.contains("electricity prices aren't available per day"),
            "{value}: {message}"
        );
    }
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
