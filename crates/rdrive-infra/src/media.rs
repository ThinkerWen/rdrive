use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use rdrive_application::{
    MediaCompressionInput, MediaCompressionOutput, MediaProcessInput, MediaProcessOutput,
    MediaProcessor, ProcessedDerivative,
};
use rdrive_domain::{AppError, MediaMetadata};
use serde_json::{Map, Value};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    process::Command,
    sync::Semaphore,
    time::timeout,
};

use crate::metadata::{
    apply_capture_time_text, apply_gps_text, clean_text, extract_embedded_metadata,
};

const MAX_IMAGE_DERIVATIVE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MOTION_BYTES: u64 = 256 * 1024 * 1024;
const MOTION_MAX_SECONDS: u32 = 30;
const TOOL_OUTPUT_LIMIT: usize = 64 * 1024;
const IMAGE_DERIVATIVES: &[(&str, u32)] =
    &[("preview_web", 2048), ("thumb_md", 1024), ("thumb_sm", 512)];
const WEBP_QUALITY: &str = "82";
const IMAGEBED_WEBP_MAX_EDGE: u32 = 2560;

pub struct LocalMediaProcessor {
    permit: Arc<Semaphore>,
    ffmpeg: Option<PathBuf>,
    ffprobe: Option<PathBuf>,
    heif_convert: Option<PathBuf>,
    sips: Option<PathBuf>,
    cwebp: Option<PathBuf>,
    gif2webp: Option<PathBuf>,
    command_timeout: Duration,
}

impl LocalMediaProcessor {
    pub fn new() -> Self {
        Self::with_concurrency(2)
    }

    pub fn with_concurrency(concurrency: usize) -> Self {
        Self {
            permit: Arc::new(Semaphore::new(concurrency.max(1))),
            ffmpeg: find_tool("RDRIVE_FFMPEG", "ffmpeg"),
            ffprobe: find_tool("RDRIVE_FFPROBE", "ffprobe"),
            heif_convert: find_tool("RDRIVE_HEIF_CONVERT", "heif-convert"),
            sips: find_tool("RDRIVE_SIPS", "sips"),
            cwebp: find_tool("RDRIVE_CWEBP", "cwebp"),
            gif2webp: find_tool("RDRIVE_GIF2WEBP", "gif2webp"),
            command_timeout: Duration::from_secs(90),
        }
    }

    async fn process_photo(
        &self,
        input: &MediaProcessInput,
    ) -> Result<MediaProcessOutput, AppError> {
        let mut output = MediaProcessOutput::ready();
        let extraction = self
            .extract_metadata(&input.source_path, &input.mime_type)
            .await;
        attach_metadata(&mut output, extraction);
        let metadata_dimensions = output
            .metadata
            .width
            .zip(output.metadata.height)
            .filter(|(width, height)| *width > 0 && *height > 0);
        let heic = is_heic(&input.name, &input.mime_type);
        let decoded = if heic {
            match self.decode_heic(&input.source_path, &input.work_dir).await {
                Ok(path) => Some(path),
                Err(DecodeError::Unavailable(message)) => {
                    output.status = "unsupported".to_string();
                    output.error = Some(message);
                    return Ok(output);
                }
                Err(DecodeError::Failed(message)) => {
                    output.status = "failed".to_string();
                    output.error = Some(message);
                    return Ok(output);
                }
            }
        } else {
            None
        };
        let image_path = decoded.as_deref().unwrap_or(&input.source_path);
        let dimensions = match metadata_dimensions {
            Some((width, height)) => Some((width as u32, height as u32)),
            None => self.image_dimensions(image_path).await,
        };
        output.width = dimensions.map(|value| i64::from(value.0));
        output.height = dimensions.map(|value| i64::from(value.1));
        fill_metadata_dimensions(&mut output);

        if !self.can_process_images() && decoded.is_none() {
            if browser_native_image(&input.mime_type) {
                return Ok(output);
            }
            output.status = "unsupported".to_string();
            output.error = Some("当前主机缺少 ffmpeg 或 sips，无法生成图片预览".to_string());
            return Ok(output);
        }

        for &(profile, max_edge) in IMAGE_DERIVATIVES {
            let raster = input.work_dir.join(format!("{profile}.jpg"));
            if let Err(error) = self.resize_image(image_path, &raster, max_edge).await {
                if heic {
                    output.status = "failed".to_string();
                    output.error = Some(format!("HEIC 预览生成失败: {error}"));
                    return Ok(output);
                }
                tracing::debug!(%error, name = %input.name, "图片预览生成失败");
                continue;
            }
            let (target, mime_type) = self
                .encode_derivative(&raster, &input.work_dir, profile)
                .await;
            if !file_within_limit(&target, MAX_IMAGE_DERIVATIVE_BYTES).await? {
                continue;
            }
            let (width, height) = self
                .image_dimensions(&target)
                .await
                .map(|(w, h)| (i64::from(w), i64::from(h)))
                .or_else(|| {
                    dimensions
                        .map(|(w, h)| fit_within(w, h, max_edge))
                        .map(|(w, h)| (i64::from(w), i64::from(h)))
                })
                .map(|(w, h)| (Some(w), Some(h)))
                .unwrap_or((None, None));
            output.derivatives.push(ProcessedDerivative {
                profile: profile.to_string(),
                path: target,
                mime_type: mime_type.to_string(),
                width,
                height,
                duration_ms: None,
            });
        }
        if heic && output.derivatives.is_empty() {
            output.status = "unsupported".to_string();
            output.error = Some("已识别 HEIC，但当前主机无法生成可播放预览".to_string());
            return Ok(output);
        }

        if let Some(motion) = &input.motion_source {
            match self
                .transcode_motion(&motion.path, &input.work_dir.join("motion.mp4"))
                .await
            {
                Ok((duration_ms, width, height)) => {
                    output.derivatives.push(ProcessedDerivative {
                        profile: "motion_preview".to_string(),
                        path: input.work_dir.join("motion.mp4"),
                        mime_type: "video/mp4".to_string(),
                        width,
                        height,
                        duration_ms: Some(duration_ms),
                    });
                    output.subtype = Some("live_photo".to_string());
                    output.motion_source = Some("apple_pair".to_string());
                    output.motion_duration_ms = Some(duration_ms);
                }
                Err(error) => {
                    tracing::warn!(%error, name = %input.name, "实况动态片段转换失败，保留普通照片");
                }
            }
        } else if let Some(embedded) =
            extract_embedded_motion(&input.source_path, &input.work_dir).await?
        {
            match self
                .transcode_motion(&embedded, &input.work_dir.join("motion.mp4"))
                .await
            {
                Ok((duration_ms, width, height)) => {
                    output.derivatives.push(ProcessedDerivative {
                        profile: "motion_preview".to_string(),
                        path: input.work_dir.join("motion.mp4"),
                        mime_type: "video/mp4".to_string(),
                        width,
                        height,
                        duration_ms: Some(duration_ms),
                    });
                    output.subtype = Some("motion_photo".to_string());
                    output.motion_source = Some("embedded".to_string());
                    output.motion_duration_ms = Some(duration_ms);
                }
                Err(error) => {
                    tracing::warn!(%error, name = %input.name, "动态照片内嵌片段转换失败，保留普通照片");
                }
            }
        }
        Ok(output)
    }

