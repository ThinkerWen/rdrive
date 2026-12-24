use anyhow::{Context, bail};
use rdrive_migration::preflight;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "preflight".to_string());
    if command != "preflight" {
        bail!("v0.2 仅提供只读预检：rdrive-migrate preflight --legacy-db <path>");
    }
    let mut legacy_db: Option<std::path::PathBuf> = None;
    while let Some(argument) = args.next() {
        if argument == "--legacy-db" {
            legacy_db = args.next().map(std::path::PathBuf::from);
        } else {
            bail!("未知参数：{argument}");
        }
    }
    let legacy_db = legacy_db.context("缺少 --legacy-db <path>")?;
    let report = preflight(legacy_db).context("读取旧版数据库失败")?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
