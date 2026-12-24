use std::path::Path;

use chrono::{DateTime, Datelike, FixedOffset, NaiveDateTime, TimeZone, Utc};
use nom_exif::{
    EntryValue, Error as NomExifError, Exif, ExifDateTime, ExifTag, GPSInfo, IfdIndex, TrackInfo,
    TrackInfoTag, read_exif, read_track,
};
use rdrive_domain::MediaMetadata;

pub(crate) struct EmbeddedMetadata {
    pub metadata: MediaMetadata,
    pub error: Option<String>,
}

pub(crate) fn extract_embedded_metadata(path: &Path, mime_type: &str) -> EmbeddedMetadata {
    let mut metadata = MediaMetadata::default();
    let mut error = None;
    let mime = mime_type.to_lowercase();
    if mime.starts_with("video/") || mime.starts_with("audio/") {
        match read_track(path) {
            Ok(track) => apply_track(&mut metadata, &track),
            Err(cause) => error = metadata_parse_error(cause),
        }
    } else {
        match read_exif(path) {
            Ok(exif) => apply_exif(&mut metadata, &exif),
            Err(cause) => error = metadata_parse_error(cause),
        }
    }
    EmbeddedMetadata { metadata, error }
}

fn metadata_parse_error(error: NomExifError) -> Option<String> {
    match error {
        NomExifError::UnsupportedFormat
        | NomExifError::ExifNotFound
        | NomExifError::TrackNotFound => None,
        other => Some(format!("内嵌元数据解析失败: {other}")),
    }
}

fn apply_exif(metadata: &mut MediaMetadata, exif: &Exif) {
    metadata.width =
        exif_i64(exif, ExifTag::ImageWidth).or_else(|| exif_i64(exif, ExifTag::ExifImageWidth));
    metadata.height =
        exif_i64(exif, ExifTag::ImageHeight).or_else(|| exif_i64(exif, ExifTag::ExifImageHeight));
    metadata.make = exif_text(exif, ExifTag::Make);
    metadata.model = exif_text(exif, ExifTag::Model);
    metadata.lens_make = exif_text(exif, ExifTag::LensMake);
    metadata.lens_model = exif_text(exif, ExifTag::LensModel);
    metadata.lens_serial = exif_text(exif, ExifTag::LensSerialNumber);
    metadata.camera_serial = exif_text(exif, ExifTag::CameraSerialNumber);
    metadata.creator = exif
        .get_by_code(IfdIndex::MAIN, 0x013b)
        .and_then(EntryValue::as_str)
        .and_then(clean_text);
    metadata.copyright = exif_text(exif, ExifTag::Copyright);
    metadata.software = exif_text(exif, ExifTag::Software);
    metadata.description = exif_text(exif, ExifTag::ImageDescription);
    metadata.comment = exif_text(exif, ExifTag::UserComment);
    metadata.orientation = exif_i64(exif, ExifTag::Orientation);
    metadata.iso = exif_i64(exif, ExifTag::ISOSpeedRatings);
    metadata.f_number = finite(exif_f64(exif, ExifTag::FNumber));
    metadata.focal_length_mm = finite(exif_f64(exif, ExifTag::FocalLength));
    metadata.focal_length_35mm = exif_i64(exif, ExifTag::FocalLengthIn35mmFilm);
    metadata.exposure_bias_ev = finite(exif_f64(exif, ExifTag::ExposureBiasValue));
    metadata.flash = exif_i64(exif, ExifTag::Flash)
        .and_then(flash_label)
        .map(str::to_string);
    metadata.metering_mode = exif_i64(exif, ExifTag::MeteringMode)
        .and_then(metering_label)
        .map(str::to_string);
    metadata.white_balance = exif_i64(exif, ExifTag::WhiteBalanceMode)
        .and_then(white_balance_label)
        .map(str::to_string);
    metadata.exposure_program = exif_i64(exif, ExifTag::ExposureProgram)
        .and_then(exposure_program_label)
        .map(str::to_string);

    if let Some(seconds) = finite(exif_f64(exif, ExifTag::ExposureTime)) {
        metadata.exposure_time_seconds = Some(seconds);
        metadata.exposure_time_text = Some(format_shutter_speed(seconds));
    } else if let Some(shutter) = exif
        .get(ExifTag::ShutterSpeedValue)
        .and_then(EntryValue::try_as_float)
        .filter(|value| value.is_finite())
    {
        let seconds = 2_f64.powf(-shutter);
        metadata.exposure_time_seconds = Some(seconds);
        metadata.exposure_time_text = Some(format_shutter_speed(seconds));
    }

    let timezone_offset = exif
        .get(ExifTag::OffsetTimeOriginal)
        .or_else(|| exif.get(ExifTag::OffsetTime))
        .and_then(EntryValue::as_str)
        .and_then(parse_offset);
    if let Some(value) = exif
        .get(ExifTag::DateTimeOriginal)
        .or_else(|| exif.get(ExifTag::CreateDate))
        .and_then(EntryValue::as_datetime)
    {
        apply_exif_datetime(metadata, value, timezone_offset);
    }

    if let Some(gps) = exif.gps_info() {
        apply_gps(metadata, gps);
    }
}

