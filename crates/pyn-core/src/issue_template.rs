//! Issue templates and forms in GitHub's format: `.md` front matter, YAML forms and `config.yml`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_saphyr::Spanned;

use crate::issue::{ISSUE_ASSIGNEES_MAX, ISSUE_LABELS_MAX, IssueType};

/// The folders read, in order; the first holding a template or config supplies the whole set.
pub const TEMPLATE_DIRS: [&str; 2] = [".pyn/issues/templates", ".github/ISSUE_TEMPLATE"];
pub const TEMPLATE_FILE_MAX: u64 = 64 * 1024;
pub const TEMPLATE_FILES_MAX: usize = 50;
pub const FORM_FIELDS_MAX: usize = 100;
pub const FIELD_OPTIONS_MAX: usize = 100;
pub const CONTACT_LINKS_MAX: usize = 20;
const CONFIG_FILE: &str = "config.yml";
const WARNINGS_MAX: usize = 10;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TemplateSet {
    /// The folder read; `None` when neither holds anything.
    pub source: Option<&'static str>,
    pub templates: Vec<IssueTemplate>,
    pub blank_issues: bool,
    pub contact_links: Vec<ContactLink>,
    pub problems: Vec<TemplateProblem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueTemplate {
    /// The file name.
    pub id: String,
    pub name: String,
    pub description: String,
    pub title: Option<String>,
    pub issue_type: Option<IssueType>,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub content: TemplateContent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateContent {
    Markdown(String),
    Form(Vec<FormField>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Markdown,
    Input,
    Textarea,
    Dropdown,
    Checkboxes,
    Upload,
}

impl FieldKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Markdown => "markdown",
            Self::Input => "input",
            Self::Textarea => "textarea",
            Self::Dropdown => "dropdown",
            Self::Checkboxes => "checkboxes",
            Self::Upload => "upload",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [
            Self::Markdown,
            Self::Input,
            Self::Textarea,
            Self::Dropdown,
            Self::Checkboxes,
            Self::Upload,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }

    fn attributes(self) -> &'static [&'static str] {
        match self {
            Self::Markdown => &["value"],
            Self::Input => &["label", "description", "placeholder", "value"],
            Self::Textarea => &["label", "description", "placeholder", "value", "render"],
            Self::Dropdown => &["label", "description", "multiple", "options", "default"],
            Self::Checkboxes => &["label", "description", "options"],
            Self::Upload => &["label", "description"],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormField {
    pub kind: FieldKind,
    /// `None` for markdown, which submits nothing.
    pub id: Option<String>,
    pub label: Option<String>,
    pub description: Option<String>,
    pub placeholder: Option<String>,
    pub value: Option<String>,
    pub render: Option<String>,
    pub multiple: bool,
    /// Index into `options`.
    pub default: Option<u32>,
    pub options: Vec<FieldOption>,
    pub required: bool,
    pub min_length: Option<u32>,
    pub accept: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldOption {
    pub label: String,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactLink {
    pub name: String,
    pub url: String,
    pub about: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateProblem {
    /// The path in the repository.
    pub path: String,
    pub message: String,
    /// The file is left out; otherwise it is used without the part named.
    pub skipped: bool,
}

/// What reading one file of the folder gave: its bytes, or why there are none.
pub type FileRead = std::result::Result<Vec<u8>, String>;

pub fn is_template_file(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [".md", ".yml", ".yaml"].iter().any(|e| name.ends_with(e))
}

/// The set the files of `dir` make up, in the order given.
pub fn assemble(dir: &'static str, files: Vec<(String, FileRead)>) -> TemplateSet {
    let mut set = TemplateSet {
        source: Some(dir),
        blank_issues: true,
        ..TemplateSet::default()
    };
    for (name, read) in files {
        let path = format!("{dir}/{name}");
        let mut warnings = Warnings::default();
        let result = read.and_then(|bytes| {
            let text = String::from_utf8(bytes).map_err(|_| "not UTF-8 text".to_string())?;
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
            if name.eq_ignore_ascii_case(CONFIG_FILE) {
                config(text, &mut set, &mut warnings)
            } else {
                set.templates.push(template(&name, text, &mut warnings)?);
                Ok(())
            }
        });
        let problem = |message, skipped| TemplateProblem {
            path: path.clone(),
            message,
            skipped,
        };
        match result {
            Ok(()) => set
                .problems
                .extend(warnings.0.into_iter().map(|w| problem(w, false))),
            Err(e) => set.problems.push(problem(e, true)),
        }
    }
    set
}

#[derive(Default)]
struct Warnings(Vec<String>);

impl Warnings {
    fn push(&mut self, warning: String) {
        if self.0.len() < WARNINGS_MAX {
            self.0.push(warning);
        }
    }

    fn unknown_keys(&mut self, map: &Map, known: &[&str], of: &str) {
        for key in map.keys().filter(|k| !known.contains(&k.as_str())) {
            let key: String = key.chars().take(64).collect();
            self.push(format!("unknown key `{key}` {of}is ignored"));
        }
    }
}

/// A read YAML value; a typed scalar keeps its text as written.
#[derive(Debug, Clone)]
enum Value {
    Null,
    Bool(bool, String),
    Number(Option<u64>, String),
    Text(String),
    Array(Vec<Value>),
    Object(Map),
}

type Map = BTreeMap<String, Value>;

impl Value {
    fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Self::Object(map) => map.get(key),
            _ => None,
        }
    }
}

/// What the parser gives; `resolve` adds the text of the typed scalars from their spans.
enum Raw {
    Null,
    Bool(bool),
    Number(Option<u64>, String),
    Text(String),
    Array(Vec<Spanned<Raw>>),
    Object(Vec<(String, Spanned<Raw>)>),
}

impl<'de> Deserialize<'de> for Raw {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(RawVisitor)
    }
}

struct RawVisitor;

impl<'de> Visitor<'de> for RawVisitor {
    type Value = Raw;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a YAML value")
    }

    fn visit_unit<E>(self) -> Result<Raw, E> {
        Ok(Raw::Null)
    }

    fn visit_none<E>(self) -> Result<Raw, E> {
        Ok(Raw::Null)
    }

    fn visit_bool<E>(self, b: bool) -> Result<Raw, E> {
        Ok(Raw::Bool(b))
    }

    fn visit_u64<E>(self, n: u64) -> Result<Raw, E> {
        Ok(Raw::Number(Some(n), n.to_string()))
    }

    fn visit_i64<E>(self, n: i64) -> Result<Raw, E> {
        Ok(Raw::Number(u64::try_from(n).ok(), n.to_string()))
    }

    fn visit_u128<E>(self, n: u128) -> Result<Raw, E> {
        Ok(Raw::Number(None, n.to_string()))
    }

    fn visit_i128<E>(self, n: i128) -> Result<Raw, E> {
        Ok(Raw::Number(None, n.to_string()))
    }

    fn visit_f64<E>(self, n: f64) -> Result<Raw, E> {
        Ok(Raw::Number(None, n.to_string()))
    }

    fn visit_str<E>(self, s: &str) -> Result<Raw, E> {
        Ok(Raw::Text(s.to_string()))
    }

    fn visit_string<E>(self, s: String) -> Result<Raw, E> {
        Ok(Raw::Text(s))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Raw, A::Error> {
        let mut out = Vec::new();
        while let Some(item) = seq.next_element()? {
            out.push(item);
        }
        Ok(Raw::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Raw, A::Error> {
        let mut out = Vec::new();
        while let Some(entry) = map.next_entry()? {
            out.push(entry);
        }
        Ok(Raw::Object(out))
    }
}

fn resolve(node: Spanned<Raw>, source: &str) -> Value {
    let span = node.referenced.span();
    let written = |typed: String| {
        span.byte_offset()
            .zip(span.byte_len())
            .and_then(|(at, len)| {
                let at = usize::try_from(at).ok()?;
                source.get(at..at.checked_add(usize::try_from(len).ok()?)?)
            })
            .map_or(typed, str::to_string)
    };
    match node.value {
        Raw::Null => Value::Null,
        Raw::Bool(b) => Value::Bool(b, written(b.to_string())),
        Raw::Number(n, typed) => Value::Number(n, written(typed)),
        Raw::Text(s) => Value::Text(s),
        Raw::Array(a) => Value::Array(a.into_iter().map(|v| resolve(v, source)).collect()),
        Raw::Object(o) => Value::Object(
            o.into_iter()
                .map(|(k, v)| (k, resolve(v, source)))
                .collect(),
        ),
    }
}

/// The one way YAML is read: one document, no anchors, aliases or merges, and small.
fn yaml(text: &str) -> Result<Value, String> {
    let options = serde_saphyr::options! {
        budget: serde_saphyr::budget! {
            max_documents: 1,
            max_anchors: 0,
            max_aliases: 0,
            max_merge_keys: 0,
            max_inclusion_depth: 0,
            max_depth: 16,
            max_nodes: 5_000,
            max_events: 12_000,
            max_total_scalar_bytes: 64 * 1024,
        },
        with_snippet: false,
    };
    serde_saphyr::from_str_with_options::<Spanned<Raw>>(text, options)
        .map(|root| resolve(root, text))
        .map_err(|e| format!("not valid YAML: {e}"))
}

fn mapping(value: Value, what: &str) -> Result<Map, String> {
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(format!("{what} must be a mapping")),
    }
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::Text(s) | Value::Bool(_, s) | Value::Number(_, s) => Some(s.clone()),
        _ => None,
    }
}

fn string(map: &Map, key: &str) -> Result<Option<String>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => scalar(v)
            .map(Some)
            .ok_or_else(|| format!("`{key}` must be text")),
    }
}

fn required_string(map: &Map, key: &str) -> Result<String, String> {
    string(map, key)?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("`{key}` is missing"))
}

fn boolean(map: &Map, key: &str) -> Result<Option<bool>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b, _)) => Ok(Some(*b)),
        Some(_) => Err(format!("`{key}` must be true or false")),
    }
}

