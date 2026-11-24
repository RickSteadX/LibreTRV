//! Logging: `tracing-subscriber` with the configured filter and format, plus a last line of
//! defence that redacts every formatted event before it is written.
//!
//! troved never hands tickets, signatures, session tokens, emails or full Glyph account ids to
//! `tracing` in the first place: accounts are logged by local id or masked
//! ([`trove_store::mask_glyph_id`]), and decoded messages print their sensitive fields as
//! placeholders. [`redact`] catches what slips through anyway, in every event's text after
//! formatting: Glyph ticket XML, `Signature:` lines, long base64 runs and email addresses.
//! A Glyph account id on its own is a plain number and cannot be told apart from other numbers
//! here; keeping it out of logs is the code's job.
//!
//! The base64 rule also matches long file paths that mix case and digits, such as a store under
//! `target/agents/e2e/smoke.46M6hn/`. [`Exemptions`] lists the exact paths troved logs from its
//! own configuration (the install, the database, the admin socket, the protocol directories);
//! a base64 match that lies wholly inside one of them is left as it is. Anything else is redacted
//! as before, a run that starts in such a path and continues past it included.

use std::borrow::Cow;
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use regex::Regex;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};
use zeroize::Zeroize;

use crate::config::{Config, LogFormat};

/// Replacement for a ticket or a fragment of one.
const TICKET: &str = "<redacted ticket>";
/// Replacement for the value of a `Signature:` line.
const SIGNATURE: &str = "Signature: <redacted>";
/// Replacement for a base64 run.
const BASE64: &str = "<redacted base64>";
/// Replacement for an email address.
const EMAIL: &str = "<redacted email>";

/// The patterns below are constants, compiled once and checked by the unit tests.
const CONSTANT_PATTERN: &str = "constant redaction pattern compiles";

/// Shortest run of base64 characters that counts as a token or signature (P1's signatures are
/// 64 characters; real ones decode to 48 bytes).
const MIN_BASE64_RUN: usize = 40;

static WHOLE_TICKET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)(?:<\?xml[^>]*>\s*)?<authTicket\b.*?(?:</authTicket>|\z)")
        .expect(CONSTANT_PATTERN)
});

static TICKET_ELEMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?s)<(accountId|email|token|ipAddress|channelHandle|channelId|accountStatus|accountCurrency|loginDate|ticketModifiedDate|accountModifiedDate)>.*?</(?:accountId|email|token|ipAddress|channelHandle|channelId|accountStatus|accountCurrency|loginDate|ticketModifiedDate|accountModifiedDate)>",
    )
    .expect(CONSTANT_PATTERN)
});

static SIGNATURE_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)signature:[ \t]*[^\s\\]+").expect(CONSTANT_PATTERN));

static BASE64_RUN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9+/]{40,}={0,2}").expect(CONSTANT_PATTERN));

static EMAIL_ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9\-]+(?:\.[A-Za-z0-9\-]+)*\.[A-Za-z]{2,}")
        .expect(CONSTANT_PATTERN)
});

/// Exact strings the base64 rule leaves alone where they occur whole: the paths of troved's own
/// configuration (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Exemptions {
    strings: Vec<String>,
}

impl Exemptions {
    /// Exemptions for these exact strings (empty ones are ignored).
    pub fn new(strings: impl IntoIterator<Item = String>) -> Self {
        let mut strings: Vec<String> = strings.into_iter().filter(|s| !s.is_empty()).collect();
        strings.sort();
        strings.dedup();
        Self { strings }
    }

    /// The paths troved logs from `config` and from the command line: the configuration file,
    /// `install.path`, `store.db_path`, `admin.socket`, the three `protocol` directories,
    /// `golden.dir` and the telemetry's directory, as `Path::display` writes them.
    #[must_use]
    pub fn from_config(config_file: &Path, config: &Config) -> Self {
        let telemetry = config.telemetry_dir();
        Self::new(
            [
                config_file,
                &config.install.path,
                &config.store.db_path,
                &config.admin.socket,
                &config.protocol.profiles_dir,
                &config.protocol.schemas_dir,
                &config.protocol.secrets_dir,
                &config.golden.dir,
                &telemetry,
            ]
            .into_iter()
            .map(|path| path.display().to_string()),
        )
    }

    /// Whether `start..end` of `text` lies wholly inside an occurrence of an exempt string.
    fn covers(&self, text: &str, start: usize, end: usize) -> bool {
        self.strings.iter().any(|exempt| {
            text.match_indices(exempt.as_str())
                .any(|(at, found)| at <= start && end <= at + found.len())
        })
    }
}

