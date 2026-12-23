//! Whether this machine (a phone, say) reaches Discord as Chrome would, with
//! no account: the connection's fingerprint as a fingerprinting service sees
//! it, the web app, and the gateway's WebSocket. Run it on two platforms:
//! the lines must be the same.

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[tokio::main]
async fn main() -> Result<()> {
    let client = kc_http::browser::client_builder().build()?;
    let seen = client.get("https://tls.peet.ws/api/all").send().await?.text().await?;
    let seen: serde_json::Value = serde_json::from_str(&seen)?;
    // Not the whole answer: it holds the machine's address. JA3 is left
    // out as Chrome shuffles its extensions, so it differs every time.
    println!("ja4        {}", seen["tls"]["ja4"]);
    println!("peetprint  {}", seen["tls"]["peetprint_hash"]);
    println!("http2      {}", seen["http2"]["akamai_fingerprint"]);
    println!("user agent {}", seen["user_agent"]);

    let app = client.get("https://discord.com/app").send().await?;
    let status = app.status();
    let build = kc_core::super_properties::parse_build_number(&app.text().await?);
    println!("web app    {status}, build number found: {}", build.is_some());

    let gateway = "wss://gateway.discord.gg/?encoding=json&v=9&compress=zlib-stream";
    match kc_http::browser::websocket(gateway).await {
        Ok(_) => println!("gateway    connected"),
        Err(error) => println!("gateway    failed: {error}"),
    }
    Ok(())
}
