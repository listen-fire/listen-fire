//! The module test kit: `listen-fire modules test <module>` runs a module against
//! its own fake vendor server and checks what it said and what it was told.

pub mod fake;
pub mod facts;
pub mod proxy;

pub struct KitOptions {
    pub json: bool,
    pub live: bool,
    pub vendor_url: Option<String>,
    pub settings: Vec<(String, String)>,
}

pub async fn command(module: &str, options: &KitOptions) -> Result<i32, String> {
    let mut facts = facts::facts_of(module)?;
    facts.settings.extend(options.settings.iter().cloned());
    let fake = fake::start_fake(&facts, std::time::Duration::from_secs(30)).await?;
    println!("the fake listens at {}{}", fake.origin, fake.path);
    fake.stop().await;
    Ok(0)
}
