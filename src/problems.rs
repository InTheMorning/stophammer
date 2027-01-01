//! Stored warning texts and their problem kinds (ADR 0129).

use crate::ingest::IngestDateWarning;

pub(crate) const KINDS: [&str; 9] = [
    "waiting_link",
    "non_web_url",
    "move_refused",
    "live_item_dropped",
    "video_enclosure",
    "ingest_warning",
    "source_gone",
    "source_refused",
    "incorrect_date",
];

pub(crate) fn non_web_url(field: &str) -> String {
    format!("non-web URL in {field}")
}

pub(crate) fn refused_move_warning(target_url: &str) -> String {
    format!("move to {target_url} refused: the record left that URL (ADR 0083)")
}

pub(crate) fn moved(source: &str, target: &str, trigger: &str) -> String {
    format!("moved from {source} to {target} (ADR 0052 {trigger})")
}

pub(crate) fn guid_changed(old: &str, new: &str) -> String {
    format!("GUID changed from {old} to {new} (ADR 0106)")
}

pub(crate) fn video_enclosure(guid: &str, mime: &str) -> String {
    format!("track '{guid}' has video enclosure type '{mime}'")
}

pub(crate) fn live_values_cut(guid: &str, kept: usize) -> String {
    format!("live item {guid}: kept the first {kept} live values (ADR 0125 section 2)")
}

#[derive(Clone, Copy)]
pub(crate) enum DateLocation<'a> {
    Channel,
    Track(&'a str),
    LiveItem(&'a str),
}

const DATE_START: &str = "incorrect date (";
const DATE_END: &str = " (ADR 0138)";

pub(crate) fn incorrect_date(warning: &IngestDateWarning, location: DateLocation<'_>) -> String {
    let place = match location {
        DateLocation::Channel => "the channel".into(),
        DateLocation::Track(guid) => format!("track {}", json_string(guid)),
        DateLocation::LiveItem(guid) => format!("live item {}", json_string(guid)),
    };
    let field = date_label(&warning.field);
    let fault = date_label(&warning.fault);
    let end = warning
        .text
        .char_indices()
        .nth(100)
        .map_or(warning.text.len(), |(i, _)| i);
    let value = json_string(&warning.text[..end]);
    let detail = date_detail(&warning.fault);
    format!("{DATE_START}{fault}) in {field} of {place}: {value} {detail}{DATE_END}")
}

fn date_detail(fault: &str) -> &'static str {
    match fault {
        "incorrect_weekday" => "has an incorrect day of the week. The index ignored the day name",
        "missing_time_zone" => "has no time zone, the index read the time as UTC",
        "not_rfc822" => "does not use the RFC 822 form. The index read the time",
        "unreadable" => "has a date that the index could not read",
        _ => "has a date fault",
    }
}

fn json_string(text: &str) -> String {
    serde_json::to_string(text).expect("a string serializes as JSON")
}

fn is_date_label(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn date_label(text: &str) -> std::borrow::Cow<'_, str> {
    if is_date_label(text) {
        text.into()
    } else {
        json_string(text).into()
    }
}

fn read_json_string(text: &str) -> Option<(String, &str)> {
    if !text.starts_with('"') {
        return None;
    }
    let mut stream = serde_json::Deserializer::from_str(text).into_iter::<String>();
    let value = stream.next()?.ok()?;
    Some((value, &text[stream.byte_offset()..]))
}

fn read_date_label<'a>(text: &'a str, separator: &str) -> Option<(String, &'a str)> {
    if text.starts_with('"') {
        let (value, rest) = read_json_string(text)?;
        Some((value, rest.strip_prefix(separator)?))
    } else {
        let (value, rest) = text.split_once(separator)?;
        is_date_label(value).then(|| (value.into(), rest))
    }
}

fn classify_date(text: &str) -> Option<WarningKind> {
    let body = text.strip_prefix(DATE_START)?.strip_suffix(DATE_END)?;
    let (reason, body) = read_date_label(body, ") in ")?;
    let (field, body) = read_date_label(body, " of ")?;
    let (track_guid, live_item_guid, value) = if let Some(body) = body.strip_prefix("track ") {
        let (guid, rest) = read_json_string(body)?;
        (Some(guid), None, rest.strip_prefix(": ")?)
    } else if let Some(body) = body.strip_prefix("live item ") {
        let (guid, rest) = read_json_string(body)?;
        (None, Some(guid), rest.strip_prefix(": ")?)
    } else {
        (None, None, body.strip_prefix("the channel: ")?)
    };
    let (_, rest) = read_json_string(value)?;
    if rest.strip_prefix(' ')? != date_detail(&reason) {
        return None;
    }
    Some(WarningKind {
        kind: KINDS[8],
        field: Some(field),
        track_guid,
        live_item_guid,
        reason: Some(reason),
        ..WarningKind::default()
    })
}

const LIVE_END: &str = " (ADR 0064 section 4)";
const LIVE_REASONS: [(&str, &str); 3] = [
    (
        "no_relay_or_window",
        ": no relay link and no start/end window of at most 6 hours",
    ),
    ("too_many_active", ": more than 10 pending or live items"),
    ("too_many_ended", ": more than 10 ended items"),
];

