use rdrive_infra::schema;
use std::{env, path::PathBuf};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [cmd, db] if cmd == "verify" => schema::verify(&PathBuf::from(db)).await?,
        [cmd, db] if cmd == "upgrade" => schema::upgrade_file(&PathBuf::from(db)).await?,
        [cmd, db, out] if cmd == "backup" => {
            schema::backup(&PathBuf::from(db), &PathBuf::from(out)).await?
        }
        [cmd, source, out] if cmd == "restore" => {
            schema::restore(&PathBuf::from(source), &PathBuf::from(out)).await?
        }
        _ => anyhow::bail!(
            "rdrive-admin verify DB | upgrade DB | backup DB NEW_BACKUP | restore BACKUP NEW_DB"
        ),
    }
    println!("操作完成");
    Ok(())
}
