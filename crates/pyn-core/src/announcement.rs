//! Instance announcements: notes a server administrator publishes to every signed-in user, each with an optional
//! Markdown body and an optional expiry.

use chrono::{DateTime, Duration, Utc};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use crate::error::{PynError, Result};
use crate::types::UserId;

/// The longest title, in characters.
pub const ANNOUNCEMENT_TITLE_CHARS: usize = 200;
/// The longest body, in bytes.
pub const ANNOUNCEMENT_BODY_BYTES: usize = 64 * 1024;
/// The longest excerpt of a body, in characters, before the ellipsis.
pub const ANNOUNCEMENT_EXCERPT_CHARS: usize = 200;
/// The lifetime of an announcement published without an expiry choice: 7 days.
pub const ANNOUNCEMENT_DEFAULT_HOURS: u32 = 7 * 24;
/// The longest lifetime that can be set: 365 days.
pub const ANNOUNCEMENT_MAX_HOURS: u32 = 365 * 24;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announcement {
    /// Assigned by the store, increasing, so a higher id is a newer announcement.
    pub id: i64,
    pub title: String,
    /// Markdown.
    pub body: Option<String>,
    /// An `http` or `https` address.
    pub link: Option<String>,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
    /// None: it stays until deleted.
    pub expires_at: Option<DateTime<Utc>>,
}

impl Announcement {
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|at| at <= now)
    }
}

/// An announcement to store; the store assigns the id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAnnouncement {
    pub title: String,
    pub body: Option<String>,
    pub link: Option<String>,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
}

/// What an administrator asks to publish. `expires_in_hours`: absent is the default lifetime, `Some(None)` none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnnouncementDraft {
    pub title: String,
    pub body: Option<String>,
    pub link: Option<String>,
    pub expires_in_hours: Option<Option<u32>>,
}

/// What an administrator asks to change; absent fields stay. `Some(None)` clears the body or link, and for
/// `expires_in_hours` it removes the expiry; a number of hours counts from now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnnouncementChange {
    pub title: Option<String>,
    pub body: Option<Option<String>>,
    pub link: Option<Option<String>>,
    pub expires_in_hours: Option<Option<u32>>,
}

/// A validated change for the store to apply in one write; absent fields stay.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnnouncementEdit {
    pub title: Option<String>,
    pub body: Option<Option<String>>,
    pub link: Option<Option<String>>,
    pub expires_at: Option<Option<DateTime<Utc>>>,
}

/// Trims the title: 1 to `ANNOUNCEMENT_TITLE_CHARS` characters, no control characters.
pub fn validate_title(title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty()
        || title.chars().count() > ANNOUNCEMENT_TITLE_CHARS
        || title.chars().any(char::is_control)
    {
        return Err(PynError::InvalidRequest(format!(
            "an announcement title is 1 to {ANNOUNCEMENT_TITLE_CHARS} characters without control characters"
        )));
    }
    Ok(title.to_string())
}

/// A blank link is none; any other must be an `http` or `https` address.
pub fn validate_link(link: Option<&str>) -> Result<Option<String>> {
    match link.map(str::trim) {
        None | Some("") => Ok(None),
        Some(url) => crate::profile::link("link", url).map(Some),
    }
}

/// A blank body is none; any other is at most `ANNOUNCEMENT_BODY_BYTES` without control characters other than
/// newline, carriage return and tab.
pub fn validate_body(body: Option<&str>) -> Result<Option<String>> {
    let Some(body) = body.map(str::trim).filter(|b| !b.is_empty()) else {
        return Ok(None);
    };
    if body.len() > ANNOUNCEMENT_BODY_BYTES
        || body
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
    {
        return Err(PynError::InvalidRequest(format!(
            "an announcement body is at most {ANNOUNCEMENT_BODY_BYTES} bytes without control characters other than newline and tab"
        )));
    }
    Ok(Some(body.to_string()))
}

/// The expiry `hours` from `now`: 1 to `ANNOUNCEMENT_MAX_HOURS`, or none.
pub fn expiry(now: DateTime<Utc>, hours: Option<u32>) -> Result<Option<DateTime<Utc>>> {
    match hours {
        None => Ok(None),
        Some(h) if (1..=ANNOUNCEMENT_MAX_HOURS).contains(&h) => {
            Ok(Some(now + Duration::hours(i64::from(h))))
        }
        Some(_) => Err(PynError::InvalidRequest(format!(
            "an announcement expires in 1 to {ANNOUNCEMENT_MAX_HOURS} hours, or never"
        ))),
    }
}