fn number(map: &Map, key: &str) -> Result<Option<u32>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v {
            Value::Number(n, _) => *n,
            _ => None,
        }
        .and_then(|n| u32::try_from(n).ok())
        .map(Some)
        .ok_or_else(|| format!("`{key}` must be a whole number")),
    }
}

/// A list, or one string split at commas.
fn names(map: &Map, key: &str, max: usize, warnings: &mut Warnings) -> Result<Vec<String>, String> {
    let wrong = || format!("`{key}` must be a list or comma-separated text");
    let found: Vec<String> = match map.get(key) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Text(s)) => s.split(',').map(str::to_string).collect(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| scalar(v).ok_or_else(wrong))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(wrong()),
    };
    let mut out: Vec<String> = Vec::new();
    for name in found.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
        if !out.iter().any(|o| o == name) {
            out.push(name.to_string());
        }
    }
    if out.len() > max {
        warnings.push(format!("only the first {max} of `{key}` are used"));
        out.truncate(max);
    }
    Ok(out)
}

/// The front matter and the text after it.
fn front_matter(text: &str) -> Option<(&str, &str)> {
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let mut end = first.len();
    for line in lines {
        if line.trim_end() == "---" {
            return Some((text.get(first.len()..end)?, text.get(end + line.len()..)?));
        }
        end += line.len();
    }
    None
}

