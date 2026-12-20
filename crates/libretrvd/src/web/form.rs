//! `application/x-www-form-urlencoded` bodies: the client's login (`username`, `password`,
//! `channel`, as the real client sends them) and the sign-up page's forms. Values are held in
//! [`Zeroizing`] strings, since passwords travel in them.

use zeroize::Zeroizing;

/// A decoded form: its fields in order, names and values percent-decoded.
pub(crate) struct Form(Vec<(String, Zeroizing<String>)>);

impl Form {
    /// Decodes `body`; a field whose name or value is not UTF-8 after decoding is dropped.
    pub(crate) fn parse(body: &[u8]) -> Self {
        let fields = body
            .split(|&b| b == b'&')
            .filter(|pair| !pair.is_empty())
            .filter_map(|pair| {
                let (name, value) = match pair.iter().position(|&b| b == b'=') {
                    Some(at) => (&pair[..at], &pair[at + 1..]),
                    None => (pair, &[][..]),
                };
                let name = String::from_utf8(decode(name).to_vec()).ok()?;
                let value = Zeroizing::new(String::from_utf8(decode(value).to_vec()).ok()?);
                Some((name, value))
            })
            .collect();
        Self(fields)
    }

    /// The first value of field `name`.
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value.as_str())
    }

    /// The first value of field `name`, or empty.
    pub(crate) fn text(&self, name: &str) -> &str {
        self.get(name).unwrap_or_default()
    }
}

/// Percent-decodes `raw` with `+` as a space; a `%` not followed by two hex digits stays.
fn decode(raw: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(raw.len()));
    let mut at = 0;
    while at < raw.len() {
        match raw[at] {
            b'+' => out.push(b' '),
            b'%' if at + 2 < raw.len() => match (hex(raw[at + 1]), hex(raw[at + 2])) {
                (Some(high), Some(low)) => {
                    out.push(high << 4 | low);
                    at += 2;
                }
                _ => out.push(b'%'),
            },
            byte => out.push(byte),
        }
        at += 1;
    }
    out
}

fn hex(digit: u8) -> Option<u8> {
    char::from(digit)
        .to_digit(16)
        .and_then(|value| u8::try_from(value).ok())
}
