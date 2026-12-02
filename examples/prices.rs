//! Prints today's quarter-hour electricity prices in Amsterdam time, with the cheapest and most
//! expensive quarter and the current price.
//!
//! ```shell
//! cargo run --example prices
//! ```

use energyzero::{EnergyZero, Interval, PriceOptions, PriceQuery, PriceType};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = EnergyZero::new()?;
    let query = PriceQuery::today()
        .interval(Interval::Quarter)
        .price_type(PriceType::AllInWithVat);
    let prices = client.energy_prices(query).await?;
    let time_zone = client.time_zone();

    for price in &prices {
        let time = price.start_in(time_zone);
        println!("{} €{:.4}/kWh", time.strftime("%H:%M"), price.price);
    }

    if let (Some(lowest), Some(highest)) = (prices.lowest(), prices.highest()) {
        println!(
            "\nCheapest at {}, most expensive at {}.",
            lowest.start_in(time_zone).strftime("%H:%M"),
            highest.start_in(time_zone).strftime("%H:%M"),
        );
    }

    if let Some(average) = prices.average() {
        println!("Average: €{average:.4}/kWh");
    }

    let current = client
        .current_price(PriceOptions::new().price_type(PriceType::AllInWithVat))
        .await?;
    println!("Right now: €{:.4}/kWh", current.price);

    Ok(())
}