fn template(id: &str, text: &str, warnings: &mut Warnings) -> Result<IssueTemplate, String> {
    let markdown = id.to_ascii_lowercase().ends_with(".md");
    let (head, body) = match markdown {
        true => front_matter(text).ok_or("a Markdown template starts with front matter")?,
        false => (text, ""),
    };
    let map = mapping(yaml(head)?, "a template")?;
    let (description, extra) = match markdown {
        true => ("about", "about"),
        false => ("description", "body"),
    };
    let known = [
        "name",
        "title",
        "labels",
        "assignees",
        "type",
        description,
        extra,
    ];
    warnings.unknown_keys(&map, &known, "");
    let issue_type = match string(&map, "type")?.filter(|t| !t.is_empty()) {
        Some(t) => {
            let found = IssueType::parse(&t.to_lowercase()).ok();
            if found.is_none() {
                warnings.push("`type` is not epic, issue, task or bug".into());
            }
            found
        }
        None => None,
    };
    let name = required_string(&map, "name")?;
    let description = required_string(&map, description)?;
    let content = match markdown {
        true => TemplateContent::Markdown(body.trim_start_matches(['\r', '\n']).to_string()),
        false => TemplateContent::Form(fields(map.get("body"), warnings)?),
    };
    Ok(IssueTemplate {
        id: id.to_string(),
        name,
        description,
        title: string(&map, "title")?.filter(|t| !t.is_empty()),
        issue_type,
        labels: names(&map, "labels", ISSUE_LABELS_MAX, warnings)?,
        assignees: names(&map, "assignees", ISSUE_ASSIGNEES_MAX, warnings)?,
        content,
    })
}

