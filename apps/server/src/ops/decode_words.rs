//! What an argument that didn't fit was, in plain words. The decoder's own
//! text names its types ("expected u16"); the caller is an agent fixing a
//! call, so it is told which argument, what it should be and what it sent.

/// The argument a decode error is about (when the text or `path` names one)
/// and a sentence about it. `path` is where the value sat (`limit`,
/// `items[0].title`), when the decoder kept track.
pub(crate) fn plain(text: &str, path: Option<&str>) -> (Option<String>, String) {
    // The decoder names the line and column of a JSON value; drop it.
    let text = text.split(" at line ").next().unwrap_or(text).trim();
    let text = text
        .strip_prefix("failed to deserialize parameters: ")
        .unwrap_or(text);
    let path = path.filter(|path| !path.is_empty() && *path != ".");
    let ticked = |text: &str| {
        text.split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let named = |name: &str| match path {
        Some(path) => format!("{path}.{name}"),
        None => name.to_owned(),
    };

    if let Some(rest) = text.strip_prefix("missing field ")
        && let Some(name) = ticked(rest).first()
    {
        let name = named(name);
        return (Some(name.clone()), format!("`{name}` is required."));
    }
    if let Some(rest) = text.strip_prefix("unknown field ") {
        let mut names = ticked(rest).into_iter();
        if let Some(asked) = names.next() {
            let takes = names.collect::<Vec<_>>();
            // The path of an unknown field ends with the field itself
            // (`note`, `items[0].note`): what it sat in is the rest.
            let path = path.and_then(|path| match path.strip_suffix(asked.as_str()) {
                Some("") => None,
                Some(rest) if rest.ends_with('.') => Some(rest.trim_end_matches('.')),
                _ => Some(path),
            });
            let named = |name: &str| match path {
                Some(path) => format!("{path}.{name}"),
                None => name.to_owned(),
            };
            let inside = path.map(|path| format!(" in `{path}`")).unwrap_or_default();
            let message = if takes.is_empty() {
                format!("There's no argument called `{asked}`{inside}.")
            } else {
                format!(
                    "There's no argument called `{asked}`{inside}. The arguments there are: {}.",
                    takes.join(", ")
                )
            };
            return (Some(named(&asked)), message);
        }
    }
    if let Some(rest) = text.strip_prefix("unknown variant ") {
        let mut names = ticked(rest).into_iter();
        if let Some(asked) = names.next() {
            let choices = names.collect::<Vec<_>>();
            let whose = path
                .map(|path| format!(" for `{path}`"))
                .unwrap_or_default();
            let message = if choices.is_empty() {
                format!("\"{asked}\" isn't a choice{whose}.")
            } else {
                format!(
                    "\"{asked}\" isn't a choice{whose}. Use one of: {}.",
                    choices.join(", ")
                )
            };
            return (path.map(str::to_owned), message);
        }
    }
    for kind in ["invalid type: ", "invalid value: "] {
        if let Some(rest) = text.strip_prefix(kind)
            && let Some((got, expected)) = rest.rsplit_once(", expected ")
        {
            let subject = match path {
                Some(path) => format!("`{path}`"),
                None => "An argument".to_owned(),
            };
            return (
                path.map(str::to_owned),
                format!(
                    "{subject} should be {}, not {}.",
                    wanted(expected),
                    sent(got)
                ),
            );
        }
    }
    let message = match path {
        Some(path) if !text.contains(path) => format!("`{path}`: {text}"),
        _ => text.to_owned(),
    };
    (path.map(str::to_owned), message)
}

/// What the decoder expected, without its type names.
fn wanted(expected: &str) -> String {
    let expected = expected.trim().trim_end_matches('.');
    match expected {
        "u8" => "a whole number from 0 to 255".to_owned(),
        "u16" => "a whole number from 0 to 65535".to_owned(),
        "u32" | "u64" | "u128" | "usize" => "a whole number, 0 or more".to_owned(),
        "i8" | "i16" | "i32" | "i64" | "i128" | "isize" => "a whole number".to_owned(),
        "f32" | "f64" => "a number".to_owned(),
        "a string" | "string" | "str" | "a borrowed string" => "text".to_owned(),
        "a boolean" | "bool" => "true or false".to_owned(),
        "a sequence" | "an array" => "a list".to_owned(),
        "a map" => "an object".to_owned(),
        "unit" | "null" => "null".to_owned(),
        other if other.starts_with("struct ") || other.starts_with("a struct") => {
            "an object".to_owned()
        }
        other if other.starts_with("a tuple") || other.starts_with("an array of") => {
            "a list".to_owned()
        }
        other => other.to_owned(),
    }
}

/// What the caller sent, as the decoder described it.
fn sent(got: &str) -> String {
    let got = got.trim();
    let value = |prefix: &str| {
        got.strip_prefix(prefix)
            .map(|rest| rest.trim().trim_matches('`').to_owned())
    };
    if let Some(text) = value("string ") {
        return format!("the text {text}");
    }
    if let Some(number) = value("integer ").or_else(|| value("floating point ")) {
        return format!("the number {number}");
    }
    if let Some(flag) = value("boolean ") {
        return flag;
    }
    match got {
        "null" | "unit value" | "Option value" => "null".to_owned(),
        "sequence" => "a list".to_owned(),
        "map" => "an object".to_owned(),
        other => other.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn a_wrong_type_says_which_argument_and_what_it_should_be() {
        let (field, message) = plain(
            "invalid type: string \"abc\", expected u16 at line 1 column 3",
            Some("limit"),
        );
        assert_eq!(field.as_deref(), Some("limit"));
        assert_eq!(
            message,
            "`limit` should be a whole number from 0 to 65535, not the text \"abc\"."
        );
        let (field, message) = plain("invalid type: map, expected a string", None);
        assert_eq!(field, None);
        assert_eq!(message, "An argument should be text, not an object.");
        let (_, message) = plain(
            "invalid value: integer `70000`, expected u16",
            Some("limit"),
        );
        assert_eq!(
            message,
            "`limit` should be a whole number from 0 to 65535, not the number 70000."
        );
    }

    #[test]
    fn missing_and_unknown_arguments_are_named() {
        let (field, message) = plain(
            "failed to deserialize parameters: missing field `conversationId`",
            None,
        );
        assert_eq!(field.as_deref(), Some("conversationId"));
        assert_eq!(message, "`conversationId` is required.");
        let (field, message) = plain(
            "unknown field `colour`, expected one of `title`, `color`",
            None,
        );
        assert_eq!(field.as_deref(), Some("colour"));
        assert_eq!(
            message,
            "There's no argument called `colour`. The arguments there are: title, color."
        );
        // The decoder's path for an unknown field ends with that field.
        let (field, message) = plain(
            "unknown field `note`, expected one of `taskId`, `handoff`",
            Some("note"),
        );
        assert_eq!(field.as_deref(), Some("note"));
        assert_eq!(
            message,
            "There's no argument called `note`. The arguments there are: taskId, handoff."
        );
        let (field, _) = plain("unknown field `note`", Some("items[0].note"));
        assert_eq!(field.as_deref(), Some("items[0].note"));
        let (field, message) = plain("missing field `title`", Some("items[0]"));
        assert_eq!(field.as_deref(), Some("items[0].title"));
        assert_eq!(message, "`items[0].title` is required.");
    }

    #[test]
    fn a_wrong_choice_lists_the_choices() {
        let (field, message) = plain(
            "unknown variant `urgent`, expected one of `low`, `high`",
            Some("priority"),
        );
        assert_eq!(field.as_deref(), Some("priority"));
        assert_eq!(
            message,
            "\"urgent\" isn't a choice for `priority`. Use one of: low, high."
        );
    }

    #[test]
    fn anything_else_keeps_the_decoders_words() {
        let (field, message) = plain("page ids are UUIDs", Some("pageId"));
        assert_eq!(field.as_deref(), Some("pageId"));
        assert_eq!(message, "`pageId`: page ids are UUIDs");
    }
}