fn apply_track(metadata: &mut MediaMetadata, track: &TrackInfo) {
    metadata.make = track_text(track, TrackInfoTag::Make);
    metadata.model = track_text(track, TrackInfoTag::Model);
    metadata.software = track_text(track, TrackInfoTag::Software);
    metadata.creator = track_text(track, TrackInfoTag::Author);
    metadata.duration_ms = track
        .get(TrackInfoTag::DurationMs)
        .and_then(EntryValue::try_as_integer);
    metadata.width = track
        .get(TrackInfoTag::Width)
        .and_then(EntryValue::try_as_integer);
    metadata.height = track
        .get(TrackInfoTag::Height)
        .and_then(EntryValue::try_as_integer);
    if let Some(value) = track
        .get(TrackInfoTag::CreateDate)
        .and_then(EntryValue::as_datetime)
    {
        apply_exif_datetime(metadata, value, None);
    }
    if let Some(gps) = track.gps_info() {
        apply_gps(metadata, gps);
    }
}

fn apply_exif_datetime(
    metadata: &mut MediaMetadata,
    value: ExifDateTime,
    fallback_offset: Option<FixedOffset>,
) {
    let local = value.into_naive();
    let (utc, timezone) = if let Some(aware) = value.aware() {
        (
            Some(aware.with_timezone(&Utc)),
            Some(aware.offset().to_string()),
        )
    } else if let Some(offset) = fallback_offset {
        (
            local
                .and_local_timezone(offset)
                .single()
                .map(|value| value.with_timezone(&Utc))
                .or_else(|| {
                    local
                        .and_utc()
                        .checked_sub_signed(chrono::Duration::seconds(i64::from(
                            offset.local_minus_utc(),
                        )))
                }),
            Some(offset.to_string()),
        )
    } else {
        (Some(Utc.from_utc_datetime(&local)), None)
    };
    if !utc.as_ref().is_some_and(plausible_capture_time) {
        return;
    }
    metadata.captured_at_local = Some(local.format("%Y-%m-%d %H:%M:%S").to_string());
    metadata.captured_at = utc;
    metadata.timezone = timezone;
}

pub(crate) fn apply_capture_time_text(metadata: &mut MediaMetadata, raw: &str) {
    let value = raw.trim();
    if value.is_empty() || metadata.captured_at.is_some() {
        return;
    }
    if let Ok(aware) = DateTime::parse_from_rfc3339(value) {
        let utc = aware.with_timezone(&Utc);
        if !plausible_capture_time(&utc) {
            return;
        }
        metadata.captured_at_local =
            Some(aware.naive_local().format("%Y-%m-%d %H:%M:%S").to_string());
        metadata.captured_at = Some(utc);
        metadata.timezone = Some(aware.offset().to_string());
        return;
    }
    let formats = [
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
    ];
    for format in formats {
        if let Ok(aware) = DateTime::parse_from_str(value, format) {
            let utc = aware.with_timezone(&Utc);
            if !plausible_capture_time(&utc) {
                return;
            }
            metadata.captured_at_local =
                Some(aware.naive_local().format("%Y-%m-%d %H:%M:%S").to_string());
            metadata.captured_at = Some(utc);
            metadata.timezone = Some(aware.offset().to_string());
            return;
        }
        if let Ok(naive) = NaiveDateTime::parse_from_str(value, format) {
            let utc = Utc.from_utc_datetime(&naive);
            if !plausible_capture_time(&utc) {
                return;
            }
            metadata.captured_at_local = Some(naive.format("%Y-%m-%d %H:%M:%S").to_string());
            metadata.captured_at = Some(utc);
            return;
        }
    }
}

