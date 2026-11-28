//! One way to write a time, for agents. Results are built in many places
//! and some send a time as the database prints it (`2026-11-28
//! 18:46:19.733767+00`), which is not the RFC 3339 the rest send and most
//! parsers take. A result leaving for an agent (a tool call's answer, the
//! public API's) has those rewritten, to the same instant and precision.

use serde_json::Value;

/// Rewrites every time under a key that names one (`at`, `when`, or ending
/// in `At` or `Until`) to RFC 3339 in UTC's `Z` form. Says whether anything
/// changed. Any other text is left exactly as it is: message text is never
/// touched, and neither is a cursor.
pub(crate) fn as_rfc3339(value: &mut Value) -> bool {
    match value {
        Value::Object(object) => {
            let mut changed = false;
            for (key, value) in object.iter_mut() {
                match value {
                    Value::String(text) if names_a_time(key) => {
                        if let Some(written) = rfc3339(text) {
                            *text = written;
                            changed = true;
                        }
                    }
                    other => changed |= as_rfc3339(other),
                }
            }
            changed
        }
        Value::Array(items) => items
            .iter_mut()
            .fold(false, |changed, item| as_rfc3339(item) | changed),
        _ => false,
    }
}

fn names_a_time(key: &str) -> bool {
    matches!(key, "at" | "when") || key.ends_with("At") || key.ends_with("Until")
}

/// A time as the database prints it (`2026-11-28 18:46:19.733767+00`), or
/// RFC 3339 with a spelled-out zero offset, as RFC 3339 with `Z`. `None`
/// for anything else, a time already written that way included.
fn rfc3339(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let separator = *bytes.get(10)?;
    if !text.is_ascii() || !matches!(separator, b' ' | b'T') {
        return None;
    }
    let (date, rest) = (&text[..10], &text[11..]);
    let shaped = |text: &str, shape: &str| {
        text.len() == shape.len()
            && text.bytes().zip(shape.bytes()).all(|(letter, shape)| {
                if shape == b'0' {
                    letter.is_ascii_digit()
                } else {
                    letter == shape
                }
            })
    };
    if !shaped(date, "0000-00-00") {
        return None;
    }
    let offset_at = rest.rfind(['+', '-'])?;
    let (time, offset) = rest.split_at(offset_at);
    let (clock, fraction) = match time.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (time, None),
    };
    if !shaped(clock, "00:00:00")
        || fraction.is_some_and(|fraction| {
            fraction.is_empty() || !fraction.bytes().all(|digit| digit.is_ascii_digit())
        })
    {
        return None;
    }
    let offset = match &offset[1..] {
        "00" | "00:00" => "Z".to_owned(),
        hours if shaped(hours, "00") => format!("{offset}:00"),
        whole if shaped(whole, "00:00") => offset.to_owned(),
        _ => return None,
    };
    let written = format!("{date}T{time}{offset}");
    (written != text).then_some(written)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{as_rfc3339, rfc3339};

    #[test]
    fn the_databases_print_of_a_time_becomes_rfc_3339() {
        assert_eq!(
            rfc3339("2026-11-28 18:46:19.733767+00").as_deref(),
            Some("2026-11-28T18:46:19.733767Z")
        );
        assert_eq!(
            rfc3339("2026-11-28T18:47:22.672647+00:00").as_deref(),
            Some("2026-11-28T18:47:22.672647Z")
        );
        assert_eq!(
            rfc3339("2026-11-28 18:46:19+05").as_deref(),
            Some("2026-11-28T18:46:19+05:00")
        );
        assert_eq!(
            rfc3339("2026-11-28 18:46:19-03:30").as_deref(),
            Some("2026-11-28T18:46:19-03:30")
        );
        // Already written that way, or not a time at all.
        for kept in [
            "2026-11-26T06:09:33.214251Z",
            "2026-11-28",
            "2026-11-28 at noon",
            "soon",
            "",
        ] {
            assert_eq!(rfc3339(kept), None, "{kept}");
        }
    }

    #[test]
    fn only_values_under_a_key_that_names_a_time_change() {
        let mut result = json!({
            "outcome": "ok",
            "value": {
                "tasks": [{"updatedAt": "2026-11-28 18:46:19.733767+00", "title": "A"}],
                "lastMessage": {
                    "at": "2026-11-28 18:46:19+00",
                    "text": "2026-11-28 18:46:19+00",
                },
                "nextCursor": "2026-11-28 18:46:19+00",
                "snoozedUntil": "2026-11-29 09:00:00+00",
            },
        });
        assert!(as_rfc3339(&mut result));
        assert_eq!(
            result["value"]["tasks"][0]["updatedAt"],
            "2026-11-28T18:46:19.733767Z"
        );
        assert_eq!(result["value"]["lastMessage"]["at"], "2026-11-28T18:46:19Z");
        assert_eq!(result["value"]["snoozedUntil"], "2026-11-29T09:00:00Z");
        // Someone's words and a cursor stay as they were.
        assert_eq!(
            result["value"]["lastMessage"]["text"],
            "2026-11-28 18:46:19+00"
        );
        assert_eq!(result["value"]["nextCursor"], "2026-11-28 18:46:19+00");
        assert!(!as_rfc3339(&mut result));
    }
}