fn fields(body: Option<&Value>, warnings: &mut Warnings) -> Result<Vec<FormField>, String> {
    let items = match body {
        Some(Value::Array(a)) if !a.is_empty() => a,
        _ => return Err("a form needs a `body` list".into()),
    };
    if items.len() > FORM_FIELDS_MAX {
        return Err(format!("a form takes at most {FORM_FIELDS_MAX} fields"));
    }
    let given: Vec<Option<String>> = items.iter().map(|i| i.get("id").and_then(scalar)).collect();
    let mut taken = BTreeSet::new();
    for id in given.iter().flatten().filter(|id| is_field_id(id)) {
        if !taken.insert(id.clone()) {
            return Err(format!("two fields have the id `{id}`"));
        }
    }
    let mut out = Vec::new();
    for (item, id) in items.iter().zip(given) {
        let mut field = match field(item, warnings)? {
            Some(f) => f,
            None => continue,
        };
        if field.kind != FieldKind::Markdown {
            field.id = match id {
                Some(id) if is_field_id(&id) => Some(id),
                other => {
                    if other.is_some() {
                        warnings.push("an `id` holds letters, digits, `-` and `_` only".into());
                    }
                    Some(derived_id(field.label.as_deref(), &mut taken))
                }
            };
        }
        out.push(field);
    }
    Ok(out)
}

fn is_field_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn derived_id(label: Option<&str>, taken: &mut BTreeSet<String>) -> String {
    let words: Vec<String> = label
        .unwrap_or_default()
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let base = match words.is_empty() {
        true => "field".to_string(),
        false => words.join("-"),
    };
    let mut id = base.clone();
    let mut n = 1;
    while !taken.insert(id.clone()) {
        n += 1;
        id = format!("{base}-{n}");
    }
    id
}

