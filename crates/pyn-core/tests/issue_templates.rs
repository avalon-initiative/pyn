//! Issue templates in GitHub's format: what is read, and what is refused.

use pyn_core::issue::IssueType;
use pyn_core::issue_template::{FieldKind, TemplateContent, TemplateSet, assemble};

const MD: &str = include_str!("fixtures/issue_templates/bug_report.md");
const FORM: &str = include_str!("fixtures/issue_templates/bug_report.yml");
const CONFIG: &str = include_str!("fixtures/issue_templates/config.yml");

fn read(files: &[(&str, &str)]) -> TemplateSet {
    let files = files
        .iter()
        .map(|(n, t)| (n.to_string(), Ok(t.as_bytes().to_vec())))
        .collect();
    assemble("d", files)
}

#[test]
fn a_github_markdown_template_and_config_are_read() {
    let crlf = MD.replace('\n', "\r\n");
    for text in [MD, crlf.as_str()] {
        let set = read(&[("bug_report.md", text), ("config.yml", CONFIG)]);
        let t = &set.templates[0];
        assert_eq!(
            (t.name.as_str(), t.id.as_str()),
            ("Bug report", "bug_report.md")
        );
        assert_eq!(t.title.as_deref(), Some("[BUG] "));
        assert_eq!(t.labels, ["bug", "needs triage"]);
        assert!(t.assignees.is_empty());
        let TemplateContent::Markdown(body) = &t.content else {
            panic!("a form")
        };
        assert!(body.starts_with("**Describe the bug**"), "{body}");
        assert!(body.contains("---") && body.contains("To Reproduce"));
        assert!(!set.blank_issues);
        assert_eq!(set.contact_links.len(), 1);
        assert_eq!(set.problems.len(), 1, "{:?}", set.problems);
        assert!(!set.problems[0].skipped);
    }
}

#[test]
fn a_github_form_is_read_with_derived_ids() {
    let set = read(&[("bug.yml", FORM)]);
    let t = &set.templates[0];
    assert_eq!(t.issue_type, Some(IssueType::Bug));
    assert_eq!(
        (&t.labels[..], &t.assignees[..]),
        (
            &["bug".to_string(), "triage".into()][..],
            &["octocat".to_string()][..]
        )
    );
    let TemplateContent::Form(fields) = &t.content else {
        panic!("markdown")
    };
    let ids: Vec<_> = fields.iter().map(|f| f.id.as_deref()).collect();
    assert_eq!(
        ids,
        [
            None,
            Some("contact"),
            Some("what-happened"),
            Some("what-browsers-are-you-seeing-the-problem-on"),
            Some("logs"),
            Some("code-of-conduct"),
            Some("screenshots"),
        ]
    );
    assert!(fields[2].required);
    assert_eq!(fields[2].min_length, Some(10));
    assert_eq!((fields[3].multiple, fields[3].default), (true, Some(0)));
    assert_eq!(fields[4].render.as_deref(), Some("shell"));
    let boxes: Vec<_> = fields[5].options.iter().map(|o| o.required).collect();
    assert_eq!(boxes, [true, false]);
    assert_eq!(
        (fields[6].kind, fields[6].accept.as_deref()),
        (FieldKind::Upload, Some(".png,.jpg"))
    );
    assert_eq!(set.problems.len(), 1, "{:?}", set.problems);
    assert!(set.problems[0].message.contains("projects"));
}

#[test]
fn derived_ids_do_not_collide() {
    let form = "name: n\ndescription: d\nbody:\n\
        - {type: input, id: a, attributes: {label: x}}\n\
        - {type: input, attributes: {label: A}}\n\
        - {type: input, attributes: {label: A}}\n";
    let set = read(&[("f.yml", form)]);
    let TemplateContent::Form(fields) = &set.templates[0].content else {
        panic!("markdown")
    };
    let ids: Vec<_> = fields.iter().filter_map(|f| f.id.as_deref()).collect();
    assert_eq!(ids, ["a", "a-2", "a-3"]);
}

