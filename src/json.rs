//! The little JSON this program needs.

/// `text` as a JSON string, quotes included.
pub fn string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < ' ' || c == '\u{7f}' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A top-level text field of a JSON object, or None.
pub fn field(json: &str, name: &str) -> Option<String> {
    let mut chars = json.trim_start().chars();
    if chars.next() != Some('{') {
        return None;
    }
    let mut depth = 1usize;
    let mut key: Option<String> = None; // the key whose value comes next
    let mut last: Option<String> = None; // the last text seen at the top level
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let text = read_string(&mut chars)?;
                if depth == 1 {
                    if key.as_deref() == Some(name) {
                        return Some(text);
                    }
                    last = Some(text);
                }
            }
            ':' if depth == 1 => key = last.take(),
            ',' if depth == 1 => key = None,
            '{' | '[' => depth += 1,
            '}' | ']' => {
                depth -= 1;
                if depth == 0 {
                    return None;
                }
                key = if depth == 1 { None } else { key };
            }
            _ => {}
        }
    }
    None
}

/// The rest of a JSON string whose opening quote has been read. None when it doesn't end.
fn read_string(chars: &mut std::str::Chars) -> Option<String> {
    let mut out = String::new();
    loop {
        match chars.next()? {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let mut code = 0;
                    for _ in 0..4 {
                        code = code * 16 + chars.next()?.to_digit(16)?;
                    }
                    out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                }
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes() {
        assert_eq!(string("plain"), r#""plain""#);
        assert_eq!(string(r#"a "b" \ c"#), r#""a \"b\" \\ c""#);
        assert_eq!(string("a\nb\t\u{1}"), r#""a\u000ab\u0009\u0001""#);
        assert_eq!(string("Café ♥"), "\"Café ♥\"");
        assert_eq!(string(r#"","pid":1,"x":""#), r#""\",\"pid\":1,\"x\":\"""#);
    }

    #[test]
    fn what_it_writes_it_reads() {
        for text in ["", "x", "\"", "\\", "\\\"", "a\u{0}b", "line\r\n", "é♥漢"] {
            assert_eq!(field(&format!("{{\"a\":{}}}", string(text)), "a").as_deref(), Some(text));
        }
    }

    #[test]
    fn finds_top_level_text_only() {
        let reply =
            r#"{"cmd":"SET_ACTIVITY","data":{"evt":"no","list":["nonce",{"nonce":"x"}]},"evt":null,"nonce":"n-1"}"#;
        assert_eq!(field(reply, "cmd").as_deref(), Some("SET_ACTIVITY"));
        assert_eq!(field(reply, "nonce").as_deref(), Some("n-1"));
        assert_eq!(field(reply, "evt"), None);
        assert_eq!(field(reply, "data"), None);
        assert_eq!(field(reply, "other"), None);
    }

    #[test]
    fn a_value_is_not_a_key() {
        assert_eq!(field(r#"{"a":"evt","b":"ERROR"}"#, "evt"), None);
        assert_eq!(field(r#"{"a":"evt", "evt" : "ERROR" }"#, "evt").as_deref(), Some("ERROR"));
    }

    #[test]
    fn survives_damaged_json() {
        let good = r#"{"evt":"\u00e9\"","data":[{"x":"\\"}],"nonce":"n"}"#;
        for end in 0..good.len() {
            if let Some(part) = good.get(..end) {
                let _ = field(part, "nonce");
            }
        }
        for bad in ["", "null", "[]", "\"evt\"", "}}}}", "{]]]]", "{\"evt\":\"\\u12", "{\"evt\":\"\\ud800\"}", "{{{{{"]
        {
            let _ = field(bad, "evt");
        }
        assert_eq!(field("[\"evt\",\"x\"]", "evt"), None);
    }
}