    async fn process_video(
        &self,
        input: &MediaProcessInput,
    ) -> Result<MediaProcessOutput, AppError> {
        let mut output = MediaProcessOutput::ready();
        let extraction = self
            .extract_metadata(&input.source_path, &input.mime_type)
            .await;
        output.width = extraction.metadata.width;
        output.height = extraction.metadata.height;
        if input.mime_type.to_lowercase().starts_with("video/") {
            output.motion_duration_ms = extraction.metadata.duration_ms;
        }
        attach_metadata(&mut output, extraction);
        let dimensions = output.width.zip(output.height).and_then(|(width, height)| {
            let width = u32::try_from(width).ok()?;
            let height = u32::try_from(height).ok()?;
            (width > 0 && height > 0).then_some((width, height))
        });
        for &(profile, max_edge) in IMAGE_DERIVATIVES {
            let raster = input.work_dir.join(format!("{profile}.jpg"));
            if let Err(error) = self
                .resize_image(&input.source_path, &raster, max_edge)
                .await
            {
                tracing::debug!(%error, name = %input.name, "视频海报生成失败");
                continue;
            }
            let (target, mime_type) = self
                .encode_derivative(&raster, &input.work_dir, profile)
                .await;
            if !file_within_limit(&target, MAX_IMAGE_DERIVATIVE_BYTES).await? {
                continue;
            }
            let (width, height) = self
                .image_dimensions(&target)
                .await
                .map(|(w, h)| (i64::from(w), i64::from(h)))
                .or_else(|| {
                    dimensions
                        .map(|(width, height)| fit_within(width, height, max_edge))
                        .map(|(w, h)| (i64::from(w), i64::from(h)))
                })
                .map(|(w, h)| (Some(w), Some(h)))
                .unwrap_or((None, None));
            output.derivatives.push(ProcessedDerivative {
                profile: profile.to_string(),
                path: target,
                mime_type: mime_type.to_string(),
                width,
                height,
                duration_ms: None,
            });
        }
        Ok(output)
    }

    fn can_process_images(&self) -> bool {
        self.ffmpeg.is_some() || self.sips.is_some()
    }

    async fn encode_derivative(
        &self,
        raster: &Path,
        work_dir: &Path,
        profile: &str,
    ) -> (PathBuf, &'static str) {
        let Some(tool) = &self.cwebp else {
            return (raster.to_path_buf(), "image/jpeg");
        };
        let target = work_dir.join(format!("{profile}.webp"));
        let args = vec![
            OsString::from("-quiet"),
            OsString::from("-q"),
            OsString::from(WEBP_QUALITY),
            OsString::from("-m"),
            OsString::from("4"),
            OsString::from("-metadata"),
            OsString::from("none"),
            raster.as_os_str().to_os_string(),
            OsString::from("-o"),
            target.as_os_str().to_os_string(),
        ];
        match self.run_capture(tool, &args).await {
            Ok(_) if file_exists(&target).await => (target, "image/webp"),
            Ok(_) => {
                tracing::debug!(%profile, "cwebp 未生成输出文件，回退 JPEG");
                (raster.to_path_buf(), "image/jpeg")
            }
            Err(error) => {
                tracing::debug!(%error, %profile, "WebP 编码失败，回退 JPEG");
                (raster.to_path_buf(), "image/jpeg")
            }
        }
    }