#[test]
fn a_bad_file_is_a_problem_and_the_rest_are_read() {
    let form = |body: &str| format!("name: n\ndescription: d\nbody:\n{body}");
    let input = "  - {type: input, attributes: {label: x}}\n";
    let many = form(&input.repeat(101));
    let options = format!(
        "  - {{type: dropdown, attributes: {{label: x, options: [{}]}}}}\n",
        (0..101)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(",")
    );
    let deep = format!(
        "name: n\ndescription: d\nbody: {}{}",
        "[".repeat(40),
        "]".repeat(40)
    );
    let bad = [
        (
            "anchor.yml",
            "name: &a n\ndescription: d\nbody: []\n".to_string(),
        ),
        ("alias.yml", "name: &a n\ndescription: *a\n".to_string()),
        ("two.yml", format!("{}---\nname: m\n", form(input))),
        ("deep.yml", deep),
        ("nodes.yml", format!("name: [{}]", "1,".repeat(6000))),
        ("twice.yml", format!("name: n\n{}", form(input))),
        ("fields.yml", many),
        ("options.yml", form(&options)),
        (
            "ids.yml",
            form(
                "  - {type: input, id: a, attributes: {label: x}}\n  - {type: input, id: a, attributes: {label: y}}\n",
            ),
        ),
        ("plain.md", "no front matter".to_string()),
        ("empty.yml", String::new()),
    ];
    let mut files: Vec<(&str, &str)> = bad.iter().map(|(n, t)| (*n, t.as_str())).collect();
    files.push(("good.md", MD));
    let set = read(&files);
    assert_eq!(set.templates.len(), 1, "{:?}", set.templates);
    let skipped: Vec<_> = set
        .problems
        .iter()
        .filter(|p| p.skipped)
        .map(|p| p.path.as_str())
        .collect();
    let expected: Vec<_> = bad.iter().map(|(n, _)| format!("d/{n}")).collect();
    assert_eq!(skipped, expected);

    let set = assemble("d", vec![("x.md".into(), Ok(vec![0xff, 0xfe]))]);
    assert_eq!((set.templates.len(), set.problems.len()), (0, 1));
}

#[test]
fn an_unknown_key_or_type_only_warns() {
    let md = "---\nname: n\nabout: a\ntype: Story\nextra: 1\n---\nbody";
    let set = read(&[("a.md", md)]);
    assert_eq!(set.templates[0].issue_type, None);
    assert_eq!(set.problems.len(), 2);
    assert!(set.problems.iter().all(|p| !p.skipped));
}

#[test]
fn unquoted_text_is_kept_as_written() {
    let written = ["1.10", "1.1", "0x10", "Yes", "n", "on", "TRUE", "+5", "1e3"];
    let form = format!(
        "name: n\ndescription: 1.10\ntitle: 0x10\nlabels: [Yes, 1.10]\nassignees: [n]\nbody:\n\
         - {{type: dropdown, attributes: {{label: off, options: [{}], default: 0x1}}}}\n\
         - type: input\n  attributes: {{label: 007, value: Yes, placeholder: 1_000}}\n\
         \x20 validations: {{required: yes, min_length: 0x10}}\n",
        written.join(", ")
    );
    let set = read(&[("f.yml", &form)]);
    assert!(set.problems.is_empty(), "{:?}", set.problems);
    let t = &set.templates[0];
    assert_eq!(
        (t.name.as_str(), t.description.as_str(), t.title.as_deref()),
        ("n", "1.10", Some("0x10"))
    );
    assert_eq!(
        (&t.labels[..], &t.assignees[..]),
        (
            &["Yes".to_string(), "1.10".into()][..],
            &["n".to_string()][..]
        )
    );
    let TemplateContent::Form(fields) = &t.content else {
        panic!("markdown")
    };
    let options: Vec<_> = fields[0].options.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(options, written);
    assert_eq!(
        (fields[0].label.as_deref(), fields[0].default),
        (Some("off"), Some(1))
    );
    let input = &fields[1];
    assert_eq!(
        (
            input.label.as_deref(),
            input.value.as_deref(),
            input.placeholder.as_deref()
        ),
        (Some("007"), Some("Yes"), Some("1_000"))
    );
    assert_eq!((input.required, input.min_length), (true, Some(16)));
}
