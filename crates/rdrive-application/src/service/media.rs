use super::*;

impl DriveService {
    pub async fn update_media(
        &self,
        owner_id: &str,
        asset_id: &str,
        input: MediaUpdateInput,
    ) -> Result<(), AppError> {
        if input.capture_time.is_some() && input.reset_capture_time {
            return Err(AppError::BadRequest(
                "不能同时修正并重置拍摄时间".to_string(),
            ));
        }
        let now = self.clock.now();
        if let Some(favorite) = input.favorite {
            self.store
                .set_media_favorite(owner_id, asset_id, favorite, now)
                .await?;
        }
        if let Some(archived) = input.archived {
            self.store
                .set_media_archived(owner_id, asset_id, archived, now)
                .await?;
        }
        if let Some(raw) = input.capture_time.as_deref() {
            let capture_time = DateTime::parse_from_rfc3339(raw.trim())
                .map_err(|_| AppError::BadRequest("拍摄时间格式无效".to_string()))?
                .with_timezone(&Utc);
            self.store
                .set_media_capture_time(owner_id, asset_id, Some(capture_time), true, now)
                .await?;
        } else if input.reset_capture_time {
            self.store
                .set_media_capture_time(owner_id, asset_id, None, false, now)
                .await?;
        }
        Ok(())
    }

