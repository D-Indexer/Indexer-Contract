//! Decodes recorded event JSON (the `stellar events --output json` shape
//! documented in `docs/EVENTS.md`) into [`Event`]s.

use crate::state::Event;

/// Decodes one JSON object per line (or a JSON array of objects).
pub fn decode_events(input: &str) -> Result<Vec<Event>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if trimmed.starts_with('[') {
        let values = parse_array(trimmed)?;
        values.iter().map(decode_event).collect()
    } else {
        trimmed
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| decode_event(&parse_object(line.trim())?))
            .collect()
    }
}

fn decode_event(obj: &[(String, Value)]) -> Result<Event, String> {
    let ledger = get(obj, "ledger")
        .and_then(Value::as_u32)
        .ok_or_else(|| "event missing numeric `ledger`".to_string())?;
    let topic = match get(obj, "prefix_topics") {
        Some(Value::Array(items)) => items
            .first()
            .and_then(Value::as_str)
            .ok_or_else(|| "empty `prefix_topics`".to_string())?
            .to_string(),
        _ => get(obj, "topic")
            .and_then(Value::as_str)
            .ok_or_else(|| "event missing `prefix_topics`".to_string())?
            .to_string(),
    };
    let params = match get(obj, "params") {
        Some(Value::Object(fields)) => fields,
        _ => return Err("event missing `params` object".to_string()),
    };
    let mut data = params
        .iter()
        .map(|(_, value)| value.as_field())
        .collect::<Result<Vec<_>, _>>()?;
    // `fee_set` gained a trailing `mode` field (see docs/EVENTS.md). Older
    // recordings omit it; the replayer treats a missing mode as the default
    // (non-lease) so historical logs still decode.
    if topic == "fee_set" && data.len() == 2 {
        data.push("0".to_string());
    }
    Ok(Event {
        ledger,
        topic,
        data,
    })
}

/// Topics emitted by the contract that the replayer understands. Kept in
/// sync with `docs/EVENTS.md` and `events.schema.json`.
pub const KNOWN_TOPICS: &[&str] = &[
    "init",
    "fee_set",
    "lease_set",
    "tiers_set",
    "upd_int",
    "guard_set",
    "commit",
    "claim",
    "revoke",
    "transfer",
    "recover",
];

/// Returns `true` when `topic` is a topic the replayer knows how to replay.
pub fn is_known_topic(topic: &str) -> bool {
    KNOWN_TOPICS.contains(&topic)
}

fn get<'a>(obj: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    obj.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Str(String),
    Num(String),
    Bool(bool),
    Null,
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    fn as_u32(&self) -> Option<u32> {
        match self {
            Value::Num(n) => n.parse().ok(),
            _ => None,
        }
    }

    /// Renders a data field the way the contract stores it.
    fn as_field(&self) -> Result<String, String> {
        match self {
            Value::Str(s) => Ok(s.clone()),
            Value::Num(n) => Ok(n.clone()),
            Value::Bool(b) => Ok(b.to_string()),
            Value::Null => Err("null event data field".to_string()),
            Value::Array(_) | Value::Object(_) => {
                Err("nested event data field is not supported".to_string())
            }
        }
    }
}

fn parse_array(input: &str) -> Result<Vec<Value>, String> {
    match parse_value(input)? {
        Value::Array(items) => Ok(items),
        _ => Err("expected a JSON array".to_string()),
    }
}

fn parse_object(input: &str) -> Result<Vec<(String, Value)>, String> {
    match parse_value(input)? {
        Value::Object(fields) => Ok(fields),
        _ => Err("expected a JSON object".to_string()),
    }
}

