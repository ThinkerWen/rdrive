use super::{SqliteStore, database_error, row_to_media};
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rdrive_application::TimelineBucket;
use rdrive_domain::{AppError, MediaAsset, MediaSearchFilter};
use sha2::Digest;
use sqlx::{QueryBuilder, Row, Sqlite};

const MEDIA_SELECT_COLUMNS: &str = "COALESCE(m.capture_time,m.created_at) AS page_time,m.id, m.owner_id, n.id AS primary_file_id, m.asset_kind, m.capture_time,
                    m.created_at, n.name, n.size_bytes, n.mime_type,
                    m.subtype,
                    CASE WHEN m.motion_file_id IS NOT NULL THEN (
                        SELECT mn.id FROM ordinary_nodes mn
                        WHERE mn.file_id = m.motion_file_id AND mn.owner_id = m.owner_id
                          AND mn.in_trash = 0 AND mn.kind = 'file'
                        ORDER BY mn.created_at, mn.id
                        LIMIT 1
                    ) END AS motion_node_id,
                    m.width, m.height, m.motion_duration_ms,
                    m.processing_status, m.processing_error,
                    CASE
                        WHEN m.processing_status IN ('pending', 'processing') THEN 'pending'
                        ELSE COALESCE(md.status, CASE m.processing_status
                            WHEN 'failed' THEN 'failed'
                            ELSE 'unsupported'
                        END)
                    END AS metadata_status,
                    md.metadata_json AS metadata_json,
                    COALESCE((
                        SELECT GROUP_CONCAT(d.profile)
                        FROM media_derivatives d
                        WHERE d.asset_id = m.id AND d.status = 'ready'
                          AND (
                              d.profile NOT IN ('motion_preview', 'motion_poster')
                              OR m.motion_source = 'embedded'
                              OR EXISTS (
                                  SELECT 1 FROM ordinary_nodes mn
                                  WHERE mn.file_id = m.motion_file_id AND mn.in_trash = 0
                              )
                          )
                    ), '') AS available_profiles,
                    m.favorite, m.archived, m.capture_time_manual";

fn push_visible_media<'a>(
    query: &mut QueryBuilder<'a, Sqlite>,
    owner_id: &'a str,
    archived_only: bool,
) {
    query
        .push(
            " FROM media_assets m
          CROSS JOIN files f ON f.id = m.file_id AND f.space = 'default'
          CROSS JOIN nodes n ON n.id = (
              SELECT n2.id FROM ordinary_nodes n2
              WHERE n2.file_id = m.file_id AND n2.owner_id = m.owner_id
                AND n2.space = 'default' AND n2.in_trash = 0 AND n2.kind = 'file'
              ORDER BY n2.created_at, n2.id
              LIMIT 1
          )
          LEFT JOIN media_metadata md ON md.asset_id = m.id
          WHERE m.owner_id = ",
        )
        .push_bind(owner_id)
        .push(
            " AND NOT EXISTS (
              SELECT 1 FROM media_assets live
              WHERE live.owner_id = m.owner_id
                AND live.motion_file_id = m.file_id
                AND live.subtype IN ('live_photo', 'motion_photo')
          )",
        )
        .push(if archived_only {
            " AND m.archived = 1"
        } else {
            " AND m.archived = 0"
        });
}