    async fn compress_to_webp(
        &self,
        input: &MediaCompressionInput,
    ) -> Result<MediaCompressionOutput, AppError> {
        let target = input.work_dir.join("imagebed-compressed.webp");
        if input.mime_type.eq_ignore_ascii_case("image/gif") {
            let tool = self.gif2webp.as_ref().ok_or_else(|| {
                AppError::Internal("当前主机缺少 gif2webp，无法压缩 GIF 图片".to_string())
            })?;
            let args = vec![
                OsString::from("-quiet"),
                OsString::from("-lossy"),
                OsString::from("-q"),
                OsString::from(WEBP_QUALITY),
                OsString::from("-m"),
                OsString::from("4"),
                OsString::from("-metadata"),
                OsString::from("none"),
                input.source_path.as_os_str().to_os_string(),
                OsString::from("-o"),
                target.as_os_str().to_os_string(),
            ];
            self.run_capture(tool, &args).await?;
        } else {
            if input.mime_type.eq_ignore_ascii_case("image/png")
                && is_apng(&input.source_path).await
            {
                return Err(AppError::BadRequest(
                    "暂不支持压缩动态 PNG 图片".to_string(),
                ));
            }
            let ffmpeg = self.ffmpeg.as_ref().ok_or_else(|| {
                AppError::Internal("当前主机缺少 ffmpeg，无法解码待压缩图片".to_string())
            })?;
            let cwebp = self.cwebp.as_ref().ok_or_else(|| {
                AppError::Internal("当前主机缺少 cwebp，无法生成 WebP 图片".to_string())
            })?;
            let raster = input.work_dir.join("imagebed-raster.png");
            let filter = format!(
                "scale='min({IMAGEBED_WEBP_MAX_EDGE},iw)':'min({IMAGEBED_WEBP_MAX_EDGE},ih)':force_original_aspect_ratio=decrease"
            );
            let decode_args = vec![
                OsString::from("-hide_banner"),
                OsString::from("-loglevel"),
                OsString::from("error"),
                OsString::from("-nostdin"),
                OsString::from("-y"),
                OsString::from("-i"),
                input.source_path.as_os_str().to_os_string(),
                OsString::from("-map_metadata"),
                OsString::from("-1"),
                OsString::from("-vf"),
                OsString::from(filter),
                OsString::from("-frames:v"),
                OsString::from("1"),
                OsString::from("-f"),
                OsString::from("image2"),
                OsString::from("-update"),
                OsString::from("1"),
                raster.as_os_str().to_os_string(),
            ];
            self.run_capture(ffmpeg, &decode_args).await?;
            let encode_args = vec![
                OsString::from("-quiet"),
                OsString::from("-q"),
                OsString::from(WEBP_QUALITY),
                OsString::from("-m"),
                OsString::from("4"),
                OsString::from("-metadata"),
                OsString::from("none"),
                raster.as_os_str().to_os_string(),
                OsString::from("-o"),
                target.as_os_str().to_os_string(),
            ];
            self.run_capture(cwebp, &encode_args).await?;
        }
        if !file_exists(&target).await {
            return Err(AppError::Internal(
                "WebP 压缩工具未生成输出文件".to_string(),
            ));
        }
        Ok(MediaCompressionOutput {
            path: target,
            mime_type: "image/webp".to_string(),
            extension: "webp".to_string(),
        })
    }

    async fn decode_heic(&self, source: &Path, work_dir: &Path) -> Result<PathBuf, DecodeError> {
        let target = work_dir.join("decoded.jpg");
        if self.heif_convert.is_none() && self.sips.is_none() {
            return Err(DecodeError::Unavailable(
                "当前主机缺少 HEIC 解码工具（需要 heif-convert 或 macOS sips）".to_string(),
            ));
        }
        if let Some(tool) = &self.heif_convert {
            let args = vec![
                source.as_os_str().to_os_string(),
                target.as_os_str().to_os_string(),
            ];
            match self.run_capture(tool, &args).await {
                Ok(_) if file_exists(&target).await => return Ok(target),
                Ok(_) => tracing::debug!("heif-convert 未生成输出文件"),
                Err(error) => tracing::debug!(%error, "heif-convert 解码失败，尝试 sips"),
            }
        }
        if let Some(tool) = &self.sips {
            let args = vec![
                OsString::from("-s"),
                OsString::from("format"),
                OsString::from("jpeg"),
                source.as_os_str().to_os_string(),
                OsString::from("--out"),
                target.as_os_str().to_os_string(),
            ];
            match self.run_capture(tool, &args).await {
                Ok(_) if file_exists(&target).await => return Ok(target),
                Ok(_) => {}
                Err(error) => return Err(DecodeError::Failed(error.to_string())),
            }
        }
        Err(DecodeError::Failed("HEIC 文件无法解码".to_string()))
    }

    async fn resize_image(
        &self,
        source: &Path,
        target: &Path,
        max_edge: u32,
    ) -> Result<(), AppError> {
        if let Some(tool) = &self.ffmpeg {
            let filter = format!(
                "scale='min({max_edge},iw)':'min({max_edge},ih)':force_original_aspect_ratio=decrease"
            );
            let args = vec![
                OsString::from("-hide_banner"),
                OsString::from("-loglevel"),
                OsString::from("error"),
                OsString::from("-nostdin"),
                OsString::from("-y"),
                OsString::from("-i"),
                source.as_os_str().to_os_string(),
                OsString::from("-vf"),
                OsString::from(filter),
                OsString::from("-frames:v"),
                OsString::from("1"),
                OsString::from("-q:v"),
                OsString::from("3"),
                target.as_os_str().to_os_string(),
            ];
            if self.run_capture(tool, &args).await.is_ok() && file_exists(target).await {
                return Ok(());
            }
        }
        if let Some(tool) = &self.sips {
            let args = vec![
                OsString::from("-s"),
                OsString::from("format"),
                OsString::from("jpeg"),
                OsString::from("-Z"),
                OsString::from(max_edge.to_string()),
                source.as_os_str().to_os_string(),
                OsString::from("--out"),
                target.as_os_str().to_os_string(),
            ];
            self.run_capture(tool, &args).await?;
            if file_exists(target).await {
                return Ok(());
            }
        }
        if source
            .extension()
            .is_some_and(|extension| extension == "jpg")
        {
            fs::copy(source, target)
                .await
                .map_err(|error| AppError::Internal(format!("复制预览图失败: {error}")))?;
            return Ok(());
        }
        Err(AppError::Internal("没有可用的图片转码工具".to_string()))
    }