pub(crate) fn live_dropped(guid: &str, reason: &str, status: &str) -> String {
    if reason == "duplicate_guid" {
        return format!("dropped duplicate live_item_guid {guid}{LIVE_END}");
    }
    let suffix = if reason == "unknown_status" {
        format!(": unknown status {status}")
    } else {
        LIVE_REASONS
            .iter()
            .find(|(key, _)| *key == reason)
            .expect("known live drop reason")
            .1
            .to_string()
    };
    format!("dropped live item {guid}{suffix}{LIVE_END}")
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct WarningKind {
    pub kind: &'static str,
    pub field: Option<String>,
    pub target_url: Option<String>,
    pub track_guid: Option<String>,
    pub live_item_guid: Option<String>,
    pub reason: Option<String>,
}

pub(crate) fn classify(text: &str) -> Option<WarningKind> {
    if text.starts_with("moved from ") || text.starts_with("GUID changed from ") {
        return None;
    }
    if let Some(date) = classify_date(text) {
        return Some(date);
    }
    let mut result = WarningKind {
        kind: KINDS[5],
        ..WarningKind::default()
    };
    if let Some(field) = text.strip_prefix("non-web URL in ") {
        result.kind = KINDS[1];
        result.field = Some(field.into());
    } else if let Some(target) = text
        .strip_prefix("move to ")
        .and_then(|s| s.strip_suffix(" refused: the record left that URL (ADR 0083)"))
    {
        result.kind = KINDS[2];
        result.target_url = Some(target.into());
    } else if text.starts_with("[enclosure_type] track '")
        && text.ends_with('\'')
        && text.contains("' has video enclosure type '")
    {
        result.kind = KINDS[4];
    } else if let Some(body) = text.strip_suffix(LIVE_END) {
        // A GUID and a status are free text of the feed. When the text has
        // more than one reading, the kind stays `ingest_warning`.
        const UNKNOWN: &str = ": unknown status ";
        let live = if let Some(guid) = body.strip_prefix("dropped duplicate live_item_guid ") {
            Some((guid, "duplicate_guid"))
        } else if let Some(body) = body.strip_prefix("dropped live item ") {
            let mut readings: Vec<(&str, &str)> = LIVE_REASONS
                .iter()
                .filter_map(|(reason, suffix)| {
                    body.strip_suffix(suffix).map(|guid| (guid, *reason))
                })
                .collect();
            match body.matches(UNKNOWN).count() {
                0 => {}
                1 => readings.extend(
                    body.split_once(UNKNOWN)
                        .map(|(guid, _)| (guid, "unknown_status")),
                ),
                _ => readings.clear(),
            }
            if readings.len() == 1 {
                readings.pop()
            } else {
                None
            }
        } else {
            None
        };
        if let Some((guid, reason)) = live {
            result.kind = KINDS[3];
            result.live_item_guid = Some(guid.into());
            result.reason = Some(reason.into());
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_malformed_date_warning_keeps_the_general_kind() {
        let text = r#"incorrect date (unreadable) in pubDate of track "guid": unquoted has a date that the index could not read (ADR 0138)"#;
        assert_eq!(classify(text).unwrap().kind, "ingest_warning");
    }

    #[test]
    fn the_live_texts_give_the_limits_of_the_code() {
        use crate::live::{MAX_ACTIVE_LIVE_ROWS, MAX_ENDED_LIVE_ROWS, MAX_UNRELAYED_LIVE_SECS};
        let text = |reason| live_dropped("item", reason, "");
        let hours = MAX_UNRELAYED_LIVE_SECS / 3600;
        assert!(text("no_relay_or_window").contains(&format!("at most {hours} hours")));
        assert!(text("too_many_active").contains(&format!("more than {MAX_ACTIVE_LIVE_ROWS} ")));
        assert!(text("too_many_ended").contains(&format!("more than {MAX_ENDED_LIVE_ROWS} ")));
    }

    #[test]
    fn each_written_warning_has_its_kind() {
        let field = classify(&non_web_url("enclosure_url")).unwrap();
        assert_eq!(field.kind, KINDS[1]);
        assert_eq!(field.field.as_deref(), Some("enclosure_url"));
        let target = "https://example.com/old";
        let refused = classify(&refused_move_warning(target)).unwrap();
        assert_eq!(refused.kind, KINDS[2]);
        assert_eq!(refused.target_url.as_deref(), Some(target));
        let guid = "a: b(c (";
        for reason in [
            "unknown_status",
            "duplicate_guid",
            "no_relay_or_window",
            "too_many_active",
            "too_many_ended",
        ] {
            let warning = classify(&live_dropped(guid, reason, "cancelled")).unwrap();
            assert_eq!(warning.kind, KINDS[3]);
            assert_eq!(warning.live_item_guid.as_deref(), Some(guid));
            assert_eq!(warning.reason.as_deref(), Some(reason));
            assert_eq!(warning.field, None);
            assert_eq!(warning.target_url, None);
        }
        assert_eq!(
            classify(&format!(
                "[enclosure_type] {}",
                video_enclosure("track", "video/mp4")
            ))
            .unwrap()
            .kind,
            KINDS[4]
        );
        assert_eq!(classify("unknown warning").unwrap().kind, KINDS[5]);
        assert_eq!(
            classify(&live_values_cut("item", 4)).unwrap().kind,
            KINDS[5]
        );
        // A text with two readings keeps the general kind.
        for (guid, status) in [
            ("item-1", "cancelled: more than 10 ended items"),
            ("a: unknown status b", "cancelled"),
        ] {
            let warning = classify(&live_dropped(guid, "unknown_status", status)).unwrap();
            assert_eq!(warning.kind, KINDS[5]);
            assert_eq!(warning.live_item_guid, None);
        }
        assert_eq!(classify(&moved("old", "new", "self link")), None);
        assert_eq!(classify(&guid_changed("old", "new")), None);
    }
}
