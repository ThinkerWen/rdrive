use std::{collections::BTreeMap, path::Path};

use rusqlite::{Connection, OpenFlags};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct LegacyTable {
    pub name: String,
    pub rows: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LegacyPreflight {
    pub source: String,
    pub sqlite_version: String,
    pub tables: Vec<LegacyTable>,
    pub detected_domains: Vec<String>,
    pub import_supported: bool,
    pub notes: Vec<String>,
}

pub fn preflight(path: impl AsRef<Path>) -> anyhow::Result<LegacyPreflight> {
    let path = path.as_ref();
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let sqlite_version: String =
        connection.query_row("SELECT sqlite_version()", [], |row| row.get(0))?;
    let mut statement = connection.prepare(
        "SELECT name FROM sqlite_master
         WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut tables = Vec::new();
    let mut domains = Vec::new();
    for name in names {
        if !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
        {
            continue;
        }
        let rows = connection
            .query_row(&format!("SELECT COUNT(*) FROM \"{name}\""), [], |row| {
                row.get::<_, i64>(0)
            })
            .ok();
        if (name == "drive_items" || name == "drive_shares")
            && !domains.iter().any(|domain| domain == "files")
        {
            domains.push("files".to_string());
        }
        if (name == "images" || name == "image_access_logs")
            && !domains.iter().any(|domain| domain == "gallery")
        {
            domains.push("gallery".to_string());
        }
        if (name == "snippets" || name == "snippet_folders")
            && !domains.iter().any(|domain| domain == "snippets")
        {
            domains.push("snippets".to_string());
        }
        tables.push(LegacyTable { name, rows });
    }

    let notes = vec![
        "预检只读取源数据库，不会写入或迁移任何数据。".to_string(),
        "正式导入需要停止旧服务，并同时提供旧对象目录和新的 rdrive 数据目录。".to_string(),
        "旧系统的图片、文档和网盘记录会映射到统一 nodes/blobs；导入器将生成映射报告和校验和。"
            .to_string(),
    ];
    Ok(LegacyPreflight {
        source: path.display().to_string(),
        sqlite_version,
        tables,
        detected_domains: domains,
        import_supported: false,
        notes,
    })
}

pub fn summarize_tables(report: &LegacyPreflight) -> BTreeMap<String, Option<i64>> {
    report
        .tables
        .iter()
        .map(|table| (table.name.clone(), table.rows))
        .collect()
}