/// The words of a Markdown source without its syntax: links and images keep their text, code keeps its content.
fn plain_text(markdown: &str) -> String {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut text = String::new();
    // An HTML tag can span the lines of a block, so a block is stripped as a whole.
    let mut html = String::new();
    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Text(part) | Event::Code(part) => text.push_str(&part),
            Event::Html(part) => html.push_str(&part),
            Event::InlineHtml(tag) if tag.starts_with("<br") => text.push(' '),
            Event::SoftBreak | Event::HardBreak | Event::Rule => text.push(' '),
            Event::End(TagEnd::HtmlBlock) => {
                push_without_tags(&mut text, &html);
                html.clear();
            }
            Event::Start(
                Tag::Emphasis
                | Tag::Strong
                | Tag::Strikethrough
                | Tag::Link { .. }
                | Tag::Image { .. },
            )
            | Event::End(
                TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Link
                | TagEnd::Image,
            ) => {}
            Event::Start(_) | Event::End(_) => text.push(' '),
            _ => {}
        }
    }
    text
}

/// Appends an HTML block's text, each tag or comment replaced by a space.
fn push_without_tags(text: &mut String, html: &str) {
    let mut rest = html;
    while let Some((before, from)) = rest.find('<').and_then(|at| rest.split_at_checked(at)) {
        text.push_str(before);
        let close = if from.starts_with("<!--") { "-->" } else { ">" };
        text.push(' ');
        rest = from.split_once(close).map_or("", |(_, after)| after);
    }
    text.push_str(rest);
}