/// `None` for a type this release does not know.
fn field(item: &Value, warnings: &mut Warnings) -> Result<Option<FormField>, String> {
    let item = mapping(item.clone(), "a `body` item")?;
    let kind = required_string(&item, "type")?;
    let Some(kind) = FieldKind::parse(&kind) else {
        let kind: String = kind.chars().take(64).collect();
        warnings.push(format!("a field of unknown type `{kind}` is left out"));
        return Ok(None);
    };
    warnings.unknown_keys(
        &item,
        &["type", "id", "attributes", "validations"],
        "in a field ",
    );
    let part = |key: &str| match item.get(key) {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(v) => mapping(v.clone(), &format!("`{key}`")),
    };
    let attributes = part("attributes")?;
    warnings.unknown_keys(&attributes, kind.attributes(), "in `attributes` ");
    let validations = part("validations")?;
    let known: &[&str] = match kind {
        FieldKind::Markdown => &[],
        FieldKind::Input | FieldKind::Textarea => &["required", "min_length"],
        FieldKind::Upload => &["required", "accept"],
        FieldKind::Dropdown | FieldKind::Checkboxes => &["required"],
    };
    warnings.unknown_keys(&validations, known, "in `validations` ");
    let label = match kind {
        FieldKind::Markdown => None,
        _ => Some(required_string(&attributes, "label")?),
    };
    let value = match kind {
        FieldKind::Markdown => Some(required_string(&attributes, "value")?),
        _ => string(&attributes, "value")?,
    };
    let options = match kind {
        FieldKind::Dropdown | FieldKind::Checkboxes => {
            options(kind, attributes.get("options"), warnings)?
        }
        _ => Vec::new(),
    };
    let default = number(&attributes, "default")?.filter(|_| kind == FieldKind::Dropdown);
    if default.is_some_and(|d| usize::try_from(d).map_or(true, |d| d >= options.len())) {
        return Err("`default` is not the index of an option".into());
    }
    Ok(Some(FormField {
        kind,
        id: None,
        label,
        description: string(&attributes, "description")?,
        placeholder: string(&attributes, "placeholder")?,
        value,
        render: string(&attributes, "render")?,
        multiple: boolean(&attributes, "multiple")?.unwrap_or(false),
        default,
        options,
        required: boolean(&validations, "required")?.unwrap_or(false),
        min_length: number(&validations, "min_length")?,
        accept: string(&validations, "accept")?,
    }))
}

fn options(
    kind: FieldKind,
    found: Option<&Value>,
    warnings: &mut Warnings,
) -> Result<Vec<FieldOption>, String> {
    let items = match found {
        Some(Value::Array(a)) if !a.is_empty() => a,
        _ => return Err(format!("a {} field needs `options`", kind.as_str())),
    };
    if items.len() > FIELD_OPTIONS_MAX {
        return Err(format!("a field takes at most {FIELD_OPTIONS_MAX} options"));
    }
    let mut seen = BTreeSet::new();
    items
        .iter()
        .map(|item| {
            if kind == FieldKind::Dropdown {
                let label = scalar(item).ok_or("a dropdown option must be text")?;
                if !seen.insert(label.clone()) {
                    return Err("dropdown options must differ".to_string());
                }
                return Ok(FieldOption {
                    label,
                    required: false,
                });
            }
            let map = mapping(item.clone(), "a checkbox option")?;
            warnings.unknown_keys(&map, &["label", "required"], "in an option ");
            Ok(FieldOption {
                label: required_string(&map, "label")?,
                required: boolean(&map, "required")?.unwrap_or(false),
            })
        })
        .collect()
}

fn is_web_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    rest.is_some_and(|r| !r.is_empty() && !r.starts_with('/'))
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn config(text: &str, set: &mut TemplateSet, warnings: &mut Warnings) -> Result<(), String> {
    let map = match yaml(text)? {
        Value::Null => return Ok(()),
        other => mapping(other, "the config")?,
    };
    warnings.unknown_keys(&map, &["blank_issues_enabled", "contact_links"], "");
    let blank = boolean(&map, "blank_issues_enabled")?.unwrap_or(true);
    let links = match map.get("contact_links") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(a)) => a.as_slice(),
        Some(_) => return Err("`contact_links` must be a list".into()),
    };
    set.blank_issues = blank;
    for link in links {
        let read = mapping(link.clone(), "a contact link").and_then(|link| {
            warnings.unknown_keys(&link, &["name", "url", "about"], "in a contact link ");
            let url = required_string(&link, "url")?;
            if !is_web_url(&url) {
                return Err("a contact link's `url` must be an http or https address".into());
            }
            Ok(ContactLink {
                name: required_string(&link, "name")?,
                about: required_string(&link, "about")?,
                url,
            })
        });
        match read {
            Ok(link) if set.contact_links.len() < CONTACT_LINKS_MAX => set.contact_links.push(link),
            Ok(_) => {
                warnings.push(format!(
                    "only the first {CONTACT_LINKS_MAX} contact links are used"
                ));
                break;
            }
            Err(e) => warnings.push(e),
        }
    }
    Ok(())
}