impl SqliteStore {
    pub(super) async fn query_media(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
        after: Option<&str>,
        offset: i64,
        limit: i64,
    ) -> Result<(Vec<MediaAsset>, Option<String>), AppError> {
        let mut query = QueryBuilder::<Sqlite>::new("SELECT ");
        query.push(MEDIA_SELECT_COLUMNS);
        push_visible_media(&mut query, owner_id, filter.archived_only);
        if filter.favorite_only {
            query.push(" AND m.favorite = 1");
        }
        if let Some(kind) = filter
            .asset_kind
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            query.push(" AND m.asset_kind = ").push_bind(kind);
        }
        if let Some(search) = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            let pattern = format!("%{}%", search.to_lowercase());
            query
                .push(
                    " AND (EXISTS ( \
                        SELECT 1 FROM ordinary_nodes sn \
                        WHERE sn.file_id = m.file_id AND sn.owner_id = m.owner_id \
                          AND sn.space = 'default' AND sn.in_trash = 0 AND sn.kind = 'file' \
                          AND NOT EXISTS ( \
                              SELECT 1 FROM image_publications sp WHERE sp.node_id = sn.id \
                          ) \
                          AND LOWER(sn.name) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(") ")
                .push(
                    " OR (md.status = 'ready' AND ( \
                       LOWER(COALESCE(json_extract(md.metadata_json, '$.creator'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.make'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.model'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.lens_model'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.artist'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.album'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.title'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.description'), '')) LIKE ",
                )
                .push_bind(pattern)
                .push(")))");
        }
        if let Some(from) = filter.from {
            query
                .push(" AND COALESCE(m.capture_time, m.created_at) >= ")
                .push_bind(from.to_rfc3339());
        }
        if let Some(to) = filter.to {
            if to.timestamp_subsec_nanos() == 999_999_999
                && let Some(end) = to.checked_add_signed(chrono::Duration::nanoseconds(1))
            {
                query
                    .push(" AND COALESCE(m.capture_time, m.created_at) < ")
                    .push_bind(end.to_rfc3339());
            } else {
                query
                    .push(" AND COALESCE(m.capture_time, m.created_at) <= ")
                    .push_bind(to.to_rfc3339());
            }
        }
        if filter.has_location {
            query.push(
                " AND md.status = 'ready' \
                  AND json_extract(md.metadata_json, '$.latitude') IS NOT NULL \
                  AND json_extract(md.metadata_json, '$.longitude') IS NOT NULL \
                  AND NOT (COALESCE(json_extract(md.metadata_json, '$.latitude'), 0) = 0 \
                    AND COALESCE(json_extract(md.metadata_json, '$.longitude'), 0) = 0)",
            );
        }
        let scope = hex::encode(sha2::Sha256::digest(format!("{owner_id:?}/{filter:?}")));
        if let Some(raw) = after {
            let invalid = || AppError::BadRequest("媒体游标无效".into());
            let bytes = raw
                .strip_prefix("v1.")
                .and_then(|v| hex::decode(v).ok())
                .ok_or_else(invalid)?;
            let (key, time, id): (String, String, String) =
                serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            if scope != key {
                return Err(invalid());
            }
            query
                .push(" AND (COALESCE(m.capture_time,m.created_at),m.id)<(")
                .push_bind(time)
                .push(",")
                .push_bind(id)
                .push(")");
        }
        query
            .push(
                " ORDER BY COALESCE(m.capture_time, m.created_at) DESC, m.id DESC
             LIMIT ",
            )
            .push_bind(limit)
            .push(" OFFSET ")
            .push_bind(offset);
        let rows = query
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?;
        let cursor = if limit > 1 && rows.len() == limit as usize {
            let row = &rows[rows.len() - 2];
            let value = serde_json::json!([
                scope,
                row.get::<String, _>("page_time"),
                row.get::<String, _>("id")
            ]);
            Some(format!("v1.{}", hex::encode(value.to_string())))
        } else {
            None
        };
        let items = rows
            .iter()
            .map(row_to_media)
            .collect::<Result<_, _>>()
            .map_err(database_error)?;
        Ok((items, cursor))
    }

    pub(super) async fn media_by_ids(
        &self,
        owner_id: &str,
        ids: &[String],
    ) -> Result<HashMap<String, MediaAsset>, AppError> {
        let mut assets = HashMap::with_capacity(ids.len());
        for ids in ids.chunks(900) {
            let mut query = QueryBuilder::<Sqlite>::new("SELECT ");
            query.push(MEDIA_SELECT_COLUMNS);
            push_visible_media(&mut query, owner_id, false);
            query.push(" AND m.id IN (");
            let mut separated = query.separated(", ");
            for id in ids {
                separated.push_bind(id);
            }
            separated.push_unseparated(")");
            let rows = query
                .build()
                .fetch_all(&self.pool)
                .await
                .map_err(database_error)?;

            for row in &rows {
                let asset = row_to_media(row).map_err(database_error)?;
                assets.insert(asset.id.clone(), asset);
            }
        }
        Ok(assets)
    }

    pub(super) async fn media_map_buckets(
        &self,
        owner_id: &str,
        cell: f64,
        bbox: Option<(f64, f64, f64, f64)>,
    ) -> Result<Vec<rdrive_application::MediaMapBucket>, AppError> {
        let mut query = QueryBuilder::<Sqlite>::new(
            "WITH points AS MATERIALIZED (SELECT m.id, COALESCE(m.capture_time, m.created_at) AS taken,
                    CAST(json_extract(md.metadata_json, '$.latitude') AS REAL) AS latitude,
                    CAST(json_extract(md.metadata_json, '$.longitude') AS REAL) AS longitude",
        );
        query
            .push(
                " FROM media_assets m
              JOIN media_metadata md ON md.asset_id = m.id
              WHERE m.owner_id = ",
            )
            .push_bind(owner_id);
        query.push(" AND m.archived = 0
              AND EXISTS (SELECT 1 FROM files f WHERE f.id = m.file_id AND f.space = 'default')
              AND EXISTS (SELECT 1 FROM ordinary_nodes n WHERE n.file_id = m.file_id
                  AND n.owner_id = m.owner_id AND n.space = 'default' AND n.in_trash = 0 AND n.kind = 'file')
              AND NOT EXISTS (SELECT 1 FROM media_assets live WHERE live.owner_id = m.owner_id
                  AND live.motion_file_id = m.file_id AND live.subtype IN ('live_photo', 'motion_photo'))");
        query.push(
            " AND md.status = 'ready' \
              AND json_type(md.metadata_json, '$.latitude') IN ('integer', 'real') \
              AND json_type(md.metadata_json, '$.longitude') IN ('integer', 'real') \
              AND CAST(json_extract(md.metadata_json, '$.latitude') AS REAL) BETWEEN -90.0 AND 90.0 \
              AND CAST(json_extract(md.metadata_json, '$.longitude') AS REAL) BETWEEN -180.0 AND 180.0 \
              AND NOT (CAST(json_extract(md.metadata_json, '$.latitude') AS REAL) = 0 \
                AND CAST(json_extract(md.metadata_json, '$.longitude') AS REAL) = 0)",
        );
        if let Some((min_lon, min_lat, max_lon, max_lat)) = bbox {
            query
                .push(" AND CAST(json_extract(md.metadata_json, '$.longitude') AS REAL) BETWEEN ")
                .push_bind(min_lon)
                .push(" AND ")
                .push_bind(max_lon)
                .push(" AND CAST(json_extract(md.metadata_json, '$.latitude') AS REAL) BETWEEN ")
                .push_bind(min_lat)
                .push(" AND ")
                .push_bind(max_lat);
        }
        query
            .push(
                "), grid AS (
                SELECT *, CAST((latitude + 90.0) / ",
            )
            .push_bind(cell)
            .push(" AS INTEGER) AS lat_cell, CAST((longitude + 180.0) / ")
            .push_bind(cell)
            .push(
                " AS INTEGER) AS lon_cell FROM points
            ), ranked AS (
                SELECT *, ROW_NUMBER() OVER (
                    PARTITION BY lat_cell, lon_cell
                    ORDER BY taken DESC, id DESC
                ) AS ranking FROM grid
            )
            SELECT lat_cell, lon_cell, COUNT(*) AS total,
                   AVG(latitude) AS latitude, AVG(longitude) AS longitude,
                   MIN(latitude) AS min_latitude, MAX(latitude) AS max_latitude,
                   MIN(longitude) AS min_longitude, MAX(longitude) AS max_longitude,
                   MAX(CASE WHEN ranking = 1 THEN id END) AS cover_id
            FROM ranked GROUP BY lat_cell, lon_cell",
            );
        query
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?
            .iter()
            .map(|row| {
                Ok(rdrive_application::MediaMapBucket {
                    row: row.try_get("lat_cell")?,
                    col: row.try_get("lon_cell")?,
                    count: row.try_get::<i64, _>("total")? as usize,
                    latitude: row.try_get("latitude")?,
                    longitude: row.try_get("longitude")?,
                    min_latitude: row.try_get("min_latitude")?,
                    max_latitude: row.try_get("max_latitude")?,
                    min_longitude: row.try_get("min_longitude")?,
                    max_longitude: row.try_get("max_longitude")?,
                    cover_id: row.try_get("cover_id")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()
            .map_err(database_error)
    }

    pub(super) async fn timeline_buckets(
        &self,
        owner_id: &str,
        kind: &str,
        timezone: &str,
        month: Option<&str>,
    ) -> Result<Vec<TimelineBucket>, AppError> {
        use futures_util::TryStreamExt;
        use jiff::{Timestamp, civil::Date, tz::TimeZone};

        let zone =
            TimeZone::get(timezone).map_err(|_| AppError::BadRequest("无效的时区".into()))?;
        let boundary = |date: Date| -> Result<DateTime<Utc>, AppError> {
            let instant = date
                .to_zoned_datetime(zone.clone())
                .map_err(|_| AppError::BadRequest("日期超出范围".into()))?;
            DateTime::from_timestamp(instant.timestamp().as_second(), 0)
                .ok_or_else(|| AppError::BadRequest("日期超出范围".into()))
        };
        let mut query =
            QueryBuilder::<Sqlite>::new("SELECT COALESCE(m.capture_time, m.created_at)");
        push_visible_media(&mut query, owner_id, false);
        query.push(" AND m.asset_kind=").push_bind(kind);
        if let Some(raw) = month {
            let invalid = || AppError::BadRequest("月份格式应为 YYYY-MM".into());
            let start = format!("{raw}-01").parse::<Date>().map_err(|_| invalid())?;
            if raw.len() != 7 || start.day() != 1 {
                return Err(invalid());
            }
            let end = start.last_of_month().tomorrow().map_err(|_| invalid())?;
            query
                .push(" AND COALESCE(m.capture_time,m.created_at) >= ")
                .push_bind(boundary(start)?.to_rfc3339())
                .push(" AND COALESCE(m.capture_time,m.created_at) < ")
                .push_bind(boundary(end)?.to_rfc3339());
        }
        let mut counts = std::collections::BTreeMap::new();
        let mut times = query
            .build_query_scalar::<DateTime<Utc>>()
            .fetch(&self.pool);
        while let Some(time) = times.try_next().await.map_err(database_error)? {
            let timestamp = Timestamp::from_second(time.timestamp())
                .map_err(|_| AppError::Internal("媒体时间超出范围".into()))?;
            let date = zone.to_datetime(timestamp).date();
            let key = if month.is_some() {
                date
            } else {
                date.first_of_month()
            };
            *counts.entry(key).or_insert(0_i64) += 1;
        }
        counts
            .into_iter()
            .rev()
            .map(|(date, count)| {
                let (period, last) = if month.is_some() {
                    (date.to_string(), date)
                } else {
                    (
                        format!("{:04}-{:02}", date.year(), date.month()),
                        date.last_of_month(),
                    )
                };
                let next = last
                    .tomorrow()
                    .map_err(|_| AppError::BadRequest("日期超出范围".into()))?;
                Ok(TimelineBucket {
                    period,
                    count,
                    from: boundary(date)?,
                    to: boundary(next)? - chrono::Duration::nanoseconds(1),
                })
            })
            .collect()
    }
}
