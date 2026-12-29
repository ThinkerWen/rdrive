use rdrive_infra::{
    restore_bundle, restore_remote_bundle, schema, verify_bundle, verify_remote_bundle,
};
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
        [cmd, bundle] if cmd == "verify-bundle" => {
            let report = verify_bundle(&PathBuf::from(bundle)).await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        [cmd, bundle, out] if cmd == "restore-bundle" => {
            let report = restore_bundle(&PathBuf::from(bundle), &PathBuf::from(out)).await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        [cmd, database, id] if cmd == "verify-remote-bundle" => {
            let report =
                verify_remote_bundle(&PathBuf::from(database), &id.to_string_lossy()).await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        [cmd, database, id, out] if cmd == "restore-remote-bundle" => {
            let report = restore_remote_bundle(
                &PathBuf::from(database),
                &id.to_string_lossy(),
                &PathBuf::from(out),
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        _ => anyhow::bail!(
            "rdrive-admin verify DB | upgrade DB | backup DB NEW_BACKUP | restore BACKUP NEW_DB | verify-bundle BUNDLE | restore-bundle BUNDLE NEW_DATA_DIR | verify-remote-bundle DB BACKUP_ID | restore-remote-bundle DB BACKUP_ID NEW_DATA_DIR"
        ),
    }
    println!("操作完成");
    Ok(())
}