    async fn image_dimensions(&self, path: &Path) -> Option<(u32, u32)> {
        if let Ok(Some(meta)) = self.probe_media(path).await
            && let (Some(width), Some(height)) = (meta.width, meta.height)
            && width > 0
            && height > 0
        {
            return Some((width as u32, height as u32));
        }
        let tool = self.sips.as_ref()?;
        let args = vec![
            OsString::from("-g"),
            OsString::from("pixelWidth"),
            OsString::from("-g"),
            OsString::from("pixelHeight"),
            path.as_os_str().to_os_string(),
        ];
        let output = self.run_capture(tool, &args).await.ok()?;
        let text = String::from_utf8_lossy(&output.stdout);
        let width = property_value(&text, "pixelWidth")?;
        let height = property_value(&text, "pixelHeight")?;
        Some((width, height))
    }

    async fn transcode_motion(
        &self,
        source: &Path,
        target: &Path,
    ) -> Result<(i64, Option<i64>, Option<i64>), AppError> {
        let tool = self
            .ffmpeg
            .as_ref()
            .ok_or_else(|| AppError::Internal("缺少 ffmpeg，无法转换实况动态片段".to_string()))?;
        let args = vec![
            OsString::from("-hide_banner"),
            OsString::from("-loglevel"),
            OsString::from("error"),
            OsString::from("-nostdin"),
            OsString::from("-y"),
            OsString::from("-i"),
            source.as_os_str().to_os_string(),
            OsString::from("-t"),
            OsString::from(MOTION_MAX_SECONDS.to_string()),
            OsString::from("-map"),
            OsString::from("0:v:0"),
            OsString::from("-map"),
            OsString::from("0:a:0?"),
            OsString::from("-vf"),
            OsString::from(
                "scale='min(1920,iw)':'min(1080,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2",
            ),
            OsString::from("-c:v"),
            OsString::from("libx264"),
            OsString::from("-preset"),
            OsString::from("veryfast"),
            OsString::from("-crf"),
            OsString::from("24"),
            OsString::from("-pix_fmt"),
            OsString::from("yuv420p"),
            OsString::from("-c:a"),
            OsString::from("aac"),
            OsString::from("-b:a"),
            OsString::from("128k"),
            OsString::from("-movflags"),
            OsString::from("+faststart"),
            target.as_os_str().to_os_string(),
        ];
        self.run_capture(tool, &args).await?;
        if !file_within_limit(target, MAX_MOTION_BYTES).await? {
            return Err(AppError::PayloadTooLarge(
                "生成的动态片段超过大小限制".to_string(),
            ));
        }
        let meta = self
            .probe_media(target)
            .await?
            .ok_or_else(|| AppError::Internal("动态片段探测失败".to_string()))?;
        let duration_ms = meta.duration_ms.unwrap_or(0).max(1);
        Ok((duration_ms, meta.width, meta.height))
    }

    async fn extract_metadata(&self, path: &Path, mime_type: &str) -> MetadataExtraction {
        let source = path.to_path_buf();
        let mime = mime_type.to_string();
        let embedded =
            match tokio::task::spawn_blocking(move || extract_embedded_metadata(&source, &mime))
                .await
            {
                Ok(result) => result,
                Err(error) => crate::metadata::EmbeddedMetadata {
                    metadata: MediaMetadata::default(),
                    error: Some(format!("元数据解析任务失败: {error}")),
                },
            };
        let mut metadata = embedded.metadata;
        let mut error = embedded.error;
        match self.probe_media(path).await {
            Ok(Some(probe)) => metadata.fill_missing(probe.metadata),
            Ok(None) => {}
            Err(cause) => {
                let message = cause.to_string();
                error = Some(match error {
                    Some(existing) => format!("{existing}; {message}"),
                    None => message,
                });
            }
        }
        normalize_display_dimensions(&mut metadata);
        if mime_type.to_lowercase().starts_with("image/")
            && let Some(format) = image_format_label(path, mime_type)
        {
            metadata.format = Some(format.clone());
            metadata.format_long_name = Some(match format.as_str() {
                "HEIC" | "HEIF" => "High Efficiency Image File Format".to_string(),
                "JPEG" => "JPEG 图片".to_string(),
                "PNG" => "Portable Network Graphics".to_string(),
                "WEBP" => "WebP 图片".to_string(),
                "AVIF" => "AV1 Image File Format".to_string(),
                _ => format!("{format} 图片"),
            });
        }
        if metadata.has_data() {
            MetadataExtraction {
                metadata,
                status: "ready".to_string(),
                error: None,
            }
        } else if let Some(error) = error {
            let message: String = error.chars().take(1000).collect();
            MetadataExtraction {
                metadata,
                status: "failed".to_string(),
                error: Some(message),
            }
        } else {
            MetadataExtraction {
                metadata,
                status: "unsupported".to_string(),
                error: None,
            }
        }
    }

    async fn probe_media(&self, path: &Path) -> Result<Option<MediaProbe>, AppError> {
        let Some(tool) = &self.ffprobe else {
            return Ok(None);
        };
        let args = vec![
            OsString::from("-v"),
            OsString::from("error"),
            OsString::from("-print_format"),
            OsString::from("json"),
            OsString::from("-show_format"),
            OsString::from("-show_streams"),
            path.as_os_str().to_os_string(),
        ];
        let output = self.run_capture(tool, &args).await?;
        let value: Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| AppError::Internal(format!("ffprobe 输出解析失败: {error}")))?;
        let mut metadata = MediaMetadata::default();
        let format = value.get("format");
        metadata.format = format
            .and_then(|item| item.get("format_name"))
            .and_then(Value::as_str)
            .and_then(clean_text);
        metadata.format_long_name = format
            .and_then(|item| item.get("format_long_name"))
            .and_then(Value::as_str)
            .and_then(clean_text);
        metadata.bitrate = format
            .and_then(|item| item.get("bit_rate"))
            .and_then(json_i64);
        metadata.duration_ms = format
            .and_then(|item| item.get("duration"))
            .and_then(json_f64)
            .map(|seconds| (seconds * 1000.0).round() as i64);