/// Redacts ticket XML, `Signature:` values, long base64 runs and email addresses in `text`.
///
/// A base64 run counts only from 40 characters mixing upper case, lower case and digits.
#[must_use]
pub fn redact(text: &str) -> Cow<'_, str> {
    redact_with(text, &Exemptions::default())
}

/// [`redact`], leaving base64 matches alone that lie wholly inside an exempt string.
#[must_use]
pub fn redact_with<'a>(text: &'a str, exemptions: &Exemptions) -> Cow<'a, str> {
    let mut out = Cow::Borrowed(text);
    for (pattern, replacement) in [
        (&*WHOLE_TICKET, TICKET),
        (&*TICKET_ELEMENT, TICKET),
        (&*SIGNATURE_LINE, SIGNATURE),
        (&*EMAIL_ADDRESS, EMAIL),
    ] {
        if pattern.is_match(&out) {
            out = Cow::Owned(pattern.replace_all(&out, replacement).into_owned());
        }
    }
    if BASE64_RUN.is_match(&out) {
        let replaced = BASE64_RUN.replace_all(&out, |found: &regex::Captures<'_>| {
            let Some(run) = found.get(0) else {
                return String::new();
            };
            let exempt = exemptions.covers(&out, run.start(), run.end());
            if looks_like_base64_secret(run.as_str()) && !exempt {
                BASE64.to_owned()
            } else {
                run.as_str().to_owned()
            }
        });
        if let Cow::Owned(replaced) = replaced {
            out = Cow::Owned(replaced);
        }
    }
    out
}

fn looks_like_base64_secret(run: &str) -> bool {
    let body = run.trim_end_matches('=');
    body.len() >= MIN_BASE64_RUN
        && body.bytes().any(|b| b.is_ascii_uppercase())
        && body.bytes().any(|b| b.is_ascii_lowercase())
        && body.bytes().any(|b| b.is_ascii_digit())
}

/// A [`MakeWriter`] that buffers each formatted event, redacts it with [`redact_with`] and
/// writes the result to the inner writer in one piece.
#[derive(Debug, Clone)]
pub struct RedactingMakeWriter<M> {
    inner: M,
    exemptions: Arc<Exemptions>,
}

impl<M> RedactingMakeWriter<M> {
    /// Wraps `inner`, without exemptions.
    pub fn new(inner: M) -> Self {
        Self::with_exemptions(inner, Exemptions::default())
    }

    /// Wraps `inner`, leaving `exemptions` alone (module docs).
    pub fn with_exemptions(inner: M, exemptions: Exemptions) -> Self {
        Self {
            inner,
            exemptions: Arc::new(exemptions),
        }
    }
}

impl<'a, M: MakeWriter<'a>> MakeWriter<'a> for RedactingMakeWriter<M> {
    type Writer = RedactingWriter<M::Writer>;

    fn make_writer(&'a self) -> Self::Writer {
        RedactingWriter {
            inner: self.inner.make_writer(),
            buffer: Vec::new(),
            exemptions: Arc::clone(&self.exemptions),
        }
    }
}

/// Collects one event; redacts and forwards it when dropped.
pub struct RedactingWriter<W: Write> {
    inner: W,
    buffer: Vec<u8>,
    exemptions: Arc<Exemptions>,
}

impl<W: Write> Write for RedactingWriter<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<W: Write> Drop for RedactingWriter<W> {
    fn drop(&mut self) {
        if self.buffer.is_empty() {
            return;
        }
        let text = String::from_utf8_lossy(&self.buffer);
        let redacted = redact_with(&text, &self.exemptions);
        let _ = self.inner.write_all(redacted.as_bytes());
        let _ = self.inner.flush();
        drop(redacted);
        drop(text);
        self.buffer.zeroize();
    }
}