fn plausible_capture_time(value: &DateTime<Utc>) -> bool {
    let year = value.year();
    (1905..=Utc::now().year() + 1).contains(&year)
}

fn apply_gps(metadata: &mut MediaMetadata, gps: &GPSInfo) {
    let latitude = gps.latitude_decimal().filter(|value| value.is_finite());
    let longitude = gps.longitude_decimal().filter(|value| value.is_finite());
    let (Some(latitude), Some(longitude)) = (latitude, longitude) else {
        return;
    };
    if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
        return;
    }
    metadata.latitude = Some(round_number(latitude, 7));
    metadata.longitude = Some(round_number(longitude, 7));
    metadata.altitude_m = gps
        .altitude_meters()
        .filter(|value| value.is_finite())
        .map(|value| round_number(value, 2));
    metadata.gps_iso6709 = Some(gps.to_iso6709());
}

pub(crate) fn apply_gps_text(metadata: &mut MediaMetadata, raw: &str) {
    if metadata.latitude.is_some() {
        return;
    }
    if let Ok(gps) = raw.trim().parse::<GPSInfo>() {
        apply_gps(metadata, &gps);
    }
}

fn exif_text(exif: &Exif, tag: ExifTag) -> Option<String> {
    exif.get(tag)
        .and_then(EntryValue::as_str)
        .and_then(clean_text)
}

fn exif_i64(exif: &Exif, tag: ExifTag) -> Option<i64> {
    let value = exif.get(tag)?;
    value.try_as_integer().or_else(|| {
        value
            .try_as_float()
            .filter(|v| v.is_finite())
            .map(|v| v.round() as i64)
    })
}

fn exif_f64(exif: &Exif, tag: ExifTag) -> Option<f64> {
    exif.get(tag).and_then(EntryValue::try_as_float)
}

fn track_text(track: &TrackInfo, tag: TrackInfoTag) -> Option<String> {
    track
        .get(tag)
        .and_then(EntryValue::as_str)
        .and_then(clean_text)
}

pub(crate) fn clean_text(value: &str) -> Option<String> {
    let trimmed =
        value.trim_matches(|character: char| character.is_whitespace() || character == '\0');
    if trimmed.is_empty() {
        return None;
    }
    let cleaned: String = trimmed
        .chars()
        .filter(|character| !character.is_control() || matches!(character, '\n' | '\t'))
        .take(1024)
        .collect();
    let cleaned = cleaned.trim();
    (!cleaned.is_empty()).then(|| cleaned.to_string())
}

fn parse_offset(value: &str) -> Option<FixedOffset> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    DateTime::parse_from_str(
        &format!("2000-01-01T00:00:00{trimmed}"),
        "%Y-%m-%dT%H:%M:%S%:z",
    )
    .ok()
    .map(|value| *value.offset())
}

fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite())
}

fn round_number(value: f64, digits: i32) -> f64 {
    let factor = 10_f64.powi(digits);
    (value * factor).round() / factor
}

fn format_shutter_speed(seconds: f64) -> String {
    if seconds <= 0.0 {
        return "0 s".to_string();
    }
    if seconds >= 1.0 {
        let text = format!("{seconds:.1}");
        return format!("{} s", text.trim_end_matches(".0"));
    }
    let denominator = (1.0 / seconds).round().max(1.0) as i64;
    format!("1/{denominator} s")
}

fn flash_label(value: i64) -> Option<&'static str> {
    Some(match value {
        0x00 => "未闪光",
        0x01 => "闪光",
        0x05 => "闪光，未检测到回光",
        0x07 => "闪光，检测到回光",
        0x08 => "开启，未闪光",
        0x09 => "强制闪光",
        0x10 => "关闭闪光",
        0x18 => "自动，未闪光",
        0x19 => "自动闪光",
        0x1d => "自动闪光，未检测到回光",
        0x1f => "自动闪光，检测到回光",
        0x20 => "无闪光功能",
        0x41 => "红眼抑制闪光",
        0x45 => "红眼抑制闪光，未检测到回光",
        0x47 => "红眼抑制闪光，检测到回光",
        0x49 => "强制红眼抑制闪光",
        0x4d => "自动红眼抑制闪光",
        0x4f => "自动红眼抑制闪光，检测到回光",
        0x50 => "关闭红眼抑制",
        0x58 => "自动，关闭红眼抑制",
        0x59 => "自动红眼抑制闪光",
        0x5d => "自动红眼抑制闪光，未检测到回光",
        0x5f => "自动红眼抑制闪光，检测到回光",
        _ => return None,
    })
}

