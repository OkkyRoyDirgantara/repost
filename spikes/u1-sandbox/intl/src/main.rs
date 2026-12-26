//! intl-check <cases.js> [out.json]: evaluates the cases with ferrijs-intl.
use rquickjs::{CatchResultExt, Context, Runtime};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let code = std::fs::read_to_string(args.next().ok_or("no file")?)?;
    let rt = Runtime::new()?;
    let cx = Context::full(&rt)?;
    let text = cx.with(|ctx| -> Result<String, String> {
        let start = Instant::now();
        let options = ferrijs_intl::IntlOptions { default_locale: Some("en-US".into()), default_time_zone: Some("Asia/Jakarta".into()) };
        ferrijs_intl::install(&ctx, &options).catch(&ctx).map_err(|e| e.to_string())?;
        eprintln!("install: {} us", start.elapsed().as_micros());
        let start = Instant::now();
        let r = ctx.eval::<String, _>("new Date(0).toLocaleString('id-ID')").catch(&ctx).map_err(|e| e.to_string())?;
        eprintln!("first use: {} us ({r})", start.elapsed().as_micros());
        ctx.eval::<String, _>(code).catch(&ctx).map_err(|e| e.to_string())
    })?;
    match args.next() {
        Some(p) => std::fs::write(p, text)?,
        None => println!("{text}"),
    }
    Ok(())
}