/// Why logging could not be set up.
#[derive(Debug, thiserror::Error)]
pub enum LoggingError {
    /// `logging.level` is not a valid filter.
    #[error("logging.level: {0}")]
    Filter(#[from] tracing_subscriber::filter::ParseError),
    /// A global subscriber was already installed.
    #[error("a global tracing subscriber is already installed")]
    AlreadyInstalled,
}

/// Installs the global subscriber: `level` in `RUST_LOG` syntax, text or JSON, written to
/// stderr through [`RedactingMakeWriter`]. journald adds timestamps, so text lines carry none.
///
/// # Errors
///
/// [`LoggingError`] for an invalid filter or a second installation.
pub fn init(level: &str, format: LogFormat) -> Result<(), LoggingError> {
    init_with(level, format, Exemptions::default(), false)
}

/// [`init`] with the exemptions of [`Exemptions::from_config`], and with `telemetry` the
/// telemetry's [`CallsiteLayer`](crate::telemetry::CallsiteLayer) beside the log output: it
/// counts every event at `WARN` and above by its callsite, under a filter of its own, so the
/// log's filter and its output stay as they are.
///
/// # Errors
///
/// [`LoggingError`] for an invalid filter or a second installation.
pub fn init_with(
    level: &str,
    format: LogFormat,
    exemptions: Exemptions,
    telemetry: bool,
) -> Result<(), LoggingError> {
    let filter = EnvFilter::try_new(level)?;
    let writer = RedactingMakeWriter::with_exemptions(io::stderr, exemptions);
    let layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_target(true);
    let output = match format {
        LogFormat::Text => layer
            .without_time()
            .with_ansi(false)
            .with_filter(filter)
            .boxed(),
        LogFormat::Json => layer.json().with_filter(filter).boxed(),
    };
    let callsites = telemetry.then(|| {
        crate::telemetry::CallsiteLayer::new()
            .with_filter(tracing_subscriber::filter::LevelFilter::WARN)
    });
    tracing_subscriber::registry()
        .with(output)
        .with(callsites)
        .try_init()
        .map_err(|_| LoggingError::AlreadyInstalled)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    const SIGNATURE_VALUE: &str =
        "U0lHTkFUVVJFX1BMQUNFSE9MREVSX0RPX05PVF9VU0VfQU5ZX1JFQUxfVkFMVUU=";

    #[test]
    fn patterns_compile() {
        for pattern in [
            &*WHOLE_TICKET,
            &*TICKET_ELEMENT,
            &*SIGNATURE_LINE,
            &*BASE64_RUN,
            &*EMAIL_ADDRESS,
        ] {
            assert!(!pattern.as_str().is_empty());
            assert!(Regex::new(pattern.as_str()).is_ok());
        }
    }

    #[test]
    fn ticket_xml_is_removed_whole() {
        let ticket = trove_codec::mint_local_ticket(
            918_273_645_546_372,
            "marker@example.invalid",
            time::macros::datetime!(2099-01-02 03:04:05 UTC),
        );
        let line = format!("before {} after", ticket.text().expose());
        let out = redact(&line);
        assert!(out.starts_with("before "), "{out}");
        assert!(out.ends_with(" after"), "{out}");
        for leak in [
            "authTicket",
            "918273645546372",
            "marker@example.invalid",
            "PLACEHOLDER_OPAQUE_TOKEN",
            SIGNATURE_VALUE,
        ] {
            assert!(!out.contains(leak), "{leak} survived: {out}");
        }
        // An unterminated ticket is cut to the end of the event.
        let cut = redact("x <authTicket><account><accountId>42</accountId>");
        assert_eq!(cut, "x <redacted ticket>");
        // Stray elements of a ticket.
        assert_eq!(
            redact("<email>a@b.example</email> and <token>abc</token>"),
            "<redacted ticket> and <redacted ticket>"
        );
    }

    #[test]
    fn signature_lines_base64_and_emails() {
        assert_eq!(
            redact("Signature: abc=\nnext"),
            "Signature: <redacted>\nnext"
        );
        assert_eq!(
            redact(&format!("sig {SIGNATURE_VALUE} end")),
            "sig <redacted base64> end"
        );
        assert_eq!(
            redact("mail someone.else+x@mail.example.org now"),
            "mail <redacted email> now"
        );
        // JSON output escapes newlines; the value still goes.
        assert_eq!(
            redact(r#"{"message":"Signature: abc=\nrest"}"#),
            r#"{"message":"Signature: <redacted>\nrest"}"#
        );
    }

    #[test]
    fn ordinary_log_text_is_left_alone() {
        for keep in [
            "exe sha256 01832de75604e77e83713acf8a6489947dd6064d2f190b6bcde1c9fdf7f56027",
            "EXE 01832DE75604E77E83713ACF8A6489947DD6064D2F190B6BCDE1C9FDF7F56027",
            "/home/user/.local/share/Steam/steamapps/common/Trove/Games/Trove/Live",
            "/usr/local/share/troveps/protocol/profiles/STABLE-103-455-A-339046.yaml",
            "account 3 (***6372) logged in from 127.0.0.1:41000",
            "type 0x06BC3345",
        ] {
            assert_eq!(redact(keep), keep);
        }
    }

    /// The store path of the end-to-end smoke run, which the base64 rule used to redact.
    const SMOKE_DB: &str = "/home/user/Projects/TrovePS/target/agents/e2e/smoke.46M6hn/troved.db";

    #[test]
    fn configured_paths_are_kept_and_nothing_else_is() {
        let exempt = Exemptions::new([SMOKE_DB.to_owned(), String::new()]);
        let line = format!("store opened path={SMOKE_DB} schema=1");
        // Without the exemption the path's long mixed run is taken for base64.
        assert!(redact(&line).contains(BASE64), "{}", redact(&line));
        assert_eq!(redact_with(&line, &exempt), line);
        let json = format!(r#"{{"fields":{{"path":"{SMOKE_DB}","message":"store opened"}}}}"#);
        assert_eq!(redact_with(&json, &exempt), json);

        // The other direction: the rule is as strict as before for everything else.
        // A secret in the same line goes.
        let both = format!("{SMOKE_DB} sig {SIGNATURE_VALUE}");
        let out = redact_with(&both, &exempt);
        assert!(out.starts_with(SMOKE_DB), "{out}");
        assert!(!out.contains(SIGNATURE_VALUE), "{out}");
        // A run that starts inside the path and continues past it goes, path and all.
        let glued = format!("{SMOKE_DB}{SIGNATURE_VALUE}");
        assert!(!redact_with(&glued, &exempt).contains(SIGNATURE_VALUE));
        // A run that only starts like the path goes.
        let longer = SMOKE_DB.replace("e2e/smoke", "e2e/smokeAbc123Xyz789");
        assert!(redact_with(&longer, &exempt).contains(BASE64));
        // Another path that is not configured goes, as before.
        let other = SMOKE_DB.replace("46M6hn", "77Q8zz");
        assert!(redact_with(&other, &exempt).contains(BASE64));
        // A secret containing nothing of the path goes, and the exemption list never exempts a
        // value by being a part of it.
        let part = Exemptions::new(["Projects".to_owned()]);
        assert_eq!(
            redact_with(&format!("x {SIGNATURE_VALUE}"), &part),
            "x <redacted base64>"
        );
        // Emails and tickets are not exempted by a path either.
        let mail = format!("{SMOKE_DB} someone@example.org");
        assert!(redact_with(&mail, &exempt).contains(EMAIL));
    }

    #[test]
    fn the_exemptions_are_the_configured_paths() {
        let text = format!(
            "install:\n  path: {SMOKE_DB}/Live\nlisten:\n  as: [127.0.0.1:6560]\n  world: [127.0.0.1]\nworld:\n  public_world_address: 127.0.0.1\n  entry_content: /var/lib/troved/hub.world-shared.jsonl\nstore:\n  db_path: {SMOKE_DB}\n"
        );
        let config = Config::parse(&text, "test.yaml").unwrap();
        let exempt = Exemptions::from_config(Path::new("/etc/troved/troved.yaml"), &config);
        for path in [
            SMOKE_DB.to_owned(),
            format!("{SMOKE_DB}/Live"),
            "/run/troved/admin.sock".to_owned(),
            "/usr/local/share/troveps/protocol/profiles".to_owned(),
            "/etc/troved/troved.yaml".to_owned(),
        ] {
            assert!(exempt.strings.contains(&path), "{path}: {exempt:?}");
        }
        let line = format!("install {SMOKE_DB}/Live fingerprinted");
        assert_eq!(redact_with(&line, &exempt), line);
    }

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_writer_redacts_whole_events() {
        let sink = Sink::default();
        let make = RedactingMakeWriter::with_exemptions(
            {
                let sink = sink.clone();
                move || sink.clone()
            },
            Exemptions::new([SMOKE_DB.to_owned()]),
        );
        let subscriber = tracing_subscriber::fmt()
            .with_writer(make)
            .with_ansi(false)
            .without_time()
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(note = "Signature: abc=", "mail me at someone@example.org");
            tracing::info!(path = %SMOKE_DB, "store opened");
        });
        let text = String::from_utf8(sink.0.lock().unwrap().clone()).unwrap();
        assert!(text.contains("<redacted email>"), "{text}");
        assert!(text.contains("Signature: <redacted>"), "{text}");
        assert!(!text.contains("someone@example.org"), "{text}");
        assert!(text.contains(SMOKE_DB), "{text}");
    }
}
