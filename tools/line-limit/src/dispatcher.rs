const NAMES: &[&str] = &[
    "original",
    "original_hook",
    "ORIGINAL",
    "ORIGINAL_HOOK",
    "ORIGINAL_HOOK_PATH",
    "PRE_COMMIT_ORIGINAL",
];

/// Finds a literal original-hook path in a recognized shell dispatcher.
///
/// # Errors
///
/// Returns an error if an assignment is dynamic, ambiguous, or malformed.
pub fn original_hook(script: &str) -> Result<Option<String>, String> {
    let mut lines = script
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    let Some(assignment) = lines.next() else {
        return Ok(None);
    };
    let assignment = assignment.strip_prefix("export ").unwrap_or(assignment);
    let Some((name, value)) = NAMES.iter().find_map(|name| {
        assignment
            .strip_prefix(name)
            .and_then(|value| value.strip_prefix('='))
            .map(|value| (*name, value))
    }) else {
        return Ok(None);
    };
    let original = shell_literal(value)
        .ok_or("The hook dispatcher does not expose a literal original-hook path")?;
    let mut next = lines.next();
    if name == "original"
        && next
            == Some(
                "if [ -n \"$original\" ] && [ ! -x \"$original\" ] && [ -x \"$original.exe\" ]; then original=\"$original.exe\"; fi",
            )
    {
        next = lines.next();
    }
    let if_line = format!("if [ -x \"${name}\" ]; then");
    let call_line = format!("\"${name}\" \"$@\" || exit $?");
    if next != Some(if_line.as_str())
        || lines.next() != Some(call_line.as_str())
        || lines.next() != Some("fi")
    {
        return Ok(None);
    }
    Ok(Some(original))
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Quote {
    None,
    Single,
    Double,
}

fn shell_literal(value: &str) -> Option<String> {
    let mut characters = value.chars().peekable();
    let mut output = String::new();
    let mut quote = Quote::None;
    while let Some(character) = characters.next() {
        match quote {
            Quote::Single => {
                if character == '\'' {
                    quote = Quote::None;
                } else {
                    output.push(character);
                }
            }
            Quote::Double => match character {
                '"' => quote = Quote::None,
                '$' | '`' => return None,
                '\\' => match characters.peek().copied() {
                    Some('$' | '`' | '"' | '\\') => {
                        output.push(characters.next()?);
                    }
                    Some(_) => output.push('\\'),
                    None => return None,
                },
                _ => output.push(character),
            },
            Quote::None => match character {
                '\'' => quote = Quote::Single,
                '"' => quote = Quote::Double,
                '\\' => output.push(characters.next()?),
                '$' | '`' | ';' | '&' | '|' | '<' | '>' | '(' | ')' | '*' | '?' | '[' | '~' => {
                    return None;
                }
                character if character.is_whitespace() => {
                    let rest: String = characters.collect();
                    if !rest.trim().is_empty() && !rest.trim_start().starts_with('#') {
                        return None;
                    }
                    break;
                }
                '#' if output.is_empty() => return None,
                _ => output.push(character),
            },
        }
    }
    (quote == Quote::None && !output.is_empty() && !output.contains('\0')).then_some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_original_assignment(line: &str) -> Option<String> {
        let name = line.split_once('=')?.0;
        original_hook(&format!(
            "{line}\nif [ -x \"${name}\" ]; then\n\"${name}\" \"$@\" || exit $?\nfi\n"
        ))
        .ok()
        .flatten()
    }

    #[test]
    fn parses_common_dispatcher_assignment() {
        assert_eq!(
            parse_original_assignment("original='/tmp/hooks/pre-commit'"),
            Some("/tmp/hooks/pre-commit".into())
        );
        assert_eq!(
            parse_original_assignment(r"original='C:/hooks with spaces/pre-commit'"),
            Some("C:/hooks with spaces/pre-commit".into())
        );
        assert_eq!(
            parse_original_assignment("ORIGINAL_HOOK_PATH='/tmp/original'"),
            Some("/tmp/original".into())
        );
    }

    #[test]
    fn ignores_unrecognized_hook_lines() {
        assert_eq!(parse_original_assignment("original=$(find /tmp)"), None);
        assert_eq!(parse_original_assignment("echo original=/tmp/hook"), None);
    }

    #[test]
    fn reads_literal_dispatcher_paths_without_shell_execution() {
        for (line, expected) in [
            ("original='/tmp/hooks/pre-commit'", "/tmp/hooks/pre-commit"),
            (
                r"original='C:\hooks with spaces\pre-commit'",
                r"C:\hooks with spaces\pre-commit",
            ),
            (
                "ORIGINAL_HOOK_PATH='/tmp/O'\"'\"'Brien/pre-commit'",
                "/tmp/O'Brien/pre-commit",
            ),
            (
                "export original_hook=\"hooks/pre-commit\" # comment",
                "hooks/pre-commit",
            ),
        ] {
            let name = line
                .trim_start_matches("export ")
                .split('=')
                .next()
                .unwrap();
            let script =
                format!("{line}\nif [ -x \"${name}\" ]; then\n\"${name}\" \"$@\" || exit $?\nfi\n");
            assert_eq!(original_hook(&script).unwrap().as_deref(), Some(expected));
        }
    }

    #[test]
    fn rejects_dynamic_ambiguous_and_malformed_assignments() {
        for script in [
            "original=$(find /tmp)",
            "original=\"$HOME/hook\"",
            "original='unterminated",
            "original=one;touch file",
            "original=~/hooks/pre-commit",
            "original=hooks/[ab]/pre-commit",
        ] {
            assert!(original_hook(script).is_err(), "{script}");
        }
        for script in [
            "echo original=elsewhere",
            "original=one",
            "exit 0\noriginal=one\nif [ -x \"$original\" ]; then\n\"$original\" \"$@\" || exit $?\nfi",
            "cat <<EOF\noriginal=one\nif [ -x \"$original\" ]; then\n\"$original\" \"$@\" || exit $?\nfi\nEOF",
            "original=one\noriginal=two\nif [ -x \"$original\" ]; then\n\"$original\" \"$@\" || exit $?\nfi",
        ] {
            assert_eq!(original_hook(script).unwrap(), None, "{script}");
        }
    }
}