/// The start of the body as one line of plain text: Markdown syntax removed, whitespace collapsed, cut at a word with
/// an ellipsis when long.
pub fn excerpt(body: &str) -> String {
    let plain = plain_text(body);
    let flat = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= ANNOUNCEMENT_EXCERPT_CHARS {
        return flat;
    }
    let cut: String = flat.chars().take(ANNOUNCEMENT_EXCERPT_CHARS).collect();
    let cut = match cut.rfind(' ') {
        Some(space) if space > 0 => cut.get(..space).unwrap_or(&cut),
        _ => &cut,
    };
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_is_trimmed_and_bounded() {
        assert_eq!(validate_title("  Maintenance  ").unwrap(), "Maintenance");
        let longest = "é".repeat(ANNOUNCEMENT_TITLE_CHARS);
        assert_eq!(validate_title(&longest).unwrap(), longest);
        for bad in ["", "   ", "a\nb", &"x".repeat(ANNOUNCEMENT_TITLE_CHARS + 1)] {
            assert!(validate_title(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_link_is_http_or_https_and_blank_is_none() {
        assert_eq!(validate_link(None).unwrap(), None);
        assert_eq!(validate_link(Some("  ")).unwrap(), None);
        assert_eq!(
            validate_link(Some(" https://example.com/notes ")).unwrap(),
            Some("https://example.com/notes".into())
        );
        assert!(validate_link(Some("http://example.com")).is_ok());
        for bad in [
            "javascript:alert(1)",
            "ftp://example.com",
            "example.com",
            "https://user:pw@example.com",
            "https://exa mple.com",
        ] {
            assert!(validate_link(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_body_is_bounded_markdown_and_blank_is_none() {
        assert_eq!(validate_body(None).unwrap(), None);
        assert_eq!(validate_body(Some(" \n ")).unwrap(), None);
        let post = "# Release\n\n- one\r\n\t- two\n";
        assert_eq!(validate_body(Some(post)).unwrap(), Some(post.trim().into()));
        let longest = "x".repeat(ANNOUNCEMENT_BODY_BYTES);
        assert!(validate_body(Some(&longest)).is_ok());
        for bad in [
            "a\u{0}b",
            "a\u{1b}[31mb",
            &"x".repeat(ANNOUNCEMENT_BODY_BYTES + 1),
        ] {
            assert!(validate_body(Some(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_expiry_is_hours_from_now_within_a_year_or_none() {
        let now = chrono::TimeZone::with_ymd_and_hms(&Utc, 2026, 11, 30, 12, 0, 0).unwrap();
        assert_eq!(expiry(now, None).unwrap(), None);
        assert_eq!(
            expiry(now, Some(12)).unwrap(),
            Some(now + Duration::hours(12))
        );
        assert!(expiry(now, Some(ANNOUNCEMENT_MAX_HOURS)).is_ok());
        assert!(expiry(now, Some(0)).is_err());
        assert!(expiry(now, Some(ANNOUNCEMENT_MAX_HOURS + 1)).is_err());
        let a = Announcement {
            id: 1,
            title: "t".into(),
            body: None,
            link: None,
            created_by: UserId::new("root"),
            created_at: now,
            expires_at: Some(now + Duration::hours(1)),
        };
        assert!(!a.is_expired(now));
        assert!(a.is_expired(now + Duration::hours(1)));
        let kept = Announcement {
            expires_at: None,
            ..a
        };
        assert!(!kept.is_expired(now + Duration::days(10_000)));
    }

    #[test]
    fn an_excerpt_is_one_line_cut_at_a_word() {
        assert_eq!(excerpt("# Hello\n\nworld  again"), "Hello world again");
        let long = "word ".repeat(100);
        let cut = excerpt(&long);
        assert!(cut.ends_with("word…"), "{cut}");
        assert!(cut.chars().count() <= ANNOUNCEMENT_EXCERPT_CHARS + 1);
        let unbroken = "é".repeat(ANNOUNCEMENT_EXCERPT_CHARS + 5);
        assert_eq!(
            excerpt(&unbroken).chars().count(),
            ANNOUNCEMENT_EXCERPT_CHARS + 1
        );
    }

    fn excerpts(cases: &[(&str, &str)]) {
        for (markdown, plain) in cases {
            assert_eq!(excerpt(markdown), *plain, "{markdown:?}");
        }
    }

    #[test]
    fn an_excerpt_drops_emphasis_marks() {
        excerpts(&[
            ("**Break things.**", "Break things."),
            ("*one* _two_ __three__ ~~four~~", "one two three four"),
            ("***all*** of in**side**r", "all of insider"),
        ]);
    }

    #[test]
    fn an_excerpt_keeps_the_text_of_links_and_images() {
        excerpts(&[
            (
                "Read [the **notes**](https://example.com/a_b \"t\") now.",
                "Read the notes now.",
            ),
            (
                "See [the guide][g].\n\n[g]: https://example.com",
                "See the guide.",
            ),
            ("<https://example.com/a>", "https://example.com/a"),
            ("Look: ![a chart](chart.png)", "Look: a chart"),
            ("![](chart.png) After", "After"),
            ("[![badge](b.svg)](https://example.com)", "badge"),
        ]);
    }

    #[test]
    fn an_excerpt_drops_block_markers() {
        excerpts(&[
            ("## Release ##\nNotes", "Release Notes"),
            ("Title\n=====\n\nSub\n---", "Title Sub"),
            ("- one\n* two\n\n1. three\n2) four", "one two three four"),
            ("- outer\n  - inner", "outer inner"),
            ("- [x] done\n- [ ] open", "done open"),
            ("> quoted\n> > nested\n\nafter", "quoted nested after"),
            ("above\n\n***\n\nbelow", "above below"),
            ("| a | b |\n|---|:-:|\n| c | d |", "a b c d"),
            ("one  \ntwo\\\nthree", "one two three"),
        ]);
    }

    #[test]
    fn an_excerpt_keeps_the_content_of_code() {
        excerpts(&[
            ("Run `pyn lock **x**` now", "Run pyn lock **x** now"),
            ("```sh\npyn status\n```\nDone", "pyn status Done"),
            ("~~~\n# not a heading\n~~~", "# not a heading"),
            ("Text\n\n    indented_code()", "Text indented_code()"),
        ]);
    }

    #[test]
    fn an_excerpt_drops_html_tags() {
        excerpts(&[
            ("H<sub>2</sub>O<br>next", "H2O next"),
            ("<div\n  align=\"center\">\nCentred\n</div>", "Centred"),
            ("<!-- a > b -->\n\nShown", "Shown"),
        ]);
    }

    #[test]
    fn an_excerpt_leaves_ordinary_text_alone() {
        for text in [
            "Set max_lock_age and my_var_ in snake_case_names",
            "Footnote* and 2 * 3 = 6",
            "if a < b & c > d",
            "#1718 is fixed [sic] (really)!",
            "Costs 3.5 - 4 GB ~ roughly",
        ] {
            assert_eq!(excerpt(text), text);
        }
        excerpts(&[
            (r"\*not emphasis\*", "*not emphasis*"),
            ("Ben &amp; Jo", "Ben & Jo"),
        ]);
    }

    #[test]
    fn an_excerpt_is_cut_after_the_syntax_is_removed() {
        let body = "[word](https://example.com/a/long/address) ".repeat(100);
        let cut = excerpt(&body);
        assert!(
            cut.starts_with("word word") && cut.ends_with("word…"),
            "{cut}"
        );
        assert!(
            cut.chars().count() > ANNOUNCEMENT_EXCERPT_CHARS - 5,
            "{cut}"
        );
    }
}