    pub async fn list_media(
        &self,
        owner_id: &str,
        asset_kind: Option<&str>,
    ) -> Result<Vec<MediaAsset>, AppError> {
        let filter = MediaSearchFilter {
            asset_kind: asset_kind
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned),
            ..Default::default()
        };
        self.store.list_media(owner_id, &filter).await
    }

    pub async fn media_timeline(
        &self,
        owner_id: &str,
        kind: &str,
        timezone: &str,
        month: Option<&str>,
    ) -> Result<Vec<crate::TimelineBucket>, AppError> {
        if !matches!(kind, "photo" | "video" | "music") {
            return Err(AppError::BadRequest("无效的媒体类型".into()));
        }
        self.store
            .media_timeline(owner_id, kind, timezone, month)
            .await
    }

    pub async fn list_media_page(
        &self,
        owner_id: &str,
        asset_kind: Option<&str>,
        offset: i64,
        limit: i64,
    ) -> Result<MediaPage, AppError> {
        let filter = MediaSearchFilter {
            asset_kind: asset_kind
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned),
            ..Default::default()
        };
        self.search_media_page(owner_id, &filter, offset, limit)
            .await
    }

    pub async fn search_media_page(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
        offset: i64,
        limit: i64,
    ) -> Result<MediaPage, AppError> {
        self.media_cursor_page(owner_id, filter, offset, None, limit, false)
            .await
    }

    pub async fn media_cursor_page(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
        offset: i64,
        after: Option<&str>,
        limit: i64,
        keyset: bool,
    ) -> Result<MediaPage, AppError> {
        let offset = offset.max(0);
        let limit = limit.clamp(1, 200);
        let (items, has_more, cursor) = self
            .store
            .list_media_page(owner_id, filter, offset, after, limit)
            .await?;
        let next_cursor = if keyset {
            if has_more { cursor } else { None }
        } else {
            has_more.then(|| (offset + items.len() as i64).to_string())
        };
        Ok(MediaPage {
            items,
            next_cursor,
            has_more,
        })
    }

    pub async fn media_map_clusters(
        &self,
        owner_id: &str,
        zoom: u8,
        bbox: Option<(f64, f64, f64, f64)>,
    ) -> Result<Vec<MediaMapCluster>, AppError> {
        let points = self.store.media_map_points(owner_id, bbox).await?;
        let zoom = zoom.clamp(0, 20);
        let cell = 360.0 / 2f64.powi(i32::from(zoom) + 2);
        struct GeoBucket {
            count: usize,
            sum_latitude: f64,
            sum_longitude: f64,
            min_latitude: f64,
            max_latitude: f64,
            min_longitude: f64,
            max_longitude: f64,
            cover_id: String,
            cover_time: DateTime<Utc>,
        }
        let mut buckets: HashMap<(i64, i64), GeoBucket> = HashMap::new();
        for point in points {
            let (latitude, longitude) = (point.latitude, point.longitude);
            if !latitude.is_finite()
                || !longitude.is_finite()
                || latitude.abs() > 90.0
                || longitude.abs() > 180.0
                || (latitude == 0.0 && longitude == 0.0)
            {
                continue;
            }
            let key = (
                ((latitude + 90.0) / cell).floor() as i64,
                ((longitude + 180.0) / cell).floor() as i64,
            );
            match buckets.entry(key) {
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(GeoBucket {
                        count: 1,
                        sum_latitude: latitude,
                        sum_longitude: longitude,
                        min_latitude: latitude,
                        max_latitude: latitude,
                        min_longitude: longitude,
                        max_longitude: longitude,
                        cover_id: point.asset_id,
                        cover_time: point.captured_at,
                    });
                }
                std::collections::hash_map::Entry::Occupied(mut entry) => {
                    let bucket = entry.get_mut();
                    bucket.count += 1;
                    bucket.sum_latitude += latitude;
                    bucket.sum_longitude += longitude;
                    bucket.min_latitude = bucket.min_latitude.min(latitude);
                    bucket.max_latitude = bucket.max_latitude.max(latitude);
                    bucket.min_longitude = bucket.min_longitude.min(longitude);
                    bucket.max_longitude = bucket.max_longitude.max(longitude);
                    if (point.captured_at, &point.asset_id) > (bucket.cover_time, &bucket.cover_id)
                    {
                        bucket.cover_id = point.asset_id;
                        bucket.cover_time = point.captured_at;
                    }
                }
            }
        }
        let cover_ids: Vec<String> = buckets
            .values()
            .map(|bucket| bucket.cover_id.clone())
            .collect();
        let mut covers = self.store.media_by_ids(owner_id, &cover_ids).await?;
        let mut clusters = Vec::with_capacity(buckets.len());
        for ((row, col), bucket) in buckets {
            let Some(cover) = covers.remove(&bucket.cover_id) else {
                continue;
            };
            clusters.push(MediaMapCluster {
                id: format!("{row}:{col}"),
                latitude: bucket.sum_latitude / bucket.count as f64,
                longitude: bucket.sum_longitude / bucket.count as f64,
                count: bucket.count,
                min_latitude: bucket.min_latitude,
                min_longitude: bucket.min_longitude,
                max_latitude: bucket.max_latitude,
                max_longitude: bucket.max_longitude,
                cover,
            });
        }
        clusters.sort_by(|left, right| {
            right
                .count
                .cmp(&left.count)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(clusters)
    }

    pub async fn media_stacks(&self, owner_id: &str) -> Result<Vec<MediaStackGroup>, AppError> {
        let filter = MediaSearchFilter::default();
        let items = self.store.list_media(owner_id, &filter).await?;
        let mut images: Vec<MediaAsset> = items
            .into_iter()
            .filter(|item| item.asset_kind == "photo" || item.mime_type.starts_with("image/"))
            .collect();
        images.sort_by(|left, right| {
            let left_time = left.capture_time.unwrap_or(left.created_at);
            let right_time = right.capture_time.unwrap_or(right.created_at);
            right_time.cmp(&left_time)
        });
        let mut stacks = Vec::new();
        let mut used = HashSet::new();

        let mut by_stem: BTreeMap<String, Vec<MediaAsset>> = BTreeMap::new();
        for item in &images {
            let (stem, extension) = split_media_stem(&item.name);
            if is_raw_extension(&extension) || is_standard_photo_extension(&extension) {
                by_stem
                    .entry(stem.to_lowercase())
                    .or_default()
                    .push(item.clone());
            }
        }
        let mut raw_stacks: Vec<(DateTime<Utc>, MediaStackGroup)> = Vec::new();
        for (_, members) in by_stem {
            if members.len() < 2 {
                continue;
            }
            if !members
                .iter()
                .any(|item| is_raw_extension(&split_media_stem(&item.name).1))
            {
                continue;
            }
            for item in &members {
                used.insert(item.id.clone());
            }
            let mut ordered = members;
            ordered.sort_by(|left, right| {
                let left_raw = is_raw_extension(&split_media_stem(&left.name).1);
                let right_raw = is_raw_extension(&split_media_stem(&right.name).1);
                left_raw
                    .cmp(&right_raw)
                    .then_with(|| left.name.cmp(&right.name))
            });
            let cover = ordered[0].clone();
            let latest = ordered
                .iter()
                .map(|item| item.capture_time.unwrap_or(item.created_at))
                .max()
                .unwrap_or_else(Utc::now);
            let stem = split_media_stem(&cover.name).0;
            raw_stacks.push((
                latest,
                MediaStackGroup {
                    id: format!("raw:{}", stem.to_lowercase()),
                    kind: "raw".to_string(),
                    title: format!("{stem} · {} 个版本", ordered.len()),
                    cover,
                    items: ordered,
                },
            ));
        }
        raw_stacks.sort_by_key(|entry| Reverse(entry.0));
        stacks.extend(raw_stacks.into_iter().map(|(_, stack)| stack));

        let mut burst_members: Vec<MediaAsset> = Vec::new();
        let flush_burst = |members: &mut Vec<MediaAsset>, stacks: &mut Vec<MediaStackGroup>| {
            if members.len() < 3 {
                members.clear();
                return;
            }
            let mut ordered = std::mem::take(members);
            ordered.sort_by_key(|item| Reverse(item.capture_time));
            let cover = ordered[0].clone();
            let when = cover.capture_time.unwrap_or(cover.created_at);
            stacks.push(MediaStackGroup {
                id: format!("burst:{}", cover.id),
                kind: "burst".to_string(),
                title: format!(
                    "连拍 · {}月{}日 · {} 张",
                    when.month(),
                    when.day(),
                    ordered.len()
                ),
                cover,
                items: ordered,
            });
        };
        for item in images {
            if used.contains(&item.id) {
                flush_burst(&mut burst_members, &mut stacks);
                continue;
            }
            let Some(capture) = item.capture_time else {
                flush_burst(&mut burst_members, &mut stacks);
                continue;
            };
            let same_burst = burst_members.last().is_some_and(|previous| {
                let previous_time = previous.capture_time.unwrap_or(previous.created_at);
                let close = (previous_time - capture).num_milliseconds().abs() <= 2500;
                let same_model = previous
                    .metadata
                    .as_ref()
                    .and_then(|metadata| metadata.model.as_deref())
                    == item
                        .metadata
                        .as_ref()
                        .and_then(|metadata| metadata.model.as_deref());
                close && same_model
            });
            if !same_burst && !burst_members.is_empty() {
                flush_burst(&mut burst_members, &mut stacks);
            }
            burst_members.push(item);
        }
        flush_burst(&mut burst_members, &mut stacks);
        stacks.truncate(120);
        Ok(stacks)
    }

    pub async fn media_memories(&self, owner_id: &str) -> Result<Vec<MediaMemoryGroup>, AppError> {
        let filter = MediaSearchFilter::default();
        let items = self.store.list_media(owner_id, &filter).await?;
        let now = self.clock.now();
        let today = now.date_naive();
        let mut groups: Vec<MediaMemoryGroup> = Vec::new();
        let mut by_year_day: BTreeMap<(i32, u32, u32), Vec<MediaAsset>> = BTreeMap::new();
        let mut by_month: BTreeMap<(i32, u32), Vec<MediaAsset>> = BTreeMap::new();
        for item in items {
            let date = item.capture_time.unwrap_or(item.created_at).date_naive();
            if date.year() >= today.year() {
                continue;
            }
            by_year_day
                .entry((date.year(), date.month(), date.day()))
                .or_default()
                .push(item.clone());
            by_month
                .entry((date.year(), date.month()))
                .or_default()
                .push(item);
        }
        for ((year, month, day), mut items) in by_year_day {
            if month != today.month() || day != today.day() {
                continue;
            }
            items.sort_by(|left, right| {
                let left_time = left.capture_time.unwrap_or(left.created_at);
                let right_time = right.capture_time.unwrap_or(right.created_at);
                right_time.cmp(&left_time)
            });
            let age = today.year() - year;
            groups.push(MediaMemoryGroup {
                id: format!("today-{year}-{month}-{day}"),
                title: format!("{age} 年前的今天"),
                subtitle: format!("{year}年{month}月{day}日 · {} 项", items.len()),
                items,
            });
        }
        let mut months: Vec<((i32, u32), Vec<MediaAsset>)> = by_month
            .into_iter()
            .filter(|(_, items)| items.len() >= 3)
            .collect();
        months.sort_by_key(|entry| Reverse(entry.0));
        for ((year, month), mut items) in months.into_iter().take(8) {
            items.sort_by(|left, right| {
                let left_time = left.capture_time.unwrap_or(left.created_at);
                let right_time = right.capture_time.unwrap_or(right.created_at);
                right_time.cmp(&left_time)
            });
            let count = items.len();
            items.truncate(40);
            groups.push(MediaMemoryGroup {
                id: format!("month-{year}-{month}"),
                title: format!("{year}年{month}月"),
                subtitle: format!("{count} 项回忆"),
                items,
            });
        }
        Ok(groups)
    }

    pub async fn media_duplicates(
        &self,
        owner_id: &str,
    ) -> Result<Vec<MediaDuplicateGroup>, AppError> {
        let rows = self.store.list_duplicate_media_items(owner_id).await?;
        let mut grouped: BTreeMap<String, Vec<rdrive_domain::MediaDuplicateItem>> = BTreeMap::new();
        for row in rows {
            grouped.entry(row.file_id.clone()).or_default().push(row);
        }
        Ok(grouped
            .into_iter()
            .filter(|(_, items)| items.len() > 1)
            .map(|(file_id, items)| {
                let size_bytes = items.first().map(|item| item.size_bytes).unwrap_or(0);
                let checksum_sha256 = items
                    .first()
                    .map(|item| item.checksum_sha256.clone())
                    .unwrap_or_default();
                let reclaimable_bytes = size_bytes * (items.len() as i64 - 1);
                MediaDuplicateGroup {
                    id: file_id,
                    checksum_sha256,
                    size_bytes,
                    reclaimable_bytes,
                    items,
                }
            })
            .collect())
    }

    pub async fn reconcile_media(
        &self,
        owner_id: &str,
        node_ids: &[String],
    ) -> Result<(Vec<String>, Vec<String>), AppError> {
        let mut unique = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for node_id in node_ids {
            let node_id = node_id.trim();
            if !node_id.is_empty() && seen.insert(node_id.to_string()) {
                unique.push(node_id.to_string());
            }
        }
        self.store.media_node_statuses(owner_id, &unique).await
    }

    pub async fn get_media_metadata(
        &self,
        owner_id: &str,
        node_id: &str,
    ) -> Result<MediaMetadataView, AppError> {
        self.store
            .get_media_metadata(owner_id, node_id)
            .await?
            .ok_or_else(|| AppError::NotFound("媒体文件不存在".to_string()))
    }

    pub async fn finalize_live_photo_group(
        &self,
        owner_id: &str,
        image_node_id: &str,
        motion_node_id: &str,
    ) -> Result<(), AppError> {
        self.store
            .finalize_live_photo_group(owner_id, image_node_id, motion_node_id, self.clock.now())
            .await
    }

    pub async fn process_pending_media(&self, limit: i64) -> Result<usize, AppError> {
        self.reload_storage_settings().await?;
        let jobs = self.store.claim_media_jobs(limit, self.clock.now()).await?;
        let mut completed = 0;
        for job in jobs {
            let store = Arc::clone(&self.store);
            let clock = Arc::clone(&self.clock);
            let job_id = job.job_id.clone();
            let lease_token = job.lease_token.clone();
            let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
            let heartbeat = tokio::spawn(async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_secs(300));
                interval.tick().await;
                loop {
                    tokio::select! {
                        _ = interval.tick() => {
                            match store
                                .renew_job_lease(
                                    &job_id,
                                    &lease_token,
                                    900,
                                    clock.now(),
                                )
                                .await
                            {
                                Ok(true) => {}
                                Ok(false) => break,
                                Err(error) => {
                                    tracing::warn!(%error, %job_id, "媒体任务续租失败");
                                }
                            }
                        }
                        _ = &mut cancel_rx => break,
                    }
                }
            });
            let outcome = self.process_media_job(&job).await;
            let _ = cancel_tx.send(());
            let _ = heartbeat.await;
            match outcome {
                Ok(()) => completed += 1,
                Err(error) => {
                    tracing::warn!(%error, asset_id = %job.asset_id, "媒体处理失败");
                    let _ = self
                        .store
                        .fail_media_processing(
                            &crate::models::MediaJobFailure {
                                job_id: job.job_id.clone(),
                                lease_token: job.lease_token.clone(),
                                retryable: matches!(error, AppError::Internal(_)),
                                asset_id: job.asset_id.clone(),
                                node_version_id: job.node_version_id.clone(),
                                attempt: job.attempt,
                                status: "failed".to_string(),
                                error: error.to_string(),
                            },
                            self.clock.now(),
                        )
                        .await;
                    completed += 1;
                }
            }
        }
        Ok(completed)
    }

    pub(crate) async fn process_media_job(
        &self,
        job: &crate::models::MediaProcessingJob,
    ) -> Result<(), AppError> {
        let file = self
            .store
            .get_file_info(&job.owner_id, &job.primary_file_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("待处理的媒体文件不存在".to_string()))?;
        if file.node.space != NodeSpace::Default {
            return Err(AppError::NotFound("待处理的媒体文件不存在".to_string()));
        }
        let workspace = tempfile::tempdir()
            .map_err(|error| AppError::Internal(format!("创建媒体处理目录失败: {error}")))?;
        let work_dir = workspace.path().to_path_buf();
        let extension = media_file_extension(&file.node.name, &file.node.mime_type);
        let source_path = work_dir.join(format!("source.{extension}"));
        self.blobs
            .copy_to_path(&file.blob.locator(), &source_path)
            .await?;

        let motion_node = if let Some(motion_node_id) = &job.motion_node_id {
            self.store
                .get_node(&job.owner_id, motion_node_id, false)
                .await?
        } else if job.mime_type.to_lowercase().starts_with("image/") {
            self.store
                .find_live_photo_motion(&job.owner_id, &job.primary_file_id, &file.node.name)
                .await?
        } else {
            None
        };
        let motion_source = if let Some(node) = motion_node.as_ref() {
            let info = self
                .store
                .get_file_info(&job.owner_id, &node.id, false)
                .await?
                .ok_or_else(|| AppError::NotFound("实况动态文件不存在".to_string()))?;
            let extension = media_file_extension(&info.node.name, &info.node.mime_type);
            let motion_path = work_dir.join(format!("motion-source.{extension}"));
            self.blobs
                .copy_to_path(&info.blob.locator(), &motion_path)
                .await?;
            Some(MotionSourceInput {
                path: motion_path,
                mime_type: info.node.mime_type.clone(),
                name: info.node.name.clone(),
            })
        } else {
            None
        };

        let result = self
            .media
            .process(MediaProcessInput {
                work_dir: work_dir.clone(),
                source_path,
                name: file.node.name.clone(),
                mime_type: file.node.mime_type.clone(),
                motion_source,
            })
            .await?;

        let mut derivatives: Vec<CompletedDerivative> =
            Vec::with_capacity(result.derivatives.len());
        let storage_id = self.blobs.default_storage_id().to_string();
        let mut uploaded_objects: Vec<BlobLocator> = Vec::with_capacity(result.derivatives.len());
        for derivative in result.derivatives {
            let storage_key = format!("derivatives/{}/{}.bin", job.owner_id, new_id());
            let locator = BlobLocator::new(storage_id.clone(), storage_key.clone());
            let stored = match self.blobs.put_file(&locator, &derivative.path).await {
                Ok(stored) => stored,
                Err(error) => {
                    for uploaded in &uploaded_objects {
                        let _ = self.blobs.delete(uploaded).await;
                    }
                    return Err(error);
                }
            };
            uploaded_objects.push(locator);
            derivatives.push(CompletedDerivative {
                profile: derivative.profile,
                storage_id: storage_id.clone(),
                storage_key,
                mime_type: derivative.mime_type,
                width: derivative.width,
                height: derivative.height,
                duration_ms: derivative.duration_ms,
                size_bytes: stored.size_bytes,
                checksum_sha256: stored.checksum_sha256,
            });
        }

        let has_motion = derivatives
            .iter()
            .any(|derivative| derivative.profile == "motion_preview");
        let completed = CompletedMediaProcessing {
            asset_id: job.asset_id.clone(),
            job_id: job.job_id.clone(),
            lease_token: job.lease_token.clone(),
            owner_id: job.owner_id.clone(),
            node_id: job.primary_file_id.clone(),
            node_version_id: job.node_version_id.clone(),
            attempt: job.attempt,
            status: result.status,
            error: result.error,
            subtype: has_motion.then_some(result.subtype).flatten(),
            motion_source: has_motion.then_some(result.motion_source).flatten(),
            motion_node_id: has_motion
                .then(|| motion_node.map(|node| node.id))
                .flatten(),
            width: result.width,
            height: result.height,
            motion_duration_ms: has_motion.then_some(result.motion_duration_ms).flatten(),
            metadata_status: result.metadata_status,
            metadata_error: result.metadata_error,
            metadata: result.metadata,
            derivatives,
        };
        let applied = match self
            .store
            .complete_media_processing(&completed, self.clock.now())
            .await
        {
            Ok(applied) => applied,
            Err(error) => {
                for locator in &uploaded_objects {
                    let _ = self.blobs.delete(locator).await;
                }
                return Err(error);
            }
        };
        if !applied {
            for locator in &uploaded_objects {
                let _ = self.blobs.delete(locator).await;
            }
        }
        Ok(())
    }
}