        let streams = value
            .get("streams")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let video = streams.iter().find(|stream| {
            stream.get("codec_type").and_then(Value::as_str) == Some("video")
                && stream
                    .pointer("/disposition/attached_pic")
                    .and_then(json_i64)
                    .unwrap_or(0)
                    == 0
        });
        let audio = streams
            .iter()
            .find(|stream| stream.get("codec_type").and_then(Value::as_str) == Some("audio"));

        if let Some(stream) = video {
            metadata.width = stream.get("width").and_then(json_i64);
            metadata.height = stream.get("height").and_then(json_i64);
            metadata.video_codec = stream
                .get("codec_name")
                .and_then(Value::as_str)
                .and_then(clean_text);
            metadata.video_codec_long = stream
                .get("codec_long_name")
                .and_then(Value::as_str)
                .and_then(clean_text);
            metadata.video_bitrate = stream.get("bit_rate").and_then(json_i64);
            metadata.frame_rate = stream
                .get("avg_frame_rate")
                .and_then(json_f64)
                .filter(|rate| *rate > 0.0)
                .or_else(|| {
                    stream
                        .get("r_frame_rate")
                        .and_then(json_f64)
                        .filter(|rate| *rate > 0.0)
                });
            metadata.pixel_format = stream
                .get("pix_fmt")
                .and_then(Value::as_str)
                .and_then(clean_text);
            metadata.color_space = stream
                .get("color_space")
                .and_then(Value::as_str)
                .and_then(clean_text);
            metadata.color_transfer = stream
                .get("color_transfer")
                .and_then(Value::as_str)
                .and_then(clean_text);
            metadata.color_primaries = stream
                .get("color_primaries")
                .and_then(Value::as_str)
                .and_then(clean_text);
            metadata.profile = stream
                .get("profile")
                .and_then(Value::as_str)
                .and_then(clean_text);
            metadata.level = stream.get("level").and_then(json_i64);
            metadata.rotation = stream
                .get("side_data_list")
                .and_then(Value::as_array)
                .and_then(|items| {
                    items
                        .iter()
                        .find_map(|item| item.get("rotation").and_then(json_i64))
                })
                .or_else(|| {
                    stream
                        .get("tags")
                        .and_then(Value::as_object)
                        .and_then(|tags| tags.get("rotate"))
                        .and_then(json_i64)
                })
                .map(normalize_rotation);
            if metadata.duration_ms.is_none() {
                metadata.duration_ms = stream
                    .get("duration")
                    .and_then(json_f64)
                    .map(|seconds| (seconds * 1000.0).round() as i64);
            }
        }
        if let Some(stream) = audio {
            metadata.audio_codec = stream
                .get("codec_name")
                .and_then(Value::as_str)
                .and_then(clean_text);
            metadata.audio_codec_long = stream
                .get("codec_long_name")
                .and_then(Value::as_str)
                .and_then(clean_text);
            metadata.audio_bitrate = stream.get("bit_rate").and_then(json_i64);
            metadata.sample_rate = stream.get("sample_rate").and_then(json_i64);
            metadata.channels = stream.get("channels").and_then(json_i64);
            metadata.channel_layout = stream
                .get("channel_layout")
                .and_then(Value::as_str)
                .and_then(clean_text);
            if metadata.duration_ms.is_none() {
                metadata.duration_ms = stream
                    .get("duration")
                    .and_then(json_f64)
                    .map(|seconds| (seconds * 1000.0).round() as i64);
            }
        }
        if metadata.bitrate.is_none() {
            metadata.bitrate = match (metadata.video_bitrate, metadata.audio_bitrate) {
                (Some(video), Some(audio)) => Some(video.saturating_add(audio)),
                (Some(bitrate), None) | (None, Some(bitrate)) => Some(bitrate),
                (None, None) => None,
            };
        }
        if metadata.frame_rate.is_some_and(|rate| !rate.is_finite()) {
            metadata.frame_rate = None;
        }
        if let Some(tags) = format
            .and_then(|item| item.get("tags"))
            .and_then(Value::as_object)
        {
            apply_probe_tags(&mut metadata, tags);
        }
        if let Some(tags) = video
            .and_then(|stream| stream.get("tags"))
            .and_then(Value::as_object)
        {
            apply_probe_tags(&mut metadata, tags);
        }
        if let Some(tags) = audio
            .and_then(|stream| stream.get("tags"))
            .and_then(Value::as_object)
        {
            apply_probe_tags(&mut metadata, tags);
        }
        Ok(Some(MediaProbe {
            width: metadata.width,
            height: metadata.height,
            duration_ms: metadata.duration_ms,
            metadata,
        }))
    }

    async fn run_capture(
        &self,
        program: &Path,
        args: &[OsString],
    ) -> Result<std::process::Output, AppError> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let output = timeout(self.command_timeout, command.output())
            .await
            .map_err(|_| {
                AppError::Internal(format!(
                    "媒体工具 {} 执行超时",
                    program.file_name().unwrap_or_default().to_string_lossy()
                ))
            })?
            .map_err(|error| AppError::Internal(format!("启动媒体工具失败: {error}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let message: String = stderr.chars().take(TOOL_OUTPUT_LIMIT).collect();
            return Err(AppError::BadRequest(format!(
                "{} 执行失败: {}",
                program.file_name().unwrap_or_default().to_string_lossy(),
                message.trim()
            )));
        }
        Ok(output)
    }
}

impl Default for LocalMediaProcessor {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl MediaProcessor for LocalMediaProcessor {
    async fn process(&self, input: MediaProcessInput) -> Result<MediaProcessOutput, AppError> {
        let _permit = self
            .permit
            .acquire()
            .await
            .map_err(|_| AppError::Internal("媒体处理器已关闭".to_string()))?;
        let mime = input.mime_type.to_lowercase();
        if mime.starts_with("image/") || is_heic(&input.name, &input.mime_type) {
            self.process_photo(&input).await
        } else if mime.starts_with("video/") || mime.starts_with("audio/") {
            self.process_video(&input).await
        } else {
            let mut output = MediaProcessOutput::ready();
            let extraction = self
                .extract_metadata(&input.source_path, &input.mime_type)
                .await;
            attach_metadata(&mut output, extraction);
            Ok(output)
        }
    }

