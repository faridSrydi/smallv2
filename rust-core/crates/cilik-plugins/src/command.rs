/// Parsed userbot command matching per-client custom prefixes (e.g. `.copy`, `!joinvc`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCommand {
    pub prefix: String,
    pub name: String,
    pub args_raw: String,
    pub args: Vec<String>,
}

/// Match `text` against a user's configured prefix list (replaces v1's `anjay` filter).
pub fn parse_command(text: &str, prefixes: &[String], my_username: Option<&str>) -> Option<ParsedCommand> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    for prefix in prefixes {
        if prefix.is_empty() || !trimmed.starts_with(prefix.as_str()) {
            continue;
        }
        let rest = trimmed[prefix.len()..].trim_start();
        if rest.is_empty() {
            continue;
        }

        let mut split = rest.splitn(2, char::is_whitespace);
        let head = split.next()?;
        let args_raw = split.next().unwrap_or("").trim().to_string();

        // Strip optional `@username` suffix on command token
        let cmd_name = if let Some((base, target)) = head.split_once('@') {
            if let Some(me) = my_username {
                if !target.eq_ignore_ascii_case(me) {
                    return None;
                }
            }
            base
        } else {
            head
        };

        if cmd_name.is_empty() {
            return None;
        }

        let args = args_raw
            .split_whitespace()
            .map(|s| s.to_string())
            .collect();

        return Some(ParsedCommand {
            prefix: prefix.clone(),
            name: cmd_name.to_ascii_lowercase(),
            args_raw,
            args,
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_custom_prefixes_and_args() {
        let prefixes = vec![".".into(), "!".into(), "-".into()];
        let cmd = parse_command(".copy https://t.me/c/12345/67", &prefixes, Some("myuser"))
            .expect("should parse");
        assert_eq!(cmd.prefix, ".");
        assert_eq!(cmd.name, "copy");
        assert_eq!(cmd.args_raw, "https://t.me/c/12345/67");
        assert_eq!(cmd.args, vec!["https://t.me/c/12345/67"]);
    }

    #[test]
    fn respects_username_mentions_and_ignores_plain_text() {
        let prefixes = vec![".".into()];
        assert!(parse_command("hello world", &prefixes, None).is_none());
        assert!(parse_command(".ping@otherbot", &prefixes, Some("mybot")).is_none());
        let ok = parse_command(".PING@mybot", &prefixes, Some("mybot")).unwrap();
        assert_eq!(ok.name, "ping");
    }
}