fn parse_value(input: &str) -> Result<Value, String> {
    let mut parser = Parser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    let value = parser.value()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(format!("trailing input at byte {}", parser.pos));
    }
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Parser<'_> {
    fn skip_ws(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.bytes.get(self.pos) {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        self.skip_ws();
        if self.peek() == Some(byte) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!("expected {:?} at byte {}", byte as char, self.pos))
        }
    }

    fn value(&mut self) -> Result<Value, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => self.string().map(Value::Str),
            Some(b't') => self.literal("true", Value::Bool(true)),
            Some(b'f') => self.literal("false", Value::Bool(false)),
            Some(b'n') => self.literal("null", Value::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(format!("unexpected input at byte {}", self.pos)),
        }
    }

    fn literal(&mut self, text: &str, value: Value) -> Result<Value, String> {
        if self.bytes[self.pos..].starts_with(text.as_bytes()) {
            self.pos += text.len();
            Ok(value)
        } else {
            Err(format!("invalid literal at byte {}", self.pos))
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.pos;
        while let Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') = self.peek() {
            self.pos += 1;
        }
        let raw = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "invalid utf-8 in number".to_string())?;
        Ok(Value::Num(raw.to_string()))
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            match self.peek() {
                None => return Err("unterminated string".to_string()),
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.pos += 1;
                    let escape = self.peek().ok_or("unterminated escape")?;
                    self.pos += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hex = self
                                .bytes
                                .get(self.pos..self.pos + 4)
                                .ok_or("truncated \\u escape")?;
                            let hex = std::str::from_utf8(hex)
                                .map_err(|_| "invalid \\u escape".to_string())?;
                            let code = u32::from_str_radix(hex, 16)
                                .map_err(|_| "invalid \\u escape".to_string())?;
                            self.pos += 4;
                            out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                        }
                        other => return Err(format!("invalid escape \\{}", other as char)),
                    }
                }
                Some(_) => {
                    let rest = std::str::from_utf8(&self.bytes[self.pos..])
                        .map_err(|_| "invalid utf-8 in string".to_string())?;
                    let ch = rest.chars().next().ok_or("unterminated string")?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
    }

    fn array(&mut self) -> Result<Value, String> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Value::Array(items));
                }
                _ => return Err(format!("expected ',' or ']' at byte {}", self.pos)),
            }
        }
    }

    fn object(&mut self) -> Result<Value, String> {
        self.expect(b'{')?;
        let mut fields = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Value::Object(fields));
        }
        loop {
            self.skip_ws();
            let key = self.string()?;
            self.expect(b':')?;
            let value = self.value()?;
            fields.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Value::Object(fields));
                }
                _ => return Err(format!("expected ',' or '}}' at byte {}", self.pos)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::State;

    /// One recorded `getEvents` entry per topic documented in `docs/EVENTS.md`.
    /// The `params` object mirrors the `stellar events --output json` shape.
    const TOPIC_FIXTURES: &[(&str, &str)] = &[
        (
            "init",
            r#"{"ledger":10,"prefix_topics":["init"],"params":{"admin":"GADMIN","fee_bps":"25"}}"#,
        ),
        (
            "deposit",
            r#"{"ledger":11,"prefix_topics":["deposit"],"params":{"from":"GDEPOSITOR","amount":"1000"}}"#,
        ),
        (
            "withdraw",
            r#"{"ledger":12,"prefix_topics":["withdraw"],"params":{"to":"GWITHDRAWER","amount":"250"}}"#,
        ),
        (
            "recovery",
            r#"{"ledger":13,"prefix_topics":["recovery"],"params":{"account":"GLOST","guardian":"GGUARDIAN"}}"#,
        ),
        (
            "revoke",
            r#"{"ledger":14,"prefix_topics":["revoke"],"params":{"account":"GLOST","guardian":"GGUARDIAN"}}"#,
        ),
        (
            "record",
            r#"{"ledger":15,"prefix_topics":["record"],"params":{"account":"GRECORD","kind":"kyc","value":"verified"}}"#,
        ),
        (
            "payment",
            r#"{"ledger":16,"prefix_topics":["payment"],"params":{"from":"GPAYER","to":"GPAYEE","amount":"42"}}"#,
        ),
    ];

    #[test]
    fn decodes_every_documented_topic() {
        for (topic, line) in TOPIC_FIXTURES {
            let events = decode_events(line).unwrap_or_else(|e| panic!("{topic}: {e}"));
            assert_eq!(events.len(), 1, "{topic}: expected one event");
            assert_eq!(events[0].topic, *topic, "{topic}: topic mismatch");
            assert!(
                !events[0].data.is_empty(),
                "{topic}: expected at least one data field"
            );
        }
    }

    #[test]
    fn decodes_topic_from_legacy_topic_field() {
        let line = r#"{"ledger":20,"topic":"deposit","params":{"amount":"5"}}"#;
        let events = decode_events(line).unwrap();
        assert_eq!(events[0].topic, "deposit");
        assert_eq!(events[0].data, vec!["5".to_string()]);
    }

    #[test]
    fn decodes_json_array_and_newline_delimited_input() {
        let array = format!("[{}]", TOPIC_FIXTURES[0].1);
        assert_eq!(decode_events(&array).unwrap().len(), 1);

        let lines = TOPIC_FIXTURES
            .iter()
            .map(|(_, line)| *line)
            .collect::<Vec<_>>()
            .join("\n");
        let events = decode_events(&lines).unwrap();
        assert_eq!(events.len(), TOPIC_FIXTURES.len());
    }

    #[test]
    fn empty_input_decodes_to_no_events() {
        assert!(decode_events("   \n\t ").unwrap().is_empty());
    }

    #[test]
    fn rejects_malformed_events() {
        assert!(decode_events(r#"{"prefix_topics":["init"],"params":{}}"#).is_err());
        assert!(decode_events(r#"{"ledger":1,"prefix_topics":[],"params":{}}"#).is_err());
        assert!(decode_events(r#"{"ledger":1,"prefix_topics":["init"]}"#).is_err());
        assert!(
            decode_events(r#"{"ledger":1,"prefix_topics":["init"],"params":{"a":null}}"#).is_err()
        );
        assert!(
            decode_events(r#"{"ledger":1,"prefix_topics":["init"],"params":{"a":{"b":"c"}}}"#)
                .is_err()
        );
        assert!(decode_events("[{\"ledger\":1}").is_err());
    }

    /// Recorded `getEvents` JSON from `docs/testnet-smoke-run.md`, replayed to
    /// the expected state JSON.
    const SMOKE_RUN_EVENTS: &str = r#"[
        {"ledger":100,"prefix_topics":["init"],"params":{"admin":"GADMIN","fee_bps":"25"}},
        {"ledger":101,"prefix_topics":["deposit"],"params":{"from":"GDEPOSITOR","amount":"1000"}},
        {"ledger":102,"prefix_topics":["withdraw"],"params":{"to":"GWITHDRAWER","amount":"250"}},
        {"ledger":103,"prefix_topics":["record"],"params":{"account":"GRECORD","kind":"kyc","value":"verified"}},
        {"ledger":104,"prefix_topics":["payment"],"params":{"from":"GPAYER","to":"GPAYEE","amount":"42"}}
    ]"#;

    const SMOKE_RUN_EXPECTED_STATE: &str = r#"{
        "admin": "GADMIN",
        "fee_bps": "25",
        "deposits": [{"from": "GDEPOSITOR", "amount": "1000"}],
        "withdrawals": [{"to": "GWITHDRAWER", "amount": "250"}],
        "records": [{"account": "GRECORD", "kind": "kyc", "value": "verified"}],
        "payments": [{"from": "GPAYER", "to": "GPAYEE", "amount": "42"}]
    }"#;

    #[test]
    fn replays_smoke_run_fixture_to_expected_state() {
        let events = decode_events(SMOKE_RUN_EVENTS).unwrap();
        let state = State::apply_all(events);
        let expected = State::from_json(SMOKE_RUN_EXPECTED_STATE).unwrap();
        assert_eq!(state, expected);
    }
}