    async fn compress_image(
        &self,
        input: MediaCompressionInput,
    ) -> Result<MediaCompressionOutput, AppError> {
        let _permit = self
            .permit
            .acquire()
            .await
            .map_err(|_| AppError::Internal("媒体处理器已关闭".to_string()))?;
        self.compress_to_webp(&input).await
    }
}

async fn is_apng(path: &Path) -> bool {
    let Ok(mut file) = fs::File::open(path).await else {
        return false;
    };
    let mut signature = [0_u8; 8];
    if file.read_exact(&mut signature).await.is_err() || signature != *b"\x89PNG\r\n\x1a\n" {
        return false;
    }
    loop {
        let mut header = [0_u8; 8];
        if file.read_exact(&mut header).await.is_err() {
            return false;
        }
        let length = u32::from_be_bytes(header[..4].try_into().unwrap_or([0; 4])) as i64;
        if &header[4..] == b"acTL" {
            return true;
        }
        if &header[4..] == b"IDAT" {
            return false;
        }
        let next = length.saturating_add(4);
        if file.seek(std::io::SeekFrom::Current(next)).await.is_err() {
            return false;
        }
    }
}

struct MediaProbe {
    width: Option<i64>,
    height: Option<i64>,
    duration_ms: Option<i64>,
    metadata: MediaMetadata,
}

struct MetadataExtraction {
    metadata: MediaMetadata,
    status: String,
    error: Option<String>,
}

enum DecodeError {
    Unavailable(String),
    Failed(String),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(message) | Self::Failed(message) => formatter.write_str(message),
        }
    }
}

fn attach_metadata(output: &mut MediaProcessOutput, extraction: MetadataExtraction) {
    output.metadata = extraction.metadata;
    output.metadata_status = extraction.status;
    output.metadata_error = extraction.error;
}

fn fill_metadata_dimensions(output: &mut MediaProcessOutput) {
    let (Some(width), Some(height)) = (output.width, output.height) else {
        return;
    };
    if output.metadata.width.is_none() {
        output.metadata.width = Some(width);
    }
    if output.metadata.height.is_none() {
        output.metadata.height = Some(height);
    }
    if output.metadata_status == "unsupported" {
        output.metadata_status = "ready".to_string();
    }
}

fn normalize_display_dimensions(metadata: &mut MediaMetadata) {
    let exif_swap = metadata
        .orientation
        .is_some_and(|orientation| (5..=8).contains(&orientation));
    let rotation_swap = metadata
        .rotation
        .is_some_and(|rotation| matches!(rotation, 90 | 270));
    if (exif_swap || rotation_swap)
        && let (Some(width), Some(height)) = (metadata.width, metadata.height)
    {
        metadata.width = Some(height);
        metadata.height = Some(width);
    }
}

fn apply_probe_tags(metadata: &mut MediaMetadata, tags: &Map<String, Value>) {
    for (key, value) in tags {
        let Some(text) = value.as_str().and_then(clean_text) else {
            continue;
        };
        let normalized = key
            .to_ascii_lowercase()
            .replace(['-', '_', ' ', '/', '.'], "");
        match normalized.as_str() {
            "title" => set_text_if_none(&mut metadata.title, text),
            "artist" => set_text_if_none(&mut metadata.artist, text),
            "album" => set_text_if_none(&mut metadata.album, text),
            "albumartist" => set_text_if_none(&mut metadata.album_artist, text),
            "composer" => set_text_if_none(&mut metadata.composer, text),
            "genre" => set_text_if_none(&mut metadata.genre, text),
            "track" => {
                if metadata.track_number.is_none() {
                    metadata.track_number = parse_leading_number(&text);
                }
            }
            "disc" | "discnumber" => {
                if metadata.disc_number.is_none() {
                    metadata.disc_number = parse_leading_number(&text);
                }
            }
            "make" => set_text_if_none(&mut metadata.make, text),
            "model" => set_text_if_none(&mut metadata.model, text),
            "author" | "creator" => set_text_if_none(&mut metadata.creator, text),
            "software" | "encoder" => set_text_if_none(&mut metadata.software, text),
            "copyright" => set_text_if_none(&mut metadata.copyright, text),
            "comment" | "description" => set_text_if_none(&mut metadata.comment, text),
            key if key.contains("creationdate") || key.contains("creationtime") => {
                apply_capture_time_text(metadata, &text);
            }
            key if key.contains("locationiso6709") || key == "location" => {
                apply_gps_text(metadata, &text);
            }
            _ => {
                let value: String = text.chars().take(2048).collect();
                metadata
                    .extra
                    .entry(key.clone())
                    .or_insert(Value::String(value));
            }
        }
    }
}

fn set_text_if_none(slot: &mut Option<String>, value: String) {
    if slot.is_none() {
        *slot = Some(value);
    }
}

fn parse_leading_number(value: &str) -> Option<i64> {
    let digits: String = value
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

fn json_i64(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| {
        value
            .as_str()
            .and_then(|text| text.trim().parse::<i64>().ok())
    })
}

fn json_f64(value: &Value) -> Option<f64> {
    if let Some(number) = value.as_f64() {
        return number.is_finite().then_some(number);
    }
    let text = value.as_str()?.trim();
    if let Some((numerator, denominator)) = text.split_once('/') {
        let numerator = numerator.trim().parse::<f64>().ok()?;
        let denominator = denominator.trim().parse::<f64>().ok()?;
        if denominator == 0.0 {
            return None;
        }
        let result = numerator / denominator;
        return result.is_finite().then_some(result);
    }
    text.parse::<f64>().ok().filter(|result| result.is_finite())
}

