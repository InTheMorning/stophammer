//! Stored warning texts and their problem kinds (ADR 0129).

pub(crate) const KINDS: [&str; 8] = [
    "waiting_link",
    "non_web_url",
    "move_refused",
    "live_item_dropped",
    "video_enclosure",
    "ingest_warning",
    "source_gone",
    "source_refused",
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
    pub live_item_guid: Option<String>,
    pub reason: Option<String>,
}

pub(crate) fn classify(text: &str) -> Option<WarningKind> {
    if text.starts_with("moved from ") || text.starts_with("GUID changed from ") {
        return None;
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