fn metering_label(value: i64) -> Option<&'static str> {
    Some(match value {
        0 => "未知",
        1 => "平均测光",
        2 => "中央重点测光",
        3 => "点测光",
        4 => "多点测光",
        5 => "评价测光",
        6 => "局部测光",
        255 => "其他",
        _ => return None,
    })
}

fn white_balance_label(value: i64) -> Option<&'static str> {
    Some(match value {
        0 => "自动",
        1 => "手动",
        _ => return None,
    })
}

fn exposure_program_label(value: i64) -> Option<&'static str> {
    Some(match value {
        0 => "未定义",
        1 => "手动",
        2 => "标准",
        3 => "光圈优先",
        4 => "快门优先",
        5 => "创意模式",
        6 => "运动模式",
        7 => "人像模式",
        8 => "风景模式",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_exif_camera_capture_and_gps_metadata() {
        let encoded: String = include_str!("../tests/fixtures/exif-meta.jpg.hex")
            .split_whitespace()
            .collect();
        let bytes = hex::decode(encoded).expect("fixture hex");
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("meta.jpg");
        std::fs::write(&path, bytes).expect("write fixture");

        let extracted = extract_embedded_metadata(&path, "image/jpeg");
        assert!(extracted.error.is_none(), "{:?}", extracted.error);
        let metadata = extracted.metadata;

        assert_eq!(metadata.make.as_deref(), Some("Apple"));
        assert_eq!(metadata.model.as_deref(), Some("iPhone 15 Pro"));
        assert_eq!(metadata.creator.as_deref(), Some("Test Creator"));
        assert_eq!(metadata.copyright.as_deref(), Some("Copyright RDrive"));
        assert_eq!(
            metadata.lens_model.as_deref(),
            Some("iPhone 15 Pro back triple camera 6.765mm f/1.78")
        );
        assert_eq!(metadata.iso, Some(64));
        assert_eq!(metadata.focal_length_35mm, Some(24));
        assert_eq!(metadata.flash.as_deref(), Some("关闭闪光"));
        assert_eq!(metadata.metering_mode.as_deref(), Some("评价测光"));
        assert_eq!(metadata.white_balance.as_deref(), Some("自动"));
        assert_eq!(metadata.exposure_time_text.as_deref(), Some("1/250 s"));
        assert!((metadata.f_number.unwrap() - 1.8).abs() < 0.001);
        assert!((metadata.focal_length_mm.unwrap() - 6.99).abs() < 0.001);
        assert!((metadata.altitude_m.unwrap() - 123.4).abs() < 0.01);
        assert_eq!(metadata.timezone.as_deref(), Some("+08:00"));
        assert_eq!(
            metadata.captured_at_local.as_deref(),
            Some("2026-03-18 09:42:11")
        );
        assert_eq!(
            metadata.captured_at.unwrap().to_rfc3339(),
            "2026-03-18T01:42:11+00:00"
        );
        assert!((metadata.latitude.unwrap() - 31.236_761).abs() < 0.000_01);
        assert!((metadata.longitude.unwrap() - 121.482_439).abs() < 0.000_01);
        assert!(metadata.gps_iso6709.is_some());
    }

    #[test]
    fn parses_capture_timestamp_variants_without_losing_local_time() {
        let mut metadata = MediaMetadata::default();
        apply_capture_time_text(&mut metadata, "2026-01-02T03:04:05.123+08:00");
        assert_eq!(
            metadata.captured_at_local.as_deref(),
            Some("2026-01-02 03:04:05")
        );
        assert_eq!(metadata.timezone.as_deref(), Some("+08:00"));
        assert_eq!(
            metadata.captured_at.unwrap().to_rfc3339(),
            "2026-01-01T19:04:05.123+00:00"
        );

        let mut music = MediaMetadata::default();
        apply_capture_time_text(&mut music, "2025-12-31 22:15:00");
        assert_eq!(
            music.captured_at_local.as_deref(),
            Some("2025-12-31 22:15:00")
        );
        assert_eq!(
            music.captured_at.unwrap().to_rfc3339(),
            "2025-12-31T22:15:00+00:00"
        );

        let mut quicktime_epoch = MediaMetadata::default();
        apply_capture_time_text(&mut quicktime_epoch, "1904-01-01T00:00:00Z");
        assert!(quicktime_epoch.captured_at.is_none());
        assert!(quicktime_epoch.captured_at_local.is_none());
    }
}