fn normalize_rotation(rotation: i64) -> i64 {
    rotation.rem_euclid(360)
}

fn image_format_label(path: &Path, mime_type: &str) -> Option<String> {
    let extension = path.extension().and_then(|value| value.to_str());
    let label = match extension.map(str::to_ascii_lowercase).as_deref() {
        Some("jpg" | "jpeg" | "jpe") => "JPEG",
        Some("heic") => "HEIC",
        Some("heif") => "HEIF",
        Some("png") => "PNG",
        Some("webp") => "WEBP",
        Some("avif") => "AVIF",
        Some("gif") => "GIF",
        Some("tif" | "tiff") => "TIFF",
        Some("dng") => "DNG",
        Some("cr3") => "CR3",
        Some("raf") => "RAF",
        Some("heics") => "HEIC",
        _ => match mime_type.to_lowercase().as_str() {
            "image/jpeg" | "image/jpg" => "JPEG",
            "image/heic" => "HEIC",
            "image/heif" => "HEIF",
            "image/png" => "PNG",
            "image/webp" => "WEBP",
            "image/avif" => "AVIF",
            "image/gif" => "GIF",
            "image/tiff" => "TIFF",
            _ => return None,
        },
    };
    Some(label.to_string())
}

fn find_tool(env_name: &str, binary: &str) -> Option<PathBuf> {
    if let Ok(value) = std::env::var(env_name)
        && !value.trim().is_empty()
    {
        return Some(PathBuf::from(value));
    }
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn is_heic(name: &str, mime: &str) -> bool {
    matches!(mime.to_lowercase().as_str(), "image/heic" | "image/heif")
        || name.to_lowercase().ends_with(".heic")
        || name.to_lowercase().ends_with(".heif")
}

fn browser_native_image(mime: &str) -> bool {
    matches!(
        mime.to_lowercase().as_str(),
        "image/jpeg"
            | "image/jpg"
            | "image/png"
            | "image/webp"
            | "image/gif"
            | "image/avif"
            | "image/svg+xml"
    )
}

fn fit_within(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    if width <= max_edge && height <= max_edge {
        return (width, height);
    }
    let scale = max_edge as f64 / width.max(height) as f64;
    (
        (width as f64 * scale).round().max(1.0) as u32,
        (height as f64 * scale).round().max(1.0) as u32,
    )
}

fn property_value(text: &str, key: &str) -> Option<u32> {
    text.lines()
        .find_map(|line| line.trim().strip_prefix(key))
        .and_then(|value| value.trim().strip_prefix(':').map(str::trim))
        .and_then(|value| value.parse::<u32>().ok())
}

async fn file_exists(path: &Path) -> bool {
    fs::metadata(path).await.is_ok()
}

async fn file_within_limit(path: &Path, limit: u64) -> Result<bool, AppError> {
    let metadata = fs::metadata(path)
        .await
        .map_err(|error| AppError::Internal(format!("读取媒体输出文件失败: {error}")))?;
    Ok(metadata.len() > 0 && metadata.len() <= limit)
}

async fn extract_embedded_motion(
    source: &Path,
    work_dir: &Path,
) -> Result<Option<PathBuf>, AppError> {
    let metadata = fs::metadata(source)
        .await
        .map_err(|error| AppError::Internal(format!("读取图片文件失败: {error}")))?;
    let length = metadata.len();
    if length < 4096 {
        return Ok(None);
    }
    let head_len = length.min(2 * 1024 * 1024);
    let tail_len = length.min(32 * 1024 * 1024);
    let mut file = fs::File::open(source)
        .await
        .map_err(|error| AppError::Internal(format!("打开图片文件失败: {error}")))?;
    let mut head = vec![0_u8; usize::try_from(head_len).unwrap_or(2 * 1024 * 1024)];
    file.read_exact(&mut head).await.map_err(io_error)?;
    if tail_len == head_len && tail_len > 0 {
        let text = String::from_utf8_lossy(&head);
        let metadata = parse_motion_metadata(&text);
        if let Some(start) = locate_motion_start(&mut file, length, &head, &metadata).await? {
            let target = work_dir.join("embedded-motion.mp4");
            copy_range(&mut file, start, length, &target).await?;
            return Ok(Some(target));
        }
        return Ok(None);
    }
    file.seek(std::io::SeekFrom::Start(length - tail_len))
        .await
        .map_err(io_error)?;
    let mut tail = vec![0_u8; usize::try_from(tail_len).unwrap_or(32 * 1024 * 1024)];
    file.read_exact(&mut tail).await.map_err(io_error)?;
    let head_text = String::from_utf8_lossy(&head);
    let tail_text = String::from_utf8_lossy(&tail);
    let metadata = parse_motion_metadata(&format!("{head_text}\n{tail_text}"));
    if let Some(start) = locate_motion_start(&mut file, length, &tail, &metadata).await? {
        let target = work_dir.join("embedded-motion.mp4");
        copy_range(&mut file, start, length, &target).await?;
        return Ok(Some(target));
    }
    Ok(None)
}

#[derive(Default)]
struct MotionMetadata {
    offset: Option<u64>,
    flagged: bool,
}

fn parse_motion_metadata(text: &str) -> MotionMetadata {
    let offset = find_xml_number(text, "MicroVideoOffset");
    let flagged = text.contains("MotionPhoto")
        || text.contains("MicroVideoOffset")
        || text.contains("GCamera:MicroVideo");
    MotionMetadata { offset, flagged }
}

fn find_xml_number(text: &str, key: &str) -> Option<u64> {
    let mut rest = text;
    while let Some(index) = rest.find(key) {
        let after = &rest[index + key.len()..];
        let after = after.trim_start();
        if let Some(after) = after.strip_prefix('=') {
            let after = after.trim_start().trim_start_matches(['"', '\'']);
            let digits: String = after
                .chars()
                .take_while(|character| character.is_ascii_digit())
                .collect();
            if let Ok(value) = digits.parse::<u64>() {
                return Some(value);
            }
        }
        rest = &after[after.len().min(1)..];
    }
    None
}

async fn locate_motion_start(
    file: &mut fs::File,
    length: u64,
    tail: &[u8],
    metadata: &MotionMetadata,
) -> Result<Option<u64>, AppError> {
    let tail_start = length.saturating_sub(tail.len() as u64);
    if metadata.flagged {
        if let Some(offset) = metadata.offset
            && offset > 8
            && offset < length
        {
            let candidate = length - offset;
            if let Some(start) = validate_ftyp(file, candidate, length).await? {
                return Ok(Some(start));
            }
        }
        for position in (4..tail.len().saturating_sub(3)).rev() {
            if &tail[position..position + 4] == b"ftyp" {
                let candidate = tail_start + position as u64 - 4;
                let size = be_u32(&tail[position - 4..position]) as u64;
                if size >= 12 && candidate.saturating_add(size) <= length.saturating_add(8) {
                    return Ok(Some(candidate));
                }
            }
        }
    }
    Ok(None)
}

async fn validate_ftyp(
    file: &mut fs::File,
    candidate: u64,
    length: u64,
) -> Result<Option<u64>, AppError> {
    if candidate + 16 > length {
        return Ok(None);
    }
    file.seek(std::io::SeekFrom::Start(candidate))
        .await
        .map_err(io_error)?;
    let mut header = [0_u8; 64];
    let count = file.read(&mut header).await.map_err(io_error)?;
    for position in 0..count.saturating_sub(3) {
        if &header[position..position + 4] == b"ftyp" {
            if position >= 4 {
                return Ok(Some(candidate + position as u64 - 4));
            }
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

fn be_u32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

async fn copy_range(
    file: &mut fs::File,
    start: u64,
    end: u64,
    target: &Path,
) -> Result<(), AppError> {
    file.seek(std::io::SeekFrom::Start(start))
        .await
        .map_err(io_error)?;
    let mut output = fs::File::create(target).await.map_err(io_error)?;
    let mut remaining = end.saturating_sub(start);
    let mut buffer = vec![0_u8; 1024 * 1024];
    while remaining > 0 {
        let want = usize::try_from(remaining.min(buffer.len() as u64)).unwrap_or(buffer.len());
        let count = file.read(&mut buffer[..want]).await.map_err(io_error)?;
        if count == 0 {
            break;
        }
        output.write_all(&buffer[..count]).await.map_err(io_error)?;
        remaining -= count as u64;
    }
    output.flush().await.map_err(io_error)?;
    Ok(())
}

fn io_error(error: std::io::Error) -> AppError {
    AppError::Internal(format!("媒体处理 I/O 失败: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_android_micro_video_offset() {
        let metadata = parse_motion_metadata(
            r#"<GCamera:MicroVideoOffset="204800"/><GCamera:MotionPhoto="1"/>"#,
        );
        assert_eq!(metadata.offset, Some(204800));
        assert!(metadata.flagged);
    }

    #[test]
    fn parses_unquoted_offset() {
        let metadata = parse_motion_metadata("Camera:MicroVideoOffset=987654");
        assert_eq!(metadata.offset, Some(987654));
        assert!(metadata.flagged);
    }

    #[test]
    fn computes_fitted_dimensions_without_upscaling() {
        assert_eq!(fit_within(4000, 3000, 2048), (2048, 1536));
        assert_eq!(fit_within(320, 240, 512), (320, 240));
    }

    #[test]
    fn image_derivatives_define_expected_profiles() {
        assert_eq!(
            IMAGE_DERIVATIVES,
            &[("preview_web", 2048), ("thumb_md", 1024), ("thumb_sm", 512)]
        );
    }

    #[test]
    fn maps_container_music_and_location_tags() {
        let value: Value = serde_json::from_str(
            r#"{
                "title": "夜航",
                "artist": "林间电台",
                "album": "城市回声",
                "album_artist": "群星",
                "composer": "测试作曲",
                "genre": "Electronic",
                "track": "3/12",
                "disc": "1/2",
                "creation_time": "2026-02-03T04:05:06Z",
                "com.apple.quicktime.location.ISO6709": "+31.23676+121.48244+0123.4/",
                "encoder": "Lavf",
                "label": "rdrive-test"
            }"#,
        )
        .unwrap();
        let mut metadata = MediaMetadata::default();
        apply_probe_tags(&mut metadata, value.as_object().unwrap());

        assert_eq!(metadata.title.as_deref(), Some("夜航"));
        assert_eq!(metadata.artist.as_deref(), Some("林间电台"));
        assert_eq!(metadata.album.as_deref(), Some("城市回声"));
        assert_eq!(metadata.album_artist.as_deref(), Some("群星"));
        assert_eq!(metadata.composer.as_deref(), Some("测试作曲"));
        assert_eq!(metadata.genre.as_deref(), Some("Electronic"));
        assert_eq!(metadata.track_number, Some(3));
        assert_eq!(metadata.disc_number, Some(1));
        assert_eq!(metadata.software.as_deref(), Some("Lavf"));
        assert_eq!(metadata.timezone.as_deref(), Some("+00:00"));
        assert_eq!(metadata.latitude.unwrap().round(), 31.0);
        assert!(metadata.extra.contains_key("label"));
    }

    #[test]
    fn parses_rational_frame_rates() {
        assert!(
            (json_f64(&Value::String("30000/1001".to_string())).unwrap() - 29.970_03).abs() < 0.001
        );
        assert_eq!(json_f64(&Value::String("0/0".to_string())), None);
        assert_eq!(normalize_rotation(-90), 270);
    }
}
